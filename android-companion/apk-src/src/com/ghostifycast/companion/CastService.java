package com.ghostifycast.companion;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.PowerManager;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.hardware.usb.UsbAccessory;
import android.hardware.usb.UsbManager;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioPlaybackCaptureConfiguration;
import android.media.AudioRecord;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import android.media.MediaRecorder;
import android.media.projection.MediaProjection;
import android.media.projection.MediaProjectionManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.util.DisplayMetrics;
import android.util.Log;
import android.view.Surface;
import android.view.WindowManager;

import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Foreground casting service supporting:
 *   - Wi-Fi Cast (TCP 53541, no USB debugging)
 *   - USB No-Debug (Android Open Accessory / UsbAccessory, no USB debugging)
 * Captures screen via MediaProjection + hardware H.264 MediaCodec and
 * internal audio via AudioPlaybackCapture (Android 10+) with mic fallback.
 */
public class CastService extends Service {
    private static final String TAG = "GhostifyCast";

    public static final String EXTRA_MODE = "mode";
    public static final String EXTRA_RESULT_CODE = "result_code";
    public static final String EXTRA_RESULT_DATA = "result_data";
    public static final String EXTRA_HOST = "host";
    public static final String EXTRA_PORT = "port";
    public static final String EXTRA_ACCESSORY = "accessory";
    public static final String EXTRA_ENABLE_AUDIO = "enable_audio";
    public static final String EXTRA_AUDIO_MODE = "audio_mode";
    public static final String EXTRA_INTERNAL_VOL = "internal_vol";
    public static final String EXTRA_MIC_VOL = "mic_vol";
    public static final String EXTRA_MAX_SIZE = "max_size";
    public static final String EXTRA_FPS = "fps";

    public static final String AUDIO_MODE_INTERNAL = "internal";
    public static final String AUDIO_MODE_MIC = "mic";
    public static final String AUDIO_MODE_BOTH = "both";

    public static volatile String liveAudioMode = AUDIO_MODE_INTERNAL;
    public static volatile int liveInternalVol = 100;
    public static volatile int liveMicVol = 100;

    public static final String MODE_WIFI = "wifi";
    public static final String MODE_AOA = "aoa";
    public static final String ACTION_STOP = "com.ghostifycast.companion.STOP";
    public static final String ACTION_STATUS = "com.ghostifycast.companion.STATUS";
    public static final String EXTRA_STATUS_TEXT = "status_text";
    public static final String EXTRA_STATE = "conn_state";

    public static final String STATE_DISCONNECTED = "disconnected";
    public static final String STATE_CONNECTING = "connecting";
    public static final String STATE_LIVE = "live";
    public static final String STATE_LOCKED = "locked";

    public static volatile String currentState = STATE_DISCONNECTED;
    public static volatile String currentStatusText = "Disconnected";
    public static volatile String currentMode = "";
    private volatile long lastPcHeartbeatMs = 0;

    private static final String CHANNEL_ID = "ghostifycast_stream";
    private static final int NOTIF_ID = 1001;

    private final AtomicBoolean running = new AtomicBoolean(false);
    private final Object writeLock = new Object();
    private final ArrayBlockingQueue<byte[]> audioQueue = new ArrayBlockingQueue<>(12);
    private byte[] txPool = new byte[131072];
    private byte[] frameScratch = new byte[131072];
    private byte[] mergedScratch = new byte[131072];

    private MediaProjection projection;
    private VirtualDisplay virtualDisplay;
    private MediaCodec encoder;
    private Surface inputSurface;
    private AudioRecord audioRecord;
    private AudioRecord micRecord;
    private ParcelFileDescriptor pfd;
    private Socket socket;
    private OutputStream outStream;
    private final AtomicBoolean encoderStarted = new AtomicBoolean(false);
    private volatile long videoFramesSent = 0;

    private volatile int targetFps = 60;
    private volatile int targetMaxSize = 1600;
    private volatile int targetBitrate = 10_000_000;
    private volatile boolean enableAudio = true;
    private volatile int lastRotation = -1;
    private volatile boolean needRotate = false;
    private DisplayManager displayManager;
    private DisplayManager.DisplayListener displayListener;
    private PowerManager.WakeLock wakeLock;
    private PowerManager.WakeLock screenWakeLock;
    private WifiManager.WifiLock wifiLock;
    private android.view.View keepScreenOverlay;
    private BroadcastReceiver screenReceiver;
    private volatile boolean screenLocked = false;
    private volatile boolean stayAwakeEnabled = true;
    private volatile long sessionGen = 0;

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private void emitState(String state, String text) {
        currentState = state;
        currentStatusText = text;
        Log.i(TAG, "[" + state + "] " + text);
        Intent i = new Intent(ACTION_STATUS);
        i.setPackage(getPackageName());
        i.putExtra(EXTRA_STATE, state);
        i.putExtra(EXTRA_STATUS_TEXT, text);
        sendBroadcast(i);
        NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm != null) nm.notify(NOTIF_ID, buildNotification(text));
    }

    private void emitStatus(String text) {
        emitState(currentState, text);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null || ACTION_STOP.equals(intent.getAction())) {
            emitState(STATE_DISCONNECTED, "Disconnected");
            stopEverything();
            stopSelf();
            return START_NOT_STICKY;
        }

        // Cleanly tear down any stale previous session (fixes reconnect failing after phone lock/unlock!)
        stopEverything();
        final long myGen = ++sessionGen;
        emitState(STATE_CONNECTING, "Connecting…");

        // Start foreground immediately with MEDIA_PROJECTION type on Android 10+
        Notification notif = buildNotification("Starting screen cast…");
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION);
        } else {
            startForeground(NOTIF_ID, notif);
        }

        acquireLocks();
        registerScreenReceiver();

        int resultCode = intent.getIntExtra(EXTRA_RESULT_CODE, 0);
        @SuppressWarnings("deprecation")
        Intent resultData = intent.getParcelableExtra(EXTRA_RESULT_DATA);
        if (resultCode == 0 || resultData == null) {
            emitStatus("Missing screen capture permission.");
            stopSelf();
            return START_NOT_STICKY;
        }

        enableAudio = intent.getBooleanExtra(EXTRA_ENABLE_AUDIO, true);
        String am = intent.getStringExtra(EXTRA_AUDIO_MODE);
        if (AUDIO_MODE_INTERNAL.equals(am) || AUDIO_MODE_MIC.equals(am) || AUDIO_MODE_BOTH.equals(am)) {
            liveAudioMode = am;
        }
        liveInternalVol = Math.max(0, Math.min(100, intent.getIntExtra(EXTRA_INTERNAL_VOL, 100)));
        liveMicVol = Math.max(0, Math.min(100, intent.getIntExtra(EXTRA_MIC_VOL, 100)));
        targetMaxSize = intent.getIntExtra(EXTRA_MAX_SIZE, 1280);
        targetFps = intent.getIntExtra(EXTRA_FPS, 60);

        MediaProjectionManager mpm = (MediaProjectionManager) getSystemService(Context.MEDIA_PROJECTION_SERVICE);
        projection = mpm.getMediaProjection(resultCode, resultData);
        if (projection == null) {
            emitStatus("Could not acquire MediaProjection.");
            stopSelf();
            return START_NOT_STICKY;
        }

        // Android 14+ REQUIRES registering a MediaProjection.Callback before createVirtualDisplay()
        projection.registerCallback(new MediaProjection.Callback() {
            @Override
            public void onStop() {
                if (running.get() && sessionGen == myGen) {
                    emitStatus("Screen capture paused — tap Start Cast to resume.");
                    stopEverything();
                    stopSelf();
                }
            }
        }, new Handler(Looper.getMainLooper()));

        String mode = intent.getStringExtra(EXTRA_MODE);
        if (MODE_AOA.equals(mode)) {
            @SuppressWarnings("deprecation")
            UsbAccessory acc = intent.getParcelableExtra(EXTRA_ACCESSORY);
            if (acc == null) {
                UsbManager usb = (UsbManager) getSystemService(Context.USB_SERVICE);
                UsbAccessory[] list = usb != null ? usb.getAccessoryList() : null;
                if (list != null && list.length > 0) acc = list[0];
            }
            if (acc == null) {
                emitStatus("No USB AOA accessory attached.");
                stopSelf();
                return START_NOT_STICKY;
            }
            final UsbAccessory finalAcc = acc;
            new Thread(() -> runAoaSession(finalAcc, myGen), "GhostifyAOA").start();
        } else {
            final String host = intent.getStringExtra(EXTRA_HOST);
            final int port = intent.getIntExtra(EXTRA_PORT, Protocol.WIFI_STREAM_PORT);
            if (host == null || host.trim().isEmpty()) {
                emitStatus("Enter your PC IP address first.");
                stopSelf();
                return START_NOT_STICKY;
            }
            new Thread(() -> runWifiSession(host.trim(), port, myGen), "GhostifyWiFi").start();
        }
        return START_NOT_STICKY;
    }

    private void runAoaSession(UsbAccessory accessory, long myGen) {
        UsbManager usb = (UsbManager) getSystemService(Context.USB_SERVICE);
        if (usb == null) {
            emitStatus("UsbManager unavailable.");
            if (sessionGen == myGen) stopSelf();
            return;
        }
        pfd = usb.openAccessory(accessory);
        if (pfd == null) {
            emitStatus("Failed to open USB Accessory. Unplug & retry.");
            if (sessionGen == myGen) stopSelf();
            return;
        }
        emitStatus("Connected via USB AOA (" + accessory.getManufacturer() + ")");
        InputStream in = new FileInputStream(pfd.getFileDescriptor());
        OutputStream out = new FileOutputStream(pfd.getFileDescriptor());
        runSessionLoop(in, out, true, myGen);
    }

    private void runWifiSession(String host, int port, long myGen) {
        try {
            emitStatus("Connecting to " + host + ":" + port + "…");
            socket = new Socket();
            socket.connect(new InetSocketAddress(host, port), 5000);
            socket.setTcpNoDelay(true);
            emitStatus("Connected via Wi-Fi to " + host);
            InputStream in = socket.getInputStream();
            OutputStream out = socket.getOutputStream();
            runSessionLoop(in, out, false, myGen);
        } catch (Exception e) {
            emitStatus("Wi-Fi error: " + e.getMessage());
            if (sessionGen == myGen) {
                stopEverything();
                stopSelf();
            }
        }
    }

    private void ensureEncodingStarted(boolean isAoa) {
        if (encoderStarted.compareAndSet(false, true)) {
            emitStatus(isAoa ? "Streaming USB AOA (No-Debug)…" : "Streaming Wi-Fi H.264…");
            startVideoThread();
            if (enableAudio) startAudioThread();
        }
    }

    private void runSessionLoop(InputStream in, OutputStream out, boolean isAoa, long myGen) {
        outStream = out;
        running.set(true);
        encoderStarted.set(false);
        videoFramesSent = 0;

        currentMode = isAoa ? "USB" : "Wi-Fi";
        lastPcHeartbeatMs = System.currentTimeMillis();
        emitState(STATE_CONNECTING, "Connecting via " + currentMode + "…");

        sendFrame(Protocol.SERVICE_DISPLAY, Protocol.MSG_SOURCE_READY, new byte[0]);
        String phoneInfo = Build.BRAND + "," + Build.MODEL + " Android " + Build.VERSION.RELEASE;
        sendFrame(Protocol.SERVICE_DISPLAY, Protocol.MSG_PHONE_INFO, phoneInfo.getBytes(StandardCharsets.UTF_8));
        sendDeviceTemp();

        // Heartbeat (1000 ms) + device temperature (every 3 s) + PC disconnect watchdog (6 s timeout)
        final long hbGen = sessionGen;
        new Thread(() -> {
            int tick = 0;
            while (running.get() && sessionGen == hbGen) {
                try {
                    Thread.sleep(1000);
                    if (System.currentTimeMillis() - lastPcHeartbeatMs > 6000 && !screenLocked) {
                        emitState(STATE_DISCONNECTED, "Disconnected — PC stopped responding");
                        running.set(false);
                        break;
                    }
                    sendFrame(Protocol.SERVICE_CONTROL_AUDIO, Protocol.MSG_SOURCE_HEARTBEAT, new byte[0]);
                    tick++;
                    if (tick % 3 == 0) {
                        sendDeviceTemp();
                    }
                    // Renew wake locks every 30s so Realme/ColorOS/MIUI never drops Stay Awake
                    if (tick % 30 == 0 && stayAwakeEnabled) {
                        applyScreenWakeLock(true);
                    }
                } catch (InterruptedException ignored) {
                    break;
                }
            }
        }, "GhostifyHB").start();

        // Safety fallback: if MSG_SINK_AVAILABLE is delayed on USB AOA, begin streaming anyway after 1.5s
        new Thread(() -> {
            try {
                Thread.sleep(1500);
                if (running.get() && !encoderStarted.get()) {
                    emitStatus("Starting stream (auto-start)…");
                    ensureEncodingStarted(isAoa);
                }
            } catch (InterruptedException ignored) {}
        }, "GhostifyAutoStart").start();

        Protocol.FrameReader reader = new Protocol.FrameReader(in);
        try {
            while (running.get()) {
                Protocol.Frame frame = reader.readFrame();
                if (frame.serviceId == Protocol.SERVICE_DISPLAY) {
                    if (frame.messageId == Protocol.MSG_SINK_AVAILABLE) {
                        lastPcHeartbeatMs = System.currentTimeMillis();
                        if (frame.payload.length >= 24) {
                            ByteBuffer bb = ByteBuffer.wrap(frame.payload).order(ByteOrder.BIG_ENDIAN);
                            int reqW = bb.getInt(); // width (long-edge setting from PC)
                            bb.getInt(); // height
                            bb.getInt(); // dpi
                            int fps = bb.getInt();
                            int br = bb.getInt();
                            int aud = bb.getInt();
                            if (reqW >= 720 && reqW <= 2560) targetMaxSize = reqW;
                            if (fps >= 15 && fps <= 120) targetFps = fps;
                            if (br >= 500_000 && br <= 50_000_000) targetBitrate = br;
                            enableAudio = enableAudio && (aud != 0);
                        }
                        ensureEncodingStarted(isAoa);
                    } else if (frame.messageId == Protocol.MSG_SINK_HEARTBEAT) {
                        lastPcHeartbeatMs = System.currentTimeMillis();
                    } else if (frame.messageId == Protocol.MSG_SINK_NOT_AVAILABLE) {
                        emitState(STATE_DISCONNECTED, "Disconnected — PC closed stream");
                        break;
                    }
                } else if (frame.serviceId == Protocol.SERVICE_CONTROL_AUDIO) {
                    if (frame.messageId == Protocol.MSG_SET_STAY_AWAKE) {
                        boolean on = (frame.payload.length > 0 && frame.payload[0] != 0);
                        stayAwakeEnabled = on;
                        applyScreenWakeLock(on);
                    }
                }
            }
        } catch (IOException e) {
            if (running.get()) emitState(STATE_DISCONNECTED, "Disconnected");
        } finally {
            if (sessionGen == myGen) {
                if (!STATE_DISCONNECTED.equals(currentState)) {
                    emitState(STATE_DISCONNECTED, "Disconnected");
                }
                stopEverything();
                stopSelf();
            }
        }
    }

    private int[] computeOrientedSize(DisplayMetrics metrics, int rotation) {
        int rawW = metrics.widthPixels;
        int rawH = metrics.heightPixels;
        boolean isLandscape = (rotation == android.view.Surface.ROTATION_90 || rotation == android.view.Surface.ROTATION_270);
        int shortSide = Math.min(rawW, rawH);
        int longSide = Math.max(rawW, rawH);
        int w = isLandscape ? longSide : shortSide;
        int h = isLandscape ? shortSide : longSide;
        int maxDim = Math.max(w, h);
        if (targetMaxSize > 0 && maxDim > targetMaxSize) {
            double scale = (double) targetMaxSize / maxDim;
            w = (int) Math.round(w * scale);
            h = (int) Math.round(h * scale);
        }
        w = Math.max(256, (w / 16) * 16);
        h = Math.max(256, (h / 16) * 16);
        return new int[]{w, h};
    }

    private void startVideoThread() {
        new Thread(() -> {
            // Match scrcpy SurfaceEncoder.java: Looper.prepare() prevents OEM MediaCodec deadlocks
            Looper.prepare();
            final WindowManager wm = (WindowManager) getSystemService(Context.WINDOW_SERVICE);
            displayManager = (DisplayManager) getSystemService(Context.DISPLAY_SERVICE);
            displayListener = new DisplayManager.DisplayListener() {
                @Override public void onDisplayAdded(int displayId) {}
                @Override public void onDisplayRemoved(int displayId) {}
                @Override public void onDisplayChanged(int displayId) {
                    if (displayId == android.view.Display.DEFAULT_DISPLAY && !screenLocked) {
                        @SuppressWarnings("deprecation")
                        int rot = wm.getDefaultDisplay().getRotation();
                        if (lastRotation != -1 && rot != lastRotation) {
                            needRotate = true;
                        }
                    }
                }
            };
            if (displayManager != null) {
                displayManager.registerDisplayListener(displayListener, new Handler(Looper.getMainLooper()));
            }

            try {
                while (running.get()) {
                    needRotate = false;
                    DisplayMetrics metrics = new DisplayMetrics();
                    @SuppressWarnings("deprecation")
                    android.view.Display display = wm.getDefaultDisplay();
                    display.getRealMetrics(metrics);
                    lastRotation = display.getRotation();

                    int[] sz = computeOrientedSize(metrics, lastRotation);
                    final int width = sz[0];
                    final int height = sz[1];

                    sendFrame(Protocol.SERVICE_DISPLAY, Protocol.MSG_RESOLUTION_CHANGE, Protocol.encodeResolution(width, height));

                    // Exact battle-tested recipe from genymobile/scrcpy SurfaceEncoder.java
                    MediaFormat format = new MediaFormat();
                    format.setString(MediaFormat.KEY_MIME, MediaFormat.MIMETYPE_VIDEO_AVC);
                    format.setInteger(MediaFormat.KEY_WIDTH, width);
                    format.setInteger(MediaFormat.KEY_HEIGHT, height);
                    format.setInteger(MediaFormat.KEY_BIT_RATE, targetBitrate);
                    format.setInteger(MediaFormat.KEY_FRAME_RATE, 60);
                    format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
                    if (Build.VERSION.SDK_INT >= 24) {
                        format.setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED);
                    }
                    format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 5);
                    format.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 200_000L);
                    // Balanced thermal profile: avoids pinning SoC clocks at max during gaming
                    if (Build.VERSION.SDK_INT >= 23) {
                        format.setInteger(MediaFormat.KEY_PRIORITY, 0);
                    }
                    if (Build.VERSION.SDK_INT >= 26) {
                        format.setInteger(MediaFormat.KEY_LATENCY, 1);
                    }
                    if (Build.VERSION.SDK_INT >= 29) {
                        format.setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0);
                    }
                    if (targetFps > 0) {
                        format.setFloat("max-fps-to-encoder", (float) targetFps);
                    }
                    try {
                        format.setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR);
                    } catch (Exception ignored) {}

                    encoder = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
                    encoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                    inputSurface = encoder.createInputSurface();

                    // Reuse the SAME VirtualDisplay across rotations (Android 14-16 requires this to never stall!)
                    if (virtualDisplay == null) {
                        virtualDisplay = projection.createVirtualDisplay(
                                "GhostifyCast Display",
                                width, height, metrics.densityDpi,
                                DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                                inputSurface,
                                new VirtualDisplay.Callback() {
                                    @Override public void onPaused() { emitStatus("VirtualDisplay paused"); }
                                    @Override public void onResumed() { emitStatus("Streaming live (" + width + "x" + height + ")"); }
                                    @Override public void onStopped() { emitStatus("VirtualDisplay stopped"); }
                                },
                                new Handler(Looper.getMainLooper())
                        );
                    } else {
                        virtualDisplay.setSurface(inputSurface);
                        virtualDisplay.resize(width, height, metrics.densityDpi);
                    }
                    encoder.start();

                    // Gentle startup sync burst: ensures PC & Virtual Cam get a razor-sharp IDR immediately (no 5s glitch!)
                    final MediaCodec burstEnc = encoder;
                    new Handler(Looper.getMainLooper()).postDelayed(() -> {
                        try {
                            if (running.get() && encoder == burstEnc) {
                                Bundle p = new Bundle();
                                p.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
                                burstEnc.setParameters(p);
                            }
                        } catch (Exception ignored) {}
                    }, 300);
                    new Handler(Looper.getMainLooper()).postDelayed(() -> {
                        try {
                            if (running.get() && encoder == burstEnc) {
                                Bundle p = new Bundle();
                                p.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
                                burstEnc.setParameters(p);
                            }
                        } catch (Exception ignored) {}
                    }, 800);

                    MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
                    byte[] cachedConfig = null;
                    while (running.get() && !needRotate && encoder != null) {
                        // Event-driven DisplayListener handles rotation; block cleanly until a frame is ready (less CPU heat!)
                        int idx = encoder.dequeueOutputBuffer(info, 100_000);
                        if (idx >= 0) {
                            ByteBuffer buf = encoder.getOutputBuffer(idx);
                            if (buf != null && info.size > 0) {
                                if (frameScratch.length < info.size) frameScratch = new byte[info.size];
                                buf.position(info.offset);
                                buf.limit(info.offset + info.size);
                                buf.get(frameScratch, 0, info.size);
                                boolean isConfig = (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
                                boolean isKey = (info.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0;
                                if (isConfig) {
                                    cachedConfig = new byte[info.size];
                                    System.arraycopy(frameScratch, 0, cachedConfig, 0, info.size);
                                    sendFrameSlice(Protocol.SERVICE_DISPLAY, Protocol.MSG_VIDEO_KEYFRAME, frameScratch, info.size);
                                } else if (isKey && cachedConfig != null) {
                                    int mLen = cachedConfig.length + info.size;
                                    if (mergedScratch.length < mLen) mergedScratch = new byte[mLen];
                                    System.arraycopy(cachedConfig, 0, mergedScratch, 0, cachedConfig.length);
                                    System.arraycopy(frameScratch, 0, mergedScratch, cachedConfig.length, info.size);
                                    sendFrameSlice(Protocol.SERVICE_DISPLAY, Protocol.MSG_VIDEO_KEYFRAME, mergedScratch, mLen);
                                } else {
                                    sendFrameSlice(
                                            Protocol.SERVICE_DISPLAY,
                                            isKey ? Protocol.MSG_VIDEO_KEYFRAME : Protocol.MSG_VIDEO_FRAME,
                                            frameScratch,
                                            info.size
                                    );
                                }
                                videoFramesSent++;
                                if (videoFramesSent == 1) {
                                    emitState(STATE_LIVE, "Live · " + currentMode + " (" + width + "×" + height + ")");
                                }
                            }
                            encoder.releaseOutputBuffer(idx, false);
                        }
                    }

                    // Detach surface & release only the encoder before rotating (keep VirtualDisplay alive!)
                    try { if (virtualDisplay != null) virtualDisplay.setSurface(null); } catch (Exception ignored) {}
                    try { if (encoder != null) { encoder.stop(); encoder.release(); } } catch (Exception ignored) {}
                    try { if (inputSurface != null) inputSurface.release(); } catch (Exception ignored) {}
                    encoder = null;
                    inputSurface = null;
                }
            } catch (Exception e) {
                emitStatus("Video encoder error: " + e.getMessage());
                running.set(false);
            } finally {
                try { if (virtualDisplay != null) virtualDisplay.release(); } catch (Exception ignored) {}
                virtualDisplay = null;
                if (displayManager != null && displayListener != null) {
                    try { displayManager.unregisterDisplayListener(displayListener); } catch (Exception ignored) {}
                }
            }
        }, "GhostifyVideo").start();
    }

    private static short clamp16(int v) {
        if (v > 32767) return 32767;
        if (v < -32768) return -32768;
        return (short) v;
    }

    private void startAudioThread() {
        audioQueue.clear();
        // Separate sender thread so slow audio never starves video writes
        new Thread(() -> {
            while (running.get()) {
                try {
                    byte[] chunk = audioQueue.poll(200, java.util.concurrent.TimeUnit.MILLISECONDS);
                    if (chunk != null) {
                        sendFrame(Protocol.SERVICE_CONTROL_AUDIO, Protocol.MSG_AUDIO_PCM, chunk);
                    }
                } catch (InterruptedException ignored) {
                    break;
                }
            }
        }, "GhostifyAudioSend").start();

        new Thread(() -> {
            android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO);
            final int sr = 44100;
            final int ch = AudioFormat.CHANNEL_IN_STEREO;
            final int enc = AudioFormat.ENCODING_PCM_16BIT;
            final int minBuf = Math.max(8192, AudioRecord.getMinBufferSize(sr, ch, enc) * 2);

            AudioRecord intRec = null;
            AudioRecord mRec = null;
            boolean micStereo = true;

            try {
                // Open Internal Audio (Android 10+)
                if (Build.VERSION.SDK_INT >= 29 && projection != null) {
                    try {
                        AudioPlaybackCaptureConfiguration cfg = new AudioPlaybackCaptureConfiguration.Builder(projection)
                                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                                .build();
                        AudioFormat af = new AudioFormat.Builder()
                                .setEncoding(enc)
                                .setSampleRate(sr)
                                .setChannelMask(ch)
                                .build();
                        intRec = new AudioRecord.Builder()
                                .setAudioFormat(af)
                                .setBufferSizeInBytes(minBuf)
                                .setAudioPlaybackCaptureConfig(cfg)
                                .build();
                        if (intRec.getState() != AudioRecord.STATE_INITIALIZED) {
                            intRec.release();
                            intRec = null;
                        }
                    } catch (Exception e) {
                        Log.w(TAG, "Internal audio init failed: " + e.getMessage());
                        intRec = null;
                    }
                }

                // Open Microphone (try stereo first, fallback to mono duplicated to stereo)
                try {
                    mRec = new AudioRecord(MediaRecorder.AudioSource.MIC, sr, ch, enc, minBuf);
                    if (mRec.getState() != AudioRecord.STATE_INITIALIZED) {
                        mRec.release();
                        mRec = null;
                    }
                } catch (Exception ignored) {
                    mRec = null;
                }
                if (mRec == null) {
                    try {
                        int monoBuf = Math.max(4096, AudioRecord.getMinBufferSize(sr, AudioFormat.CHANNEL_IN_MONO, enc) * 2);
                        mRec = new AudioRecord(MediaRecorder.AudioSource.MIC, sr, AudioFormat.CHANNEL_IN_MONO, enc, monoBuf);
                        if (mRec.getState() == AudioRecord.STATE_INITIALIZED) {
                            micStereo = false;
                        } else {
                            mRec.release();
                            mRec = null;
                        }
                    } catch (Exception e) {
                        Log.w(TAG, "Mic init failed: " + e.getMessage());
                        mRec = null;
                    }
                }

                if (intRec == null && mRec == null) {
                    Log.w(TAG, "No audio capture source available");
                    return;
                }

                audioRecord = intRec;
                micRecord = mRec;
                if (intRec != null) intRec.startRecording();
                if (mRec != null) mRec.startRecording();

                // Read 4096-byte (~23 ms stereo 16-bit PCM) smooth chunks for crackle-free playback
                byte[] intBuf = new byte[4096];
                byte[] micBuf = new byte[micStereo ? 4096 : 2048];
                byte[] outBuf = new byte[4096];

                while (running.get()) {
                    String mode = liveAudioMode;
                    boolean wantInt = (AUDIO_MODE_INTERNAL.equals(mode) || AUDIO_MODE_BOTH.equals(mode)) && intRec != null;
                    boolean wantMic = (AUDIO_MODE_MIC.equals(mode) || AUDIO_MODE_BOTH.equals(mode)) && mRec != null;

                    // Fallback automatically if selected source is unavailable on this device
                    if (!wantInt && !wantMic) {
                        wantInt = (intRec != null);
                        wantMic = (intRec == null && mRec != null);
                    }

                    int nInt = 0;
                    int nMic = 0;
                    if (wantInt) {
                        nInt = intRec.read(intBuf, 0, intBuf.length);
                    } else if (intRec != null && !wantMic) {
                        intRec.read(intBuf, 0, intBuf.length);
                    }
                    if (wantMic) {
                        nMic = mRec.read(micBuf, 0, micBuf.length);
                    }

                    int bytesOut = 0;
                    if (wantInt && nInt > 0) bytesOut = Math.max(bytesOut, nInt);
                    if (wantMic && nMic > 0) bytesOut = Math.max(bytesOut, micStereo ? nMic : nMic * 2);
                    if (bytesOut <= 0) continue;
                    bytesOut = Math.min(bytesOut, outBuf.length) & ~1;

                    float gInt = wantInt ? (liveInternalVol / 100f) : 0f;
                    float gMic = wantMic ? (liveMicVol / 100f) : 0f;
                    int micSamples = nMic / 2;
                    int intSamples = nInt / 2;
                    int totalSamples = bytesOut / 2;

                    for (int s = 0; s < totalSamples; s++) {
                        int mixed = 0;
                        if (wantInt && s < intSamples) {
                            int lo = intBuf[s * 2] & 0xFF;
                            int hi = intBuf[s * 2 + 1];
                            short sample = (short) ((hi << 8) | lo);
                            mixed += Math.round(sample * gInt);
                        }
                        if (wantMic) {
                            int ms = micStereo ? s : (s / 2);
                            if (ms < micSamples) {
                                int lo = micBuf[ms * 2] & 0xFF;
                                int hi = micBuf[ms * 2 + 1];
                                short sample = (short) ((hi << 8) | lo);
                                mixed += Math.round(sample * gMic);
                            }
                        }
                        short clamped = clamp16(mixed);
                        outBuf[s * 2] = (byte) (clamped & 0xFF);
                        outBuf[s * 2 + 1] = (byte) ((clamped >> 8) & 0xFF);
                    }

                    byte[] chunk = new byte[bytesOut];
                    System.arraycopy(outBuf, 0, chunk, 0, bytesOut);
                    if (!audioQueue.offer(chunk)) {
                        audioQueue.poll();
                        audioQueue.offer(chunk);
                    }
                }
            } catch (Exception e) {
                Log.w(TAG, "Audio capture skipped: " + e.getMessage());
            } finally {
                if (intRec != null) {
                    try { intRec.stop(); } catch (Exception ignored) {}
                    try { intRec.release(); } catch (Exception ignored) {}
                }
                if (mRec != null) {
                    try { mRec.stop(); } catch (Exception ignored) {}
                    try { mRec.release(); } catch (Exception ignored) {}
                }
                audioRecord = null;
                micRecord = null;
            }
        }, "GhostifyAudio").start();
    }

    private void sendFrameSlice(int serviceId, int messageId, byte[] src, int len) {
        OutputStream out = outStream;
        if (out == null || !running.get() || len < 0 || len > Protocol.MAX_PAYLOAD_SIZE) return;
        synchronized (writeLock) {
            try {
                int total = Protocol.HEADER_SIZE + len;
                if (txPool.length < total) txPool = new byte[total];
                txPool[0] = (byte) ((serviceId >> 8) & 0xFF);
                txPool[1] = (byte) (serviceId & 0xFF);
                txPool[2] = (byte) ((messageId >> 8) & 0xFF);
                txPool[3] = (byte) (messageId & 0xFF);
                txPool[4] = (byte) ((len >> 24) & 0xFF);
                txPool[5] = (byte) ((len >> 16) & 0xFF);
                txPool[6] = (byte) ((len >> 8) & 0xFF);
                txPool[7] = (byte) (len & 0xFF);
                if (len > 0) System.arraycopy(src, 0, txPool, Protocol.HEADER_SIZE, len);
                out.write(txPool, 0, total);
                out.flush();
            } catch (IOException e) {
                Log.e(TAG, "writeFrameSlice failed: " + e.getMessage());
                running.set(false);
            }
        }
    }

    private void sendFrame(int serviceId, int messageId, byte[] payload) {
        sendFrameSlice(serviceId, messageId, payload == null ? new byte[0] : payload, payload == null ? 0 : payload.length);
    }

    private void acquireLocks() {
        try {
            PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
            if (pm != null && (wakeLock == null || !wakeLock.isHeld())) {
                wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "GhostifyCast::StreamWakeLock");
                wakeLock.setReferenceCounted(false);
                wakeLock.acquire();
            }
        } catch (Exception ignored) {}
        try {
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm != null && (wifiLock == null || !wifiLock.isHeld())) {
                int mode = Build.VERSION.SDK_INT >= 29
                        ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                        : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
                wifiLock = wm.createWifiLock(mode, "GhostifyCast::WifiLock");
                wifiLock.setReferenceCounted(false);
                wifiLock.acquire();
            }
        } catch (Exception ignored) {}
        applyScreenWakeLock(stayAwakeEnabled);
    }

    @SuppressWarnings("deprecation")
    private void applyScreenWakeLock(boolean enabled) {
        try {
            if (enabled) {
                PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
                if (pm != null) {
                    if (screenWakeLock == null || !screenWakeLock.isHeld()) {
                        screenWakeLock = pm.newWakeLock(
                                PowerManager.SCREEN_BRIGHT_WAKE_LOCK | PowerManager.ON_AFTER_RELEASE,
                                "GhostifyCast::StayAwakeScreen"
                        );
                        screenWakeLock.setReferenceCounted(false);
                    }
                    // Timed renew avoids OEM indefinite-wakelock throttling on Android 14-16
                    screenWakeLock.acquire(10 * 60 * 1000L);
                }
            } else {
                if (screenWakeLock != null && screenWakeLock.isHeld()) screenWakeLock.release();
                screenWakeLock = null;
            }
        } catch (Exception ignored) {}

        // Also manage a 1x1 transparent FLAG_KEEP_SCREEN_ON overlay (reliable on Android 14-16 / ColorOS)
        new Handler(Looper.getMainLooper()).post(() -> {
            try {
                WindowManager wm = (WindowManager) getSystemService(Context.WINDOW_SERVICE);
                if (wm == null) return;
                if (enabled) {
                    if (keepScreenOverlay != null) return;
                    if (Build.VERSION.SDK_INT >= 23 && !android.provider.Settings.canDrawOverlays(this)) return;
                    android.view.View v = new android.view.View(this);
                    int type = Build.VERSION.SDK_INT >= 26
                            ? WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
                            : WindowManager.LayoutParams.TYPE_PHONE;
                    WindowManager.LayoutParams lp = new WindowManager.LayoutParams(
                            1, 1, type,
                            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                                    | WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                                    | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
                                    | WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
                                    | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                            android.graphics.PixelFormat.TRANSLUCENT
                    );
                    lp.gravity = android.view.Gravity.TOP | android.view.Gravity.START;
                    lp.x = 0;
                    lp.y = 0;
                    wm.addView(v, lp);
                    keepScreenOverlay = v;
                } else {
                    if (keepScreenOverlay != null) {
                        wm.removeView(keepScreenOverlay);
                        keepScreenOverlay = null;
                    }
                }
            } catch (Exception ignored) {}
        });
    }

    private void releaseLocks() {
        applyScreenWakeLock(false);
        try { if (screenWakeLock != null && screenWakeLock.isHeld()) screenWakeLock.release(); } catch (Exception ignored) {}
        try { if (wakeLock != null && wakeLock.isHeld()) wakeLock.release(); } catch (Exception ignored) {}
        try { if (wifiLock != null && wifiLock.isHeld()) wifiLock.release(); } catch (Exception ignored) {}
        screenWakeLock = null;
        wakeLock = null;
        wifiLock = null;
    }

    private void registerScreenReceiver() {
        if (screenReceiver != null) return;
        screenReceiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                if (!running.get()) return;
                String action = intent.getAction();
                if (Intent.ACTION_SCREEN_OFF.equals(action)) {
                    screenLocked = true;
                    emitState(STATE_LOCKED, "Paused · Phone locked");
                } else if (Intent.ACTION_USER_PRESENT.equals(action) || Intent.ACTION_SCREEN_ON.equals(action)) {
                    if (screenLocked && Intent.ACTION_USER_PRESENT.equals(action)) {
                        screenLocked = false;
                        lastPcHeartbeatMs = System.currentTimeMillis();
                        emitState(STATE_CONNECTING, "Resuming " + currentMode + "…");
                        // Wait briefly for the foreground app (e.g. game) to restore orientation before refreshing encoder
                        new Handler(Looper.getMainLooper()).postDelayed(() -> {
                            if (!running.get()) return;
                            try {
                                MediaCodec enc = encoder;
                                if (enc != null) {
                                    Bundle params = new Bundle();
                                    params.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
                                    enc.setParameters(params);
                                }
                            } catch (Exception ignored) {}
                            needRotate = true;
                            emitState(STATE_LIVE, "Live · " + currentMode);
                        }, 350);
                    }
                }
            }
        };
        IntentFilter f = new IntentFilter();
        f.addAction(Intent.ACTION_SCREEN_OFF);
        f.addAction(Intent.ACTION_SCREEN_ON);
        f.addAction(Intent.ACTION_USER_PRESENT);
        try {
            if (Build.VERSION.SDK_INT >= 33) {
                registerReceiver(screenReceiver, f, Context.RECEIVER_NOT_EXPORTED);
            } else {
                registerReceiver(screenReceiver, f);
            }
        } catch (Exception ignored) {}
    }

    private void stopEverything() {
        running.set(false);
        encoderStarted.set(false);
        needRotate = false;
        screenLocked = false;
        lastRotation = -1;
        audioQueue.clear();
        if (screenReceiver != null) {
            try { unregisterReceiver(screenReceiver); } catch (Exception ignored) {}
            screenReceiver = null;
        }
        if (displayManager != null && displayListener != null) {
            try { displayManager.unregisterDisplayListener(displayListener); } catch (Exception ignored) {}
            displayListener = null;
        }
        try { if (virtualDisplay != null) virtualDisplay.release(); } catch (Exception ignored) {}
        try { if (encoder != null) { encoder.stop(); encoder.release(); } } catch (Exception ignored) {}
        try { if (inputSurface != null) inputSurface.release(); } catch (Exception ignored) {}
        try { if (audioRecord != null) { audioRecord.stop(); audioRecord.release(); } } catch (Exception ignored) {}
        try { if (micRecord != null) { micRecord.stop(); micRecord.release(); } } catch (Exception ignored) {}
        try { if (projection != null) projection.stop(); } catch (Exception ignored) {}
        try { if (pfd != null) pfd.close(); } catch (Exception ignored) {}
        try { if (socket != null) socket.close(); } catch (Exception ignored) {}
        virtualDisplay = null;
        encoder = null;
        inputSurface = null;
        audioRecord = null;
        micRecord = null;
        projection = null;
        pfd = null;
        socket = null;
        outStream = null;
        releaseLocks();
    }

    private Notification buildNotification(String text) {
        NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (Build.VERSION.SDK_INT >= 26 && nm != null) {
            NotificationChannel ch = new NotificationChannel(CHANNEL_ID, "GhostifyCast", NotificationManager.IMPORTANCE_LOW);
            nm.createNotificationChannel(ch);
        }
        Intent openIntent = new Intent(this, MainActivity.class);
        PendingIntent pi = PendingIntent.getActivity(this, 0, openIntent, PendingIntent.FLAG_IMMUTABLE);
        Notification.Builder b = Build.VERSION.SDK_INT >= 26
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);
        return b.setContentTitle("GhostifyCast")
                .setContentText(text)
                .setSmallIcon(R.mipmap.ic_launcher)
                .setContentIntent(pi)
                .setOngoing(true)
                .build();
    }

    private void sendDeviceTemp() {
        try {
            Intent bat = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
            if (bat == null) return;
            int rawTemp = bat.getIntExtra(android.os.BatteryManager.EXTRA_TEMPERATURE, Integer.MIN_VALUE);
            int level = bat.getIntExtra(android.os.BatteryManager.EXTRA_LEVEL, -1);
            int scale = bat.getIntExtra(android.os.BatteryManager.EXTRA_SCALE, 100);
            int status = bat.getIntExtra(android.os.BatteryManager.EXTRA_STATUS, -1);
            boolean charging = (status == android.os.BatteryManager.BATTERY_STATUS_CHARGING
                    || status == android.os.BatteryManager.BATTERY_STATUS_FULL);
            if (rawTemp == Integer.MIN_VALUE) return;
            double tempC = rawTemp / 10.0;
            int pct = (scale > 0 && level >= 0) ? (int) Math.round(level * 100.0 / scale) : -1;
            String json = String.format(java.util.Locale.US,
                    "{\"temp_c\":%.1f,\"battery\":%d,\"charging\":%s}", tempC, pct, charging ? "true" : "false");
            sendFrame(Protocol.SERVICE_CONTROL_AUDIO, Protocol.MSG_DEVICE_TEMP, json.getBytes(StandardCharsets.UTF_8));
        } catch (Exception ignored) {
        }
    }

    @Override
    public void onDestroy() {
        stopEverything();
        super.onDestroy();
    }
}
