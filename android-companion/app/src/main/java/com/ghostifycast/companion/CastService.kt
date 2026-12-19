package com.ghostifycast.companion

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.hardware.usb.UsbAccessory
import android.hardware.usb.UsbManager
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaRecorder
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.IBinder
import android.os.ParcelFileDescriptor
import android.util.DisplayMetrics
import android.view.WindowManager
import androidx.core.app.NotificationCompat
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.FileInputStream
import java.io.FileOutputStream
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean

class CastService : Service() {

    companion object {
        const val EXTRA_MODE = "mode"
        const val EXTRA_RESULT_CODE = "result_code"
        const val EXTRA_RESULT_DATA = "result_data"
        const val EXTRA_HOST = "host"
        const val EXTRA_PORT = "port"
        const val EXTRA_ACCESSORY = "accessory"

        const val MODE_WIFI = "wifi"
        const val MODE_AOA = "aoa"
        const val ACTION_STOP = "com.ghostifycast.companion.STOP"
        private const val CHANNEL_ID = "ghostifycast_stream"
    }

    private val running = AtomicBoolean(false)
    private var projection: MediaProjection? = null
    private var virtualDisplay: VirtualDisplay? = null
    private var encoder: MediaCodec? = null
    private var audioRecord: AudioRecord? = null
    private var pfd: ParcelFileDescriptor? = null
    private var socket: Socket? = null
    private var outStream: DataOutputStream? = null
    private val writeLock = Any()

    @Volatile private var targetFps = 60
    @Volatile private var targetBitrate = 8_000_000
    @Volatile private var enableAudio = true

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopEverything()
            stopSelf()
            return START_NOT_STICKY
        }
        startForeground(1001, buildNotification("Preparing screen cast…"))
        val code = intent?.getIntExtra(EXTRA_RESULT_CODE, -1) ?: -1
        @Suppress("DEPRECATION")
        val data = intent?.getParcelableExtra<Intent>(EXTRA_RESULT_DATA)
        if (code == -1 || data == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        val mpm = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        projection = mpm.getMediaProjection(code, data)

        val mode = intent.getStringExtra(EXTRA_MODE) ?: MODE_WIFI
        if (mode == MODE_AOA) {
            @Suppress("DEPRECATION")
            val acc = intent.getParcelableExtra<UsbAccessory>(EXTRA_ACCESSORY)
                ?: (getSystemService(Context.USB_SERVICE) as UsbManager).accessoryList?.firstOrNull()
            if (acc != null) {
                Thread { runAoaSession(acc) }.start()
            } else {
                stopSelf()
            }
        } else {
            val host = intent.getStringExtra(EXTRA_HOST) ?: return START_NOT_STICKY
            val port = intent.getIntExtra(EXTRA_PORT, Protocol.WIFI_STREAM_PORT)
            Thread { runWifiSession(host, port) }.start()
        }
        return START_NOT_STICKY
    }

    private fun runAoaSession(accessory: UsbAccessory) {
        val usb = getSystemService(Context.USB_SERVICE) as UsbManager
        pfd = usb.openAccessory(accessory) ?: return stopSelf()
        val input = DataInputStream(FileInputStream(pfd!!.fileDescriptor))
        val output = DataOutputStream(FileOutputStream(pfd!!.fileDescriptor))
        runSessionLoop(input, output)
    }

    private fun runWifiSession(host: String, port: Int) {
        try {
            socket = Socket(host, port)
            val input = DataInputStream(socket!!.getInputStream())
            val output = DataOutputStream(socket!!.getOutputStream())
            runSessionLoop(input, output)
        } catch (_: Exception) {
            stopEverything()
            stopSelf()
        }
    }

    private fun runSessionLoop(input: DataInputStream, output: DataOutputStream) {
        outStream = output
        running.set(true)
        sendFrame(Protocol.SERVICE_DISPLAY, Protocol.MSG_SOURCE_READY, ByteArray(0))
        val phoneInfo = "${Build.BRAND},${Build.MODEL}${Build.VERSION.RELEASE}".toByteArray(Charsets.UTF_8)
        sendFrame(Protocol.SERVICE_DISPLAY, Protocol.MSG_PHONE_INFO, phoneInfo)

        // Start heartbeat sender
        Thread {
            while (running.get()) {
                try {
                    Thread.sleep(1000)
                    sendFrame(Protocol.SERVICE_CONTROL_AUDIO, Protocol.MSG_SOURCE_HEARTBEAT, ByteArray(0))
                } catch (_: Exception) { break }
            }
        }.start()

        // Wait for PC commands and start encoding immediately on MSG_SINK_AVAILABLE
        var encoderStarted = false
        try {
            while (running.get()) {
                val frame = Protocol.readFrame(input)
                if (frame.serviceId == Protocol.SERVICE_DISPLAY) {
                    when (frame.messageId) {
                        Protocol.MSG_SINK_AVAILABLE -> {
                            if (frame.payload.size >= 24) {
                                val bb = ByteBuffer.wrap(frame.payload).order(ByteOrder.BIG_ENDIAN)
                                bb.int; bb.int; bb.int // width, height, dpi
                                targetFps = bb.int.coerceIn(15, 120)
                                targetBitrate = bb.int.coerceIn(1_000_000, 50_000_000)
                                enableAudio = bb.int != 0
                            }
                            if (!encoderStarted) {
                                encoderStarted = true
                                startVideoThread()
                                if (enableAudio) startAudioThread()
                            }
                        }
                        Protocol.MSG_SINK_NOT_AVAILABLE -> break
                    }
                }
            }
        } catch (_: Exception) {
        } finally {
            stopEverything()
            stopSelf()
        }
    }

    private fun startVideoThread() {
        Thread {
            val wm = getSystemService(Context.WINDOW_SERVICE) as WindowManager
            val metrics = DisplayMetrics()
            @Suppress("DEPRECATION")
            wm.defaultDisplay.getRealMetrics(metrics)
            var width = (metrics.widthPixels / 2) * 2
            var height = (metrics.heightPixels / 2) * 2
            if (maxOf(width, height) > 1280) {
                val scale = 1280.0 / maxOf(width, height)
                width = ((width * scale).toInt() / 2) * 2
                height = ((height * scale).toInt() / 2) * 2
            }

            sendFrame(Protocol.SERVICE_DISPLAY, Protocol.MSG_RESOLUTION_CHANGE, Protocol.encodeResolution(width, height))

            val fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height).apply {
                setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                setInteger(MediaFormat.KEY_BIT_RATE, targetBitrate)
                setInteger(MediaFormat.KEY_FRAME_RATE, targetFps)
                setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
                setInteger(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 1_000_000)
            }
            val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            codec.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            val surface = codec.createInputSurface()
            codec.start()
            encoder = codec

            virtualDisplay = projection?.createVirtualDisplay(
                "GhostifyCast Display",
                width, height, metrics.densityDpi,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                surface, null, null
            )

            val info = MediaCodec.BufferInfo()
            while (running.get()) {
                val idx = codec.dequeueOutputBuffer(info, 20_000)
                if (idx >= 0) {
                    val buf = codec.getOutputBuffer(idx)
                    if (buf != null && info.size > 0) {
                        val bytes = ByteArray(info.size)
                        buf.position(info.offset)
                        buf.limit(info.offset + info.size)
                        buf.get(bytes)
                        val isKey = (info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0 ||
                            (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0
                        sendFrame(
                            Protocol.SERVICE_DISPLAY,
                            if (isKey) Protocol.MSG_VIDEO_KEYFRAME else Protocol.MSG_VIDEO_FRAME,
                            bytes
                        )
                    }
                    codec.releaseOutputBuffer(idx, false)
                }
            }
        }.start()
    }

    private fun startAudioThread() {
        Thread {
            val sr = 44100
            val ch = AudioFormat.CHANNEL_IN_STEREO
            val enc = AudioFormat.ENCODING_PCM_16BIT
            val minBuf = AudioRecord.getMinBufferSize(sr, ch, enc).coerceAtLeast(4096)
            val rec = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && projection != null) {
                val cfg = AudioPlaybackCaptureConfiguration.Builder(projection!!)
                    .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                    .addMatchingUsage(AudioAttributes.USAGE_GAME)
                    .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                    .build()
                val af = AudioFormat.Builder()
                    .setEncoding(enc)
                    .setSampleRate(sr)
                    .setChannelMask(ch)
                    .build()
                AudioRecord.Builder()
                    .setAudioFormat(af)
                    .setBufferSizeInBytes(minBuf)
                    .setAudioPlaybackCaptureConfig(cfg)
                    .build()
            } else {
                @Suppress("MissingPermission")
                AudioRecord(MediaRecorder.AudioSource.MIC, sr, ch, enc, minBuf)
            }
            audioRecord = rec
            val pcm = ByteArray(minBuf)
            try {
                rec.startRecording()
                while (running.get()) {
                    val read = rec.read(pcm, 0, pcm.size)
                    if (read > 0) {
                        sendFrame(Protocol.SERVICE_CONTROL_AUDIO, Protocol.MSG_AUDIO_PCM, pcm.copyOf(read))
                    }
                }
            } catch (_: Exception) {
            } finally {
                try { rec.stop(); rec.release() } catch (_: Exception) {}
            }
        }.start()
    }

    private fun sendFrame(serviceId: Int, messageId: Int, payload: ByteArray) {
        val out = outStream ?: return
        synchronized(writeLock) {
            try {
                Protocol.writeFrame(out, serviceId, messageId, payload)
            } catch (_: Exception) {
                running.set(false)
            }
        }
    }

    private fun stopEverything() {
        running.set(false)
        try { virtualDisplay?.release() } catch (_: Exception) {}
        try { encoder?.stop(); encoder?.release() } catch (_: Exception) {}
        try { audioRecord?.stop(); audioRecord?.release() } catch (_: Exception) {}
        try { projection?.stop() } catch (_: Exception) {}
        try { pfd?.close() } catch (_: Exception) {}
        try { socket?.close() } catch (_: Exception) {}
        virtualDisplay = null; encoder = null; audioRecord = null; pfd = null; socket = null; outStream = null
    }

    private fun buildNotification(text: String): Notification {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "GhostifyCast Streaming", NotificationManager.IMPORTANCE_LOW)
            )
        }
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("GhostifyCast")
            .setContentText(text)
            .setSmallIcon(android.R.drawable.stat_sys_upload)
            .setOngoing(true)
            .build()
    }

    override fun onDestroy() {
        stopEverything()
        super.onDestroy()
    }
}
