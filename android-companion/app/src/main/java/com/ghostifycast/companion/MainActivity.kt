package com.ghostifycast.companion

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbAccessory
import android.hardware.usb.UsbManager
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import android.widget.Button
import android.widget.EditText
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress

class MainActivity : AppCompatActivity() {

    private val ACTION_USB_PERM = "com.ghostifycast.companion.USB_PERMISSION"
    private val REQ_CAPTURE = 4001

    private lateinit var txtStatus: TextView
    private lateinit var edtHost: EditText

    private var pendingMode = CastService.MODE_WIFI
    private var pendingAccessory: UsbAccessory? = null

    private val usbReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == ACTION_USB_PERM) {
                @Suppress("DEPRECATION")
                val acc = intent.getParcelableExtra<UsbAccessory>(UsbManager.EXTRA_ACCESSORY)
                val granted = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)
                if (granted && acc != null) {
                    pendingMode = CastService.MODE_AOA
                    pendingAccessory = acc
                    requestScreenCapture()
                } else {
                    txtStatus.text = "USB Accessory permission denied."
                }
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        txtStatus = findViewById(R.id.txtStatus)
        edtHost = findViewById(R.id.edtHost)

        ContextCompat.registerReceiver(
            this, usbReceiver, IntentFilter(ACTION_USB_PERM), ContextCompat.RECEIVER_NOT_EXPORTED
        )

        findViewById<Button>(R.id.btnDiscover).setOnClickListener { discoverPc() }
        findViewById<Button>(R.id.btnWifiCast).setOnClickListener {
            pendingMode = CastService.MODE_WIFI
            requestScreenCapture()
        }
        findViewById<Button>(R.id.btnUsbAoa).setOnClickListener { startUsbAoaFlow() }
        findViewById<Button>(R.id.btnStop).setOnClickListener {
            startService(Intent(this, CastService::class.java).setAction(CastService.ACTION_STOP))
            txtStatus.text = "Stopped."
        }

        handleUsbIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleUsbIntent(intent)
    }

    private fun handleUsbIntent(intent: Intent?) {
        if (intent?.action == UsbManager.ACTION_USB_ACCESSORY_ATTACHED) {
            @Suppress("DEPRECATION")
            val acc = intent.getParcelableExtra<UsbAccessory>(UsbManager.EXTRA_ACCESSORY)
            if (acc != null) {
                txtStatus.text = "USB Accessory detected: ${acc.manufacturer}"
                startUsbAoaFlow()
            }
        }
    }

    private fun startUsbAoaFlow() {
        val usb = getSystemService(Context.USB_SERVICE) as UsbManager
        val acc = usb.accessoryList?.firstOrNull {
            it.manufacturer == "GhostifyCast"
        }
        if (acc == null) {
            txtStatus.text = "No AOA host detected. Connect USB cable and start AOA in GhostifyCast PC."
            return
        }
        if (usb.hasPermission(acc)) {
            pendingMode = CastService.MODE_AOA
            pendingAccessory = acc
            requestScreenCapture()
        } else {
            val pi = PendingIntent.getBroadcast(
                this, 0, Intent(ACTION_USB_PERM).setPackage(packageName),
                PendingIntent.FLAG_IMMUTABLE
            )
            usb.requestPermission(acc, pi)
        }
    }

    private fun discoverPc() {
        txtStatus.text = "Searching LAN for GhostifyCast PC…"
        Thread {
            try {
                val ds = DatagramSocket()
                ds.broadcast = true
                ds.soTimeout = 2500
                val payload = "GHOSTIFYCAST_DISCOVER".toByteArray()
                ds.send(DatagramPacket(payload, payload.size, InetAddress.getByName("255.255.255.255"), Protocol.WIFI_DISCOVERY_PORT))
                val buf = ByteArray(1024)
                val reply = DatagramPacket(buf, buf.size)
                ds.receive(reply)
                ds.close()
                val json = JSONObject(String(reply.data, 0, reply.length))
                val ip = reply.address.hostAddress ?: ""
                val name = json.optString("name", ip)
                runOnUiThread {
                    edtHost.setText(ip)
                    txtStatus.text = "Found PC: $name ($ip)"
                }
            } catch (_: Exception) {
                runOnUiThread { txtStatus.text = "No PC found automatically. Enter PC IP manually." }
            }
        }.start()
    }

    private fun requestScreenCapture() {
        val mpm = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        @Suppress("DEPRECATION")
        startActivityForResult(mpm.createScreenCaptureIntent(), REQ_CAPTURE)
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_CAPTURE && resultCode == Activity.RESULT_OK && data != null) {
            val svc = Intent(this, CastService::class.java).apply {
                putExtra(CastService.EXTRA_MODE, pendingMode)
                putExtra(CastService.EXTRA_RESULT_CODE, resultCode)
                putExtra(CastService.EXTRA_RESULT_DATA, data)
                putExtra(CastService.EXTRA_HOST, edtHost.text.toString().trim())
                putExtra(CastService.EXTRA_PORT, Protocol.WIFI_STREAM_PORT)
                pendingAccessory?.let { putExtra(CastService.EXTRA_ACCESSORY, it) }
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) startForegroundService(svc)
            else startService(svc)
            txtStatus.text = "Casting active ($pendingMode)…"
        }
    }

    override fun onDestroy() {
        try { unregisterReceiver(usbReceiver) } catch (_: Exception) {}
        super.onDestroy()
    }
}
