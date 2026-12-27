package com.ghostifycast.companion;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.hardware.usb.UsbAccessory;
import android.hardware.usb.UsbManager;
import android.media.projection.MediaProjectionConfig;
import android.media.projection.MediaProjectionManager;
import android.os.Build;
import android.os.Bundle;
import android.text.InputType;
import android.util.TypedValue;
import android.view.Gravity;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.SeekBar;
import android.widget.Switch;
import android.widget.TextView;

import org.json.JSONObject;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;

/**
 * Ultra-simple GhostifyCast Companion UI with built-in Online & LAN auto-update.
 */
public class MainActivity extends Activity {
    private static final String ACTION_USB_PERM = "com.ghostifycast.companion.USB_PERMISSION";
    private static final int REQ_CAPTURE = 4001;
    private static final int REQ_PERMS = 4002;
    private static final String PREFS = "ghostify_prefs";

    private TextView txtStatus;
    private android.view.View statusDot;
    private LinearLayout statusPill;
    private Button btnUsbRef;
    private Button btnWifiRef;
    private Button btnStopRef;
    private TextView txtAudioToggle;
    private String pendingMode = CastService.MODE_AOA;
    private UsbAccessory pendingAccessory = null;
    private SharedPreferences prefs;
    private boolean audioEnabled = true;
    private String audioMode = CastService.AUDIO_MODE_INTERNAL;
    private int internalVol = 100;
    private int micVol = 100;
    private volatile boolean listeningPrompt = false;
    private java.net.DatagramSocket promptSocket;

    private final BroadcastReceiver receiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            String action = intent.getAction();
            if (ACTION_USB_PERM.equals(action)) {
                @SuppressWarnings("deprecation")
                UsbAccessory acc = intent.getParcelableExtra(UsbManager.EXTRA_ACCESSORY);
                boolean granted = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false);
                if (granted && acc != null) {
                    pendingMode = CastService.MODE_AOA;
                    pendingAccessory = acc;
                    requestScreenCapture();
                } else {
                    setStatus("USB permission denied.");
                }
            } else if (CastService.ACTION_STATUS.equals(action)) {
                String state = intent.getStringExtra(CastService.EXTRA_STATE);
                String msg = intent.getStringExtra(CastService.EXTRA_STATUS_TEXT);
                if (state != null && msg != null) setLiveState(state, msg);
                else if (msg != null) setStatus(msg);
            }
        }
    };

    private int dp(int v) {
        return (int) TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, getResources().getDisplayMetrics());
    }

    private boolean isDarkMode() {
        int mode = getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        return mode == Configuration.UI_MODE_NIGHT_YES;
    }

    private AlertDialog.Builder dialogBuilder() {
        int theme = isDarkMode()
                ? android.R.style.Theme_DeviceDefault_Dialog_Alert
                : android.R.style.Theme_DeviceDefault_Light_Dialog_Alert;
        return new AlertDialog.Builder(this, theme);
    }

    private int cBg() { return Color.parseColor(isDarkMode() ? "#0B1120" : "#F1F5FB"); }
    private int cCard() { return Color.parseColor(isDarkMode() ? "#111A2E" : "#FFFFFF"); }
    private int cSubtle() { return Color.parseColor(isDarkMode() ? "#1E293B" : "#F5F8FD"); }
    private int cBorder() { return Color.parseColor(isDarkMode() ? "#25324D" : "#DFE6F2"); }
    private int cBorderStrong() { return Color.parseColor(isDarkMode() ? "#334466" : "#C8D5EA"); }
    private int cText() { return Color.parseColor(isDarkMode() ? "#F1F5F9" : "#0F172A"); }
    private int cTextMuted() { return Color.parseColor(isDarkMode() ? "#94A3B8" : "#475569"); }
    private int cTextSoft() { return Color.parseColor(isDarkMode() ? "#64748B" : "#64748B"); }
    private int cAccent() { return Color.parseColor("#2563EB"); }
    private int cAccentText() { return Color.parseColor(isDarkMode() ? "#60A5FA" : "#2563EB"); }
    private int cAccentSoft() { return Color.parseColor(isDarkMode() ? "#172554" : "#E8F0FE"); }
    private int cAccentBorder() { return Color.parseColor(isDarkMode() ? "#1E40AF" : "#BFDBFE"); }
    private int cDangerText() { return Color.parseColor(isDarkMode() ? "#F87171" : "#DC2626"); }
    private int cDangerBg() { return Color.parseColor(isDarkMode() ? "#2A1215" : "#FEF2F2"); }
    private int cDangerBorder() { return Color.parseColor(isDarkMode() ? "#7F1D1D" : "#FECACA"); }
    private int cGreenText() { return Color.parseColor(isDarkMode() ? "#34D399" : "#059669"); }
    private int cGreenBg() { return Color.parseColor(isDarkMode() ? "#062A22" : "#ECFDF5"); }
    private int cGreenBorder() { return Color.parseColor(isDarkMode() ? "#065F46" : "#A7F3D0"); }

    private void applySystemBars() {
        try {
            boolean dark = isDarkMode();
            int bg = cBg();
            getWindow().setStatusBarColor(bg);
            getWindow().setNavigationBarColor(bg);
            if (Build.VERSION.SDK_INT >= 23) {
                int flags = getWindow().getDecorView().getSystemUiVisibility();
                if (dark) {
                    flags &= ~android.view.View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
                } else {
                    flags |= android.view.View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
                }
                if (Build.VERSION.SDK_INT >= 26) {
                    if (dark) {
                        flags &= ~android.view.View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                    } else {
                        flags |= android.view.View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                    }
                }
                getWindow().getDecorView().setSystemUiVisibility(flags);
            }
        } catch (Exception ignored) {}
    }

    private GradientDrawable pill(int fill, int stroke, int strokeDp, int radiusDp) {
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(fill);
        gd.setCornerRadius(dp(radiusDp));
        if (strokeDp > 0) gd.setStroke(dp(strokeDp), stroke);
        return gd;
    }

    private Button makePillButton(String label, int textColor, int bgColor, int strokeColor, int heightDp, boolean bold) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setTextSize(bold ? 15 : 13);
        b.setTypeface(null, bold ? Typeface.BOLD : Typeface.NORMAL);
        b.setTextColor(textColor);
        b.setBackground(pill(bgColor, strokeColor, strokeColor == 0 ? 0 : 1, 99));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(heightDp));
        lp.topMargin = dp(10);
        b.setLayoutParams(lp);
        b.setElevation(0);
        return b;
    }

    private TextView makeChip(String label, int textColor, int bgColor, int strokeColor) {
        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setTextSize(12.5f);
        tv.setTypeface(null, Typeface.BOLD);
        tv.setTextColor(textColor);
        tv.setGravity(Gravity.CENTER);
        tv.setPadding(dp(12), dp(9), dp(12), dp(9));
        tv.setBackground(pill(bgColor, strokeColor, 1, 99));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        lp.leftMargin = dp(4);
        lp.rightMargin = dp(4);
        tv.setLayoutParams(lp);
        return tv;
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        prefs = getSharedPreferences(PREFS, MODE_PRIVATE);
        audioEnabled = prefs.getBoolean("audio_enabled", true);
        audioMode = prefs.getString("audio_mode", CastService.AUDIO_MODE_INTERNAL);
        internalVol = prefs.getInt("internal_vol", 100);
        micVol = prefs.getInt("mic_vol", 100);
        CastService.liveAudioMode = audioMode;
        CastService.liveInternalVol = internalVol;
        CastService.liveMicVol = micVol;
        pendingMode = CastService.MODE_AOA;

        buildUi();

        if (!prefs.getBoolean("terms_accepted", false)) {
            showTermsDialog(true);
        }

        // Register receivers (Android 13+)
        IntentFilter filter = new IntentFilter();
        filter.addAction(ACTION_USB_PERM);
        filter.addAction(CastService.ACTION_STATUS);
        if (Build.VERSION.SDK_INT >= 33) {
            registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            registerReceiver(receiver, filter);
        }

        // Runtime permissions
        if (Build.VERSION.SDK_INT >= 23) {
            String[] perms = Build.VERSION.SDK_INT >= 33
                    ? new String[]{Manifest.permission.RECORD_AUDIO, Manifest.permission.POST_NOTIFICATIONS}
                    : new String[]{Manifest.permission.RECORD_AUDIO};
            boolean need = false;
            for (String p : perms) {
                if (checkSelfPermission(p) != PackageManager.PERMISSION_GRANTED) need = true;
            }
            if (need) requestPermissions(perms, REQ_PERMS);
        }

        handleUsbIntent(getIntent());
        startRemotePromptListener();
        if (prefs.getBoolean("terms_accepted", false)) {
            Updater.checkForUpdateSilent(
                    this,
                    prefs.getString("update_url", ""),
                    prefs.getString("last_ip", ""),
                    this::setStatus
            );
        }
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        buildUi();
        setLiveState(CastService.currentState, CastService.currentStatusText);
    }

    private void buildUi() {
        applySystemBars();
        Configuration cfg = getResources().getConfiguration();
        int screenWidthDp = cfg.screenWidthDp;
        boolean wideTablet = (screenWidthDp >= 720 && cfg.orientation == Configuration.ORIENTATION_LANDSCAPE);

        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(cBg());
        scroll.setFillViewport(true);

        LinearLayout outer = new LinearLayout(this);
        outer.setOrientation(LinearLayout.VERTICAL);
        outer.setGravity(Gravity.CENTER);
        outer.setPadding(dp(wideTablet ? 36 : 22), dp(28), dp(wideTablet ? 36 : 22), dp(24));

        // Responsive max-width wrapper so phones stay edge-to-edge and tablets stay crisp & balanced
        LinearLayout shell = new LinearLayout(this);
        shell.setOrientation(wideTablet ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        shell.setGravity(Gravity.CENTER);
        int maxW = wideTablet ? Math.min(screenWidthDp - 72, 820) : Math.min(screenWidthDp - 44, 460);
        LinearLayout.LayoutParams shellLp = new LinearLayout.LayoutParams(
                maxW > 0 ? dp(maxW) : LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
        );
        outer.addView(shell, shellLp);

        // Brand + Status column
        LinearLayout brandCol = new LinearLayout(this);
        brandCol.setOrientation(LinearLayout.VERTICAL);
        brandCol.setGravity(Gravity.CENTER);
        if (wideTablet) {
            LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
            blp.rightMargin = dp(28);
            shell.addView(brandCol, blp);
        } else {
            shell.addView(brandCol, new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT));
        }

        // Mascot + Brand
        int logoBoxDp = wideTablet ? 116 : 98;
        int logoImgDp = wideTablet ? 92 : 78;
        LinearLayout badge = new LinearLayout(this);
        badge.setGravity(Gravity.CENTER);
        badge.setPadding(dp(10), dp(10), dp(10), dp(10));
        badge.setBackground(pill(cCard(), cBorderStrong(), 1, 28));
        ImageView logo = new ImageView(this);
        logo.setImageResource(R.drawable.ghostify_logo);
        logo.setScaleType(ImageView.ScaleType.FIT_CENTER);
        badge.addView(logo, new LinearLayout.LayoutParams(dp(logoImgDp), dp(logoImgDp)));
        brandCol.addView(badge, new LinearLayout.LayoutParams(dp(logoBoxDp), dp(logoBoxDp)));

        LinearLayout titleRow = new LinearLayout(this);
        titleRow.setOrientation(LinearLayout.HORIZONTAL);
        titleRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams trLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        trLp.topMargin = dp(14);
        brandCol.addView(titleRow, trLp);

        TextView title = new TextView(this);
        title.setText("GhostifyCast");
        title.setTextSize(wideTablet ? 28 : 26);
        title.setTypeface(null, Typeface.BOLD);
        title.setTextColor(cText());
        titleRow.addView(title);

        TextView beta = new TextView(this);
        beta.setText("BETA");
        beta.setTextSize(10);
        beta.setTypeface(null, Typeface.BOLD);
        beta.setTextColor(isDarkMode() ? 0xFFFBBF24 : 0xFFB45309);
        beta.setPadding(dp(7), dp(2), dp(7), dp(2));
        beta.setBackground(pill(isDarkMode() ? 0x33F59E0B : 0x26F59E0B, isDarkMode() ? 0x66FBBF24 : 0x66F59E0B, 1, 99));
        LinearLayout.LayoutParams bLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        bLp.leftMargin = dp(8);
        titleRow.addView(beta, bLp);

        TextView ver = new TextView(this);
        ver.setText("v" + Updater.getInstalledVersionName(this));
        ver.setTextSize(11);
        ver.setTypeface(null, Typeface.BOLD);
        ver.setTextColor(cAccentText());
        ver.setPadding(dp(8), dp(2), dp(8), dp(2));
        ver.setBackground(pill(cAccentSoft(), cAccentBorder(), 1, 99));
        LinearLayout.LayoutParams vLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        vLp.leftMargin = dp(8);
        titleRow.addView(ver, vLp);

        // Live status pill with colored dot (Disconnected / Connecting / Live / Paused)
        statusPill = new LinearLayout(this);
        statusPill.setOrientation(LinearLayout.HORIZONTAL);
        statusPill.setGravity(Gravity.CENTER);
        statusPill.setPadding(dp(16), dp(10), dp(16), dp(10));
        statusPill.setBackground(pill(cCard(), cBorder(), 1, 99));
        LinearLayout.LayoutParams sLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        sLp.topMargin = dp(16);
        brandCol.addView(statusPill, sLp);

        statusDot = new android.view.View(this);
        statusDot.setBackground(pill(Color.parseColor("#94A3B8"), 0, 0, 99));
        LinearLayout.LayoutParams dotLp = new LinearLayout.LayoutParams(dp(9), dp(9));
        dotLp.rightMargin = dp(8);
        statusPill.addView(statusDot, dotLp);

        txtStatus = new TextView(this);
        txtStatus.setText("Disconnected");
        txtStatus.setTextSize(13);
        txtStatus.setTypeface(null, Typeface.BOLD);
        txtStatus.setTextColor(cTextMuted());
        statusPill.addView(txtStatus);

        // Controls column
        LinearLayout ctrlCol = new LinearLayout(this);
        ctrlCol.setOrientation(LinearLayout.VERTICAL);
        ctrlCol.setGravity(Gravity.CENTER_HORIZONTAL);
        if (wideTablet) {
            shell.addView(ctrlCol, new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1.15f));
        } else {
            shell.addView(ctrlCol, new LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT));
        }

        // Clean Primary Card — just 3 simple actions!
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(16), dp(10), dp(16), dp(16));
        card.setBackground(pill(cCard(), cBorder(), 1, 22));
        LinearLayout.LayoutParams cLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        cLp.topMargin = dp(wideTablet ? 0 : 18);
        ctrlCol.addView(card, cLp);

        Button btnUsb = makePillButton("Start USB Cast", Color.WHITE, cAccent(), 0, 54, true);
        Button btnWifi = makePillButton("Start Wi-Fi Cast", cText(), cSubtle(), cBorderStrong(), 52, true);
        Button btnStop = makePillButton("Stop Casting", cDangerText(), cDangerBg(), cDangerBorder(), 44, false);
        btnUsbRef = btnUsb;
        btnWifiRef = btnWifi;
        btnStopRef = btnStop;

        card.addView(btnUsb);
        card.addView(btnWifi);
        card.addView(btnStop);

        // Compact bottom utility chips: Audio | IP | Update
        LinearLayout chipRow = new LinearLayout(this);
        chipRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams crLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        crLp.topMargin = dp(16);
        ctrlCol.addView(chipRow, crLp);

        txtAudioToggle = makeChip(audioChipLabel(),
                audioEnabled ? cAccentText() : cTextSoft(),
                cCard(), cBorder());
        TextView chipIp = makeChip("Wi-Fi IP", cTextMuted(), cCard(), cBorder());
        TextView chipUpdate = makeChip("Update", cGreenText(), cGreenBg(), cGreenBorder());

        chipRow.addView(txtAudioToggle);
        chipRow.addView(chipIp);
        chipRow.addView(chipUpdate);

        // One-tap Screen Timeout shortcut (zero permissions — opens Android Display Settings)
        TextView chipTimeout = new TextView(this);
        chipTimeout.setText("Screen Timeout (Display Settings)");
        chipTimeout.setTextSize(12f);
        chipTimeout.setTypeface(null, Typeface.BOLD);
        chipTimeout.setTextColor(cTextMuted());
        chipTimeout.setGravity(Gravity.CENTER);
        chipTimeout.setPadding(dp(14), dp(10), dp(14), dp(10));
        chipTimeout.setBackground(pill(cCard(), cBorder(), 1, 99));
        LinearLayout.LayoutParams toLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        toLp.topMargin = dp(10);
        ctrlCol.addView(chipTimeout, toLp);
        chipTimeout.setOnClickListener(v -> {
            try {
                startActivity(new Intent(android.provider.Settings.ACTION_DISPLAY_SETTINGS));
            } catch (Exception e) {
                setStatus("Open Settings → Display → Screen timeout");
            }
        });

        // Subtle footer link for Terms & Privacy
        TextView legalLink = new TextView(this);
        legalLink.setText("Terms & Privacy");
        legalLink.setTextSize(12);
        legalLink.setTextColor(cTextSoft());
        legalLink.setGravity(Gravity.CENTER);
        legalLink.setPadding(dp(12), dp(14), dp(12), dp(6));
        ctrlCol.addView(legalLink);
        legalLink.setOnClickListener(v -> showTermsDialog(false));

        scroll.addView(outer);
        setContentView(scroll);

        btnUsb.setOnClickListener(v -> startUsbAoaFlow());
        btnWifi.setOnClickListener(v -> startWifiFlowAuto());
        btnStop.setOnClickListener(v -> {
            startService(new Intent(this, CastService.class).setAction(CastService.ACTION_STOP));
            setStatus("Stopped");
        });

        txtAudioToggle.setOnClickListener(v -> showAudioMixerDialog());
        txtAudioToggle.setOnLongClickListener(v -> {
            audioEnabled = !audioEnabled;
            prefs.edit().putBoolean("audio_enabled", audioEnabled).apply();
            updateAudioChip();
            return true;
        });

        chipIp.setOnClickListener(v -> showSettingsDialog());
        chipUpdate.setOnClickListener(v -> Updater.checkForUpdate(
                this,
                prefs.getString("update_url", ""),
                prefs.getString("last_ip", ""),
                this::setStatus
        ));

        // Long-press Update chip to configure custom online HTTPS manifest URL
        chipUpdate.setOnLongClickListener(v -> {
            showUpdateUrlDialog();
            return true;
        });
    }

    /** Listens on UDP 53544 so clicking "Start Mirroring" on Windows pops up casting automatically on this phone. */
    private void startRemotePromptListener() {
        if (listeningPrompt) return;
        listeningPrompt = true;
        new Thread(() -> {
            try {
                promptSocket = new java.net.DatagramSocket(null);
                promptSocket.setReuseAddress(true);
                promptSocket.bind(new java.net.InetSocketAddress(53544));
                byte[] buf = new byte[1024];
                while (listeningPrompt && !promptSocket.isClosed()) {
                    DatagramPacket pkt = new DatagramPacket(buf, buf.length);
                    promptSocket.receive(pkt);
                    String text = new String(pkt.getData(), 0, pkt.getLength(), "UTF-8");
                    if (text.contains("START_WIFI_CAST")) {
                        if (CastService.STATE_LIVE.equals(CastService.currentState)) continue;
                        String host = pkt.getAddress().getHostAddress();
                        try {
                            JSONObject obj = new JSONObject(text);
                            String h = obj.optString("host", "").trim();
                            if (!h.isEmpty()) host = h;
                        } catch (Exception ignored) {}
                        final String finalHost = host;
                        prefs.edit().putString("last_ip", finalHost).apply();
                        runOnUiThread(() -> {
                            setLiveState(CastService.STATE_CONNECTING, "PC requested Wi-Fi cast…");
                            pendingMode = CastService.MODE_WIFI;
                            pendingAccessory = null;
                            requestScreenCapture();
                        });
                    } else if (text.contains("START_USB_CAST")) {
                        if (CastService.STATE_LIVE.equals(CastService.currentState)) continue;
                        runOnUiThread(this::startUsbAoaFlow);
                    }
                }
            } catch (Exception ignored) {
            } finally {
                listeningPrompt = false;
            }
        }, "GhostifyPromptRx").start();
    }

    private String audioChipLabel() {
        if (!audioEnabled) return "Audio: OFF";
        if (CastService.AUDIO_MODE_MIC.equals(audioMode)) return "Audio: Mic";
        if (CastService.AUDIO_MODE_BOTH.equals(audioMode)) return "Audio: Mix";
        return "Audio: Int";
    }

    private void updateAudioChip() {
        if (txtAudioToggle == null) return;
        txtAudioToggle.setText(audioChipLabel());
        txtAudioToggle.setTextColor(audioEnabled ? cAccentText() : cTextSoft());
    }

    private void showAudioMixerDialog() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(20), dp(12), dp(20), dp(8));

        Switch swEnable = new Switch(this);
        swEnable.setText("Send Audio to PC");
        swEnable.setTextSize(14f);
        swEnable.setTypeface(null, Typeface.BOLD);
        swEnable.setTextColor(cText());
        swEnable.setChecked(audioEnabled);
        box.addView(swEnable);

        TextView modeLbl = new TextView(this);
        modeLbl.setText("Audio Source");
        modeLbl.setTextSize(12f);
        modeLbl.setTypeface(null, Typeface.BOLD);
        modeLbl.setTextColor(cTextMuted());
        LinearLayout.LayoutParams mlLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        mlLp.topMargin = dp(14);
        box.addView(modeLbl, mlLp);

        LinearLayout modeRow = new LinearLayout(this);
        modeRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams mrLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        mrLp.topMargin = dp(8);
        box.addView(modeRow, mrLp);

        final TextView chipInt = makeChip("Internal", cTextMuted(), cSubtle(), cBorder());
        final TextView chipMic = makeChip("Mic", cTextMuted(), cSubtle(), cBorder());
        final TextView chipBoth = makeChip("Both", cTextMuted(), cSubtle(), cBorder());
        modeRow.addView(chipInt);
        modeRow.addView(chipMic);
        modeRow.addView(chipBoth);

        final String[] selMode = new String[]{audioMode};
        final int[] selIntVol = new int[]{internalVol};
        final int[] selMicVol = new int[]{micVol};

        final TextView intVolLbl = new TextView(this);
        intVolLbl.setText("Internal Audio Volume: " + selIntVol[0] + "%");
        intVolLbl.setTextSize(12.5f);
        intVolLbl.setTypeface(null, Typeface.BOLD);
        intVolLbl.setTextColor(cText());
        LinearLayout.LayoutParams ivlLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        ivlLp.topMargin = dp(16);
        box.addView(intVolLbl, ivlLp);

        final SeekBar intBar = new SeekBar(this);
        intBar.setMax(100);
        intBar.setProgress(selIntVol[0]);
        box.addView(intBar);

        final TextView micVolLbl = new TextView(this);
        micVolLbl.setText("Microphone Volume: " + selMicVol[0] + "%");
        micVolLbl.setTextSize(12.5f);
        micVolLbl.setTypeface(null, Typeface.BOLD);
        micVolLbl.setTextColor(cText());
        LinearLayout.LayoutParams mvlLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        mvlLp.topMargin = dp(12);
        box.addView(micVolLbl, mvlLp);

        final SeekBar micBar = new SeekBar(this);
        micBar.setMax(100);
        micBar.setProgress(selMicVol[0]);
        box.addView(micBar);

        TextView hint = new TextView(this);
        hint.setText("Tip: Changes apply live while casting. Long-press Audio chip to mute quickly.");
        hint.setTextSize(11.5f);
        hint.setTextColor(cTextSoft());
        LinearLayout.LayoutParams hLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        hLp.topMargin = dp(12);
        box.addView(hint, hLp);

        Runnable refreshModeUi = () -> {
            String m = selMode[0];
            boolean on = swEnable.isChecked();
            TextView[] chips = new TextView[]{chipInt, chipMic, chipBoth};
            String[] keys = new String[]{CastService.AUDIO_MODE_INTERNAL, CastService.AUDIO_MODE_MIC, CastService.AUDIO_MODE_BOTH};
            for (int i = 0; i < chips.length; i++) {
                boolean active = keys[i].equals(m);
                chips[i].setTextColor(active ? Color.WHITE : cTextMuted());
                chips[i].setBackground(pill(
                        active ? cAccent() : cSubtle(),
                        active ? cAccent() : cBorder(),
                        1, 99
                ));
                chips[i].setAlpha(on ? 1f : 0.45f);
            }
            boolean intActive = on && (CastService.AUDIO_MODE_INTERNAL.equals(m) || CastService.AUDIO_MODE_BOTH.equals(m));
            boolean micActive = on && (CastService.AUDIO_MODE_MIC.equals(m) || CastService.AUDIO_MODE_BOTH.equals(m));
            intBar.setEnabled(intActive);
            intVolLbl.setAlpha(intActive ? 1f : 0.4f);
            intBar.setAlpha(intActive ? 1f : 0.4f);
            micBar.setEnabled(micActive);
            micVolLbl.setAlpha(micActive ? 1f : 0.4f);
            micBar.setAlpha(micActive ? 1f : 0.4f);
        };

        swEnable.setOnCheckedChangeListener((btn, checked) -> refreshModeUi.run());
        chipInt.setOnClickListener(v -> { selMode[0] = CastService.AUDIO_MODE_INTERNAL; CastService.liveAudioMode = selMode[0]; refreshModeUi.run(); });
        chipMic.setOnClickListener(v -> { selMode[0] = CastService.AUDIO_MODE_MIC; CastService.liveAudioMode = selMode[0]; refreshModeUi.run(); });
        chipBoth.setOnClickListener(v -> { selMode[0] = CastService.AUDIO_MODE_BOTH; CastService.liveAudioMode = selMode[0]; refreshModeUi.run(); });

        intBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar sb, int p, boolean fromUser) {
                selIntVol[0] = p;
                CastService.liveInternalVol = p;
                intVolLbl.setText("Internal Audio Volume: " + p + "%");
            }
            @Override public void onStartTrackingTouch(SeekBar sb) {}
            @Override public void onStopTrackingTouch(SeekBar sb) {}
        });
        micBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar sb, int p, boolean fromUser) {
                selMicVol[0] = p;
                CastService.liveMicVol = p;
                micVolLbl.setText("Microphone Volume: " + p + "%");
            }
            @Override public void onStartTrackingTouch(SeekBar sb) {}
            @Override public void onStopTrackingTouch(SeekBar sb) {}
        });

        refreshModeUi.run();

        dialogBuilder()
                .setTitle("Audio Mixer")
                .setView(box)
                .setNegativeButton("Cancel", (d, w) -> {
                    CastService.liveAudioMode = audioMode;
                    CastService.liveInternalVol = internalVol;
                    CastService.liveMicVol = micVol;
                })
                .setPositiveButton("Save", (d, w) -> {
                    audioEnabled = swEnable.isChecked();
                    audioMode = selMode[0];
                    internalVol = selIntVol[0];
                    micVol = selMicVol[0];
                    CastService.liveAudioMode = audioMode;
                    CastService.liveInternalVol = internalVol;
                    CastService.liveMicVol = micVol;
                    prefs.edit()
                            .putBoolean("audio_enabled", audioEnabled)
                            .putString("audio_mode", audioMode)
                            .putInt("internal_vol", internalVol)
                            .putInt("mic_vol", micVol)
                            .apply();
                    updateAudioChip();
                })
                .show();
    }

    private void showSettingsDialog() {
        EditText input = new EditText(this);
        input.setHint("e.g. 192.168.0.234");
        input.setText(prefs.getString("last_ip", ""));
        input.setTextColor(cText());
        input.setHintTextColor(cTextSoft());
        input.setInputType(InputType.TYPE_CLASS_TEXT);
        input.setPadding(dp(16), dp(12), dp(16), dp(12));
        dialogBuilder()
                .setTitle("PC Wi-Fi IP")
                .setMessage("Leave blank to auto-discover on your Wi-Fi.")
                .setView(input)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Save", (d, w) -> {
                    String ip = input.getText().toString().trim();
                    prefs.edit().putString("last_ip", ip).apply();
                    setStatus(ip.isEmpty() ? "Auto-discover enabled" : "Saved PC IP: " + ip);
                })
                .show();
    }

    private void showTermsDialog(boolean requireConsent) {
        String msg =
                "Privacy Policy\n"
                + "• Screen video, internal audio, battery %, and device temperature are sent ONLY locally to your PC over USB or Wi-Fi.\n"
                + "• Zero cloud servers, zero ads, zero tracking, zero account required.\n"
                + "• Updates download only from your PC or an HTTPS URL you choose.\n\n"
                + "Terms of Use\n"
                + "• Only cast devices and content you own or have permission to mirror.\n"
                + "• Software is provided \"as is\" for personal use.";
        AlertDialog.Builder b = dialogBuilder()
                .setTitle("Terms & Privacy")
                .setMessage(msg);
        if (requireConsent) {
            b.setCancelable(false)
             .setNegativeButton("Decline", (d, w) -> finish())
             .setPositiveButton("I Agree & Continue", (d, w) -> {
                 prefs.edit().putBoolean("terms_accepted", true).putInt("terms_version", 1).apply();
                 setLiveState(CastService.STATE_DISCONNECTED, "Ready");
             });
        } else {
            b.setPositiveButton("Close", null);
        }
        b.show();
    }

    private void showUpdateUrlDialog() {
        EditText input = new EditText(this);
        input.setHint("https://.../latest.json (blank = LAN PC)");
        input.setText(prefs.getString("update_url", ""));
        input.setTextColor(cText());
        input.setHintTextColor(cTextSoft());
        input.setInputType(InputType.TYPE_TEXT_VARIATION_URI);
        input.setPadding(dp(16), dp(12), dp(16), dp(12));
        dialogBuilder()
                .setTitle("Online Update URL")
                .setMessage("Enter an HTTPS JSON manifest URL (e.g. GitHub Releases), or leave blank to update directly from your GhostifyCast PC over Wi-Fi.")
                .setView(input)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Save", (d, w) -> {
                    prefs.edit().putString("update_url", input.getText().toString().trim()).apply();
                    setStatus("Update source saved");
                })
                .show();
    }

    private void setLiveState(String state, String text) {
        runOnUiThread(() -> {
            txtStatus.setText(text);
            boolean dark = isDarkMode();
            int dotCol, textCol, bgCol, strokeCol;
            boolean active = false;
            if (CastService.STATE_LIVE.equals(state)) {
                dotCol = Color.parseColor("#10B981");
                textCol = cGreenText();
                bgCol = cGreenBg();
                strokeCol = cGreenBorder();
                active = true;
            } else if (CastService.STATE_CONNECTING.equals(state) || CastService.STATE_LOCKED.equals(state)) {
                dotCol = Color.parseColor("#F59E0B");
                textCol = Color.parseColor(dark ? "#FCD34D" : "#92400E");
                bgCol = Color.parseColor(dark ? "#2E2109" : "#FFFBEB");
                strokeCol = Color.parseColor(dark ? "#78350F" : "#FCD34D");
                active = true;
            } else {
                dotCol = Color.parseColor("#EF4444");
                textCol = cTextMuted();
                bgCol = cCard();
                strokeCol = cBorder();
            }
            statusDot.setBackground(pill(dotCol, 0, 0, 99));
            txtStatus.setTextColor(textCol);
            statusPill.setBackground(pill(bgCol, strokeCol, 1, 99));
            if (btnUsbRef != null) btnUsbRef.setAlpha(active ? 0.55f : 1.0f);
            if (btnWifiRef != null) btnWifiRef.setAlpha(active ? 0.55f : 1.0f);
            if (btnStopRef != null) btnStopRef.setAlpha(active ? 1.0f : 0.65f);
        });
    }

    private void setStatus(String text) {
        runOnUiThread(() -> txtStatus.setText(text));
    }

    @Override
    protected void onResume() {
        super.onResume();
        setLiveState(CastService.currentState, CastService.currentStatusText);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleUsbIntent(intent);
    }

    private void handleUsbIntent(Intent intent) {
        if (intent != null && UsbManager.ACTION_USB_ACCESSORY_ATTACHED.equals(intent.getAction())) {
            @SuppressWarnings("deprecation")
            UsbAccessory acc = intent.getParcelableExtra(UsbManager.EXTRA_ACCESSORY);
            if (acc != null) startUsbAoaFlow();
        }
    }

    private void startUsbAoaFlow() {
        UsbManager usb = (UsbManager) getSystemService(Context.USB_SERVICE);
        if (usb == null) {
            setStatus("USB unavailable");
            return;
        }
        UsbAccessory[] list = usb.getAccessoryList();
        UsbAccessory match = null;
        if (list != null) {
            for (UsbAccessory a : list) {
                if ("GhostifyCast".equals(a.getManufacturer())) {
                    match = a;
                    break;
                }
            }
            if (match == null && list.length > 0) match = list[0];
        }
        if (match == null) {
            setStatus("Plug USB cable & click Start Mirroring on PC");
            return;
        }
        if (usb.hasPermission(match)) {
            pendingMode = CastService.MODE_AOA;
            pendingAccessory = match;
            requestScreenCapture();
        } else {
            int flags = Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0;
            Intent permIntent = new Intent(ACTION_USB_PERM).setPackage(getPackageName());
            usb.requestPermission(match, PendingIntent.getBroadcast(this, 0, permIntent, flags));
        }
    }

    private void startWifiFlowAuto() {
        String savedIp = prefs.getString("last_ip", "").trim();
        if (!savedIp.isEmpty()) {
            pendingMode = CastService.MODE_WIFI;
            pendingAccessory = null;
            requestScreenCapture();
            return;
        }
        setStatus("Finding GhostifyCast PC on Wi-Fi…");
        new Thread(() -> {
            DatagramSocket ds = null;
            try {
                ds = new DatagramSocket();
                ds.setBroadcast(true);
                ds.setSoTimeout(2500);
                byte[] msg = "GHOSTIFYCAST_DISCOVER".getBytes();
                ds.send(new DatagramPacket(msg, msg.length,
                        InetAddress.getByName("255.255.255.255"), Protocol.WIFI_DISCOVERY_PORT));
                byte[] buf = new byte[1024];
                DatagramPacket reply = new DatagramPacket(buf, buf.length);
                ds.receive(reply);
                String ip = reply.getAddress().getHostAddress();
                JSONObject obj = new JSONObject(new String(reply.getData(), 0, reply.getLength()));
                String name = obj.optString("name", ip);
                prefs.edit().putString("last_ip", ip).apply();
                runOnUiThread(() -> {
                    setStatus("Found " + name + " (" + ip + ")");
                    pendingMode = CastService.MODE_WIFI;
                    requestScreenCapture();
                });
            } catch (Exception e) {
                setStatus("PC not found — tap Wi-Fi IP to enter manually");
            } finally {
                if (ds != null) ds.close();
            }
        }).start();
    }

    private void requestScreenCapture() {
        MediaProjectionManager mpm = (MediaProjectionManager) getSystemService(Context.MEDIA_PROJECTION_SERVICE);
        if (mpm != null) {
            if (Build.VERSION.SDK_INT >= 34) {
                startActivityForResult(
                        mpm.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay()),
                        REQ_CAPTURE
                );
            } else {
                startActivityForResult(mpm.createScreenCaptureIntent(), REQ_CAPTURE);
            }
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_CAPTURE && resultCode == RESULT_OK && data != null) {
            Intent svc = new Intent(this, CastService.class);
            svc.putExtra(CastService.EXTRA_MODE, pendingMode);
            svc.putExtra(CastService.EXTRA_RESULT_CODE, resultCode);
            svc.putExtra(CastService.EXTRA_RESULT_DATA, data);
            svc.putExtra(CastService.EXTRA_HOST, prefs.getString("last_ip", "").trim());
            svc.putExtra(CastService.EXTRA_PORT, Protocol.WIFI_STREAM_PORT);
            svc.putExtra(CastService.EXTRA_ENABLE_AUDIO, audioEnabled);
            svc.putExtra(CastService.EXTRA_AUDIO_MODE, audioMode);
            svc.putExtra(CastService.EXTRA_INTERNAL_VOL, internalVol);
            svc.putExtra(CastService.EXTRA_MIC_VOL, micVol);
            if (pendingAccessory != null) svc.putExtra(CastService.EXTRA_ACCESSORY, pendingAccessory);
            if (Build.VERSION.SDK_INT >= 26) startForegroundService(svc);
            else startService(svc);
            setStatus("Starting " + (CastService.MODE_AOA.equals(pendingMode) ? "USB" : "Wi-Fi") + " cast…");
        } else if (requestCode == REQ_CAPTURE) {
            setStatus("Cancelled");
        }
    }

    @Override
    protected void onDestroy() {
        listeningPrompt = false;
        if (promptSocket != null) {
            try { promptSocket.close(); } catch (Exception ignored) {}
            promptSocket = null;
        }
        try { unregisterReceiver(receiver); } catch (Exception ignored) {}
        super.onDestroy();
    }
}
