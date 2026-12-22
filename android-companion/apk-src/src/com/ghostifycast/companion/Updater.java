package com.ghostifycast.companion;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import android.util.TypedValue;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.URL;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Fast online & LAN APK self-updater with changelog preview and live download progress bar.
 *
 * Expected JSON manifest format:
 * {
 *   "versionCode": 20,
 *   "versionName": "1.3.1",
 *   "downloadUrl": "https://.../GhostifyCast.apk" (or relative "/apk/download"),
 *   "size": 170000,
 *   "notes": "Bug fixes and improvements"
 * }
 */
public final class Updater {
    public static final int LAN_UPDATE_PORT = 53543;
    public static final String DEFAULT_ONLINE_MANIFEST_URL =
            "https://raw.githubusercontent.com/N-narendra/GhostifyCast/main/updates/android.json";

    public interface StatusCallback {
        void onStatus(String message);
    }

    private Updater() {}

    private static int dp(Activity activity, int v) {
        return (int) TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, v, activity.getResources().getDisplayMetrics());
    }

    public static int getInstalledVersionCode(Activity activity) {
        try {
            PackageInfo pi = activity.getPackageManager().getPackageInfo(activity.getPackageName(), 0);
            if (Build.VERSION.SDK_INT >= 28) return (int) pi.getLongVersionCode();
            return pi.versionCode;
        } catch (Exception e) {
            return 0;
        }
    }

    public static String getInstalledVersionName(Activity activity) {
        try {
            return activity.getPackageManager().getPackageInfo(activity.getPackageName(), 0).versionName;
        } catch (Exception e) {
            return "1.0";
        }
    }

    private static String discoverPcIp() {
        DatagramSocket ds = null;
        try {
            ds = new DatagramSocket();
            ds.setBroadcast(true);
            ds.setSoTimeout(2000);
            byte[] msg = "GHOSTIFYCAST_DISCOVER".getBytes();
            ds.send(new DatagramPacket(msg, msg.length,
                    InetAddress.getByName("255.255.255.255"), Protocol.WIFI_DISCOVERY_PORT));
            byte[] buf = new byte[1024];
            DatagramPacket reply = new DatagramPacket(buf, buf.length);
            ds.receive(reply);
            return reply.getAddress().getHostAddress();
        } catch (Exception e) {
            return null;
        } finally {
            if (ds != null) ds.close();
        }
    }

    private static String httpGetText(String urlStr) throws Exception {
        HttpURLConnection conn = (HttpURLConnection) new URL(urlStr).openConnection();
        conn.setConnectTimeout(4500);
        conn.setReadTimeout(6000);
        conn.setRequestMethod("GET");
        try {
            int code = conn.getResponseCode();
            if (code != 200) throw new Exception("HTTP " + code);
            InputStream in = conn.getInputStream();
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            in.close();
            return out.toString("UTF-8");
        } finally {
            conn.disconnect();
        }
    }

    private static boolean isDark(Activity activity) {
        int mode = activity.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        return mode == Configuration.UI_MODE_NIGHT_YES;
    }

    private static AlertDialog.Builder dialogBuilder(Activity activity) {
        int theme = isDark(activity)
                ? android.R.style.Theme_DeviceDefault_Dialog_Alert
                : android.R.style.Theme_DeviceDefault_Light_Dialog_Alert;
        return new AlertDialog.Builder(activity, theme);
    }

    private static ScrollView makeNotesBox(Activity activity, String notes, int maxHeightDp) {
        boolean dark = isDark(activity);
        ScrollView sv = new ScrollView(activity);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.parseColor(dark ? "#1E293B" : "#F1F5FB"));
        bg.setCornerRadius(dp(activity, 12));
        bg.setStroke(dp(activity, 1), Color.parseColor(dark ? "#334155" : "#DFE6F2"));
        sv.setBackground(bg);

        TextView tv = new TextView(activity);
        tv.setText(notes == null || notes.trim().isEmpty() ? "Performance & stability improvements." : notes.trim());
        tv.setTextSize(12.5f);
        tv.setLineSpacing(dp(activity, 2), 1.05f);
        tv.setTextColor(Color.parseColor(dark ? "#E2E8F0" : "#334155"));
        tv.setPadding(dp(activity, 12), dp(activity, 10), dp(activity, 12), dp(activity, 10));
        sv.addView(tv);

        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(activity, maxHeightDp));
        lp.topMargin = dp(activity, 10);
        sv.setLayoutParams(lp);
        return sv;
    }

    private static void showUpdateReadyDialog(
            Activity activity,
            String localName,
            String remoteName,
            long sizeBytes,
            String notes,
            String dlUrl,
            StatusCallback cb
    ) {
        if (activity.isFinishing()) return;
        String sizeTxt = sizeBytes > 0 ? String.format(" · %.0f KB", sizeBytes / 1024.0) : "";

        LinearLayout container = new LinearLayout(activity);
        container.setOrientation(LinearLayout.VERTICAL);
        container.setPadding(dp(activity, 20), dp(activity, 10), dp(activity, 20), dp(activity, 6));

        boolean dark = isDark(activity);
        TextView meta = new TextView(activity);
        meta.setText("Installed: v" + localName + "  →  New: v" + remoteName + sizeTxt);
        meta.setTextSize(13f);
        meta.setTypeface(null, Typeface.BOLD);
        meta.setTextColor(Color.parseColor(dark ? "#60A5FA" : "#2563EB"));
        container.addView(meta);

        TextView label = new TextView(activity);
        label.setText("What's New");
        label.setTextSize(12f);
        label.setTypeface(null, Typeface.BOLD);
        label.setTextColor(Color.parseColor(dark ? "#94A3B8" : "#475569"));
        LinearLayout.LayoutParams lblLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lblLp.topMargin = dp(activity, 12);
        container.addView(label, lblLp);

        container.addView(makeNotesBox(activity, notes, 120));

        dialogBuilder(activity)
                .setTitle("Update v" + remoteName + " Ready")
                .setView(container)
                .setNegativeButton("Later", null)
                .setPositiveButton("Update Now", (d, w) -> downloadAndInstall(activity, dlUrl, remoteName, notes, sizeBytes, cb))
                .show();
    }

    /** Silent background update check — only pops up a dialog when a newer version is available. */
    public static void checkForUpdateSilent(Activity activity, String customManifestUrl, String pcHost, StatusCallback cb) {
        new Thread(() -> {
            String manifestUrl = null;
            String baseOrigin = null;
            try {
                String candidate = (customManifestUrl != null && !customManifestUrl.trim().isEmpty())
                        ? customManifestUrl.trim()
                        : DEFAULT_ONLINE_MANIFEST_URL;
                if (!candidate.isEmpty()) {
                    manifestUrl = candidate;
                } else {
                    String host = (pcHost != null && !pcHost.trim().isEmpty()) ? pcHost.trim() : discoverPcIp();
                    if (host == null || host.isEmpty()) return;
                    baseOrigin = "http://" + host + ":" + LAN_UPDATE_PORT;
                    manifestUrl = baseOrigin + "/apk/latest";
                }
                String raw = httpGetText(manifestUrl);
                JSONObject obj = new JSONObject(raw);
                int remoteCode = obj.optInt("versionCode", 0);
                String remoteName = obj.optString("versionName", "?");
                String dlUrl = obj.optString("downloadUrl", "");
                String notes = obj.optString("notes", "Performance & stability update.");
                long size = obj.optLong("size", 0);
                if (dlUrl.startsWith("/") && baseOrigin != null) {
                    dlUrl = baseOrigin + dlUrl;
                }
                int localCode = getInstalledVersionCode(activity);
                String localName = getInstalledVersionName(activity);
                if (remoteCode > localCode && !dlUrl.isEmpty() && !activity.isFinishing()) {
                    final String finalDlUrl = dlUrl;
                    activity.runOnUiThread(() -> showUpdateReadyDialog(
                            activity, localName, remoteName, size, notes, finalDlUrl, cb));
                }
            } catch (Exception ignored) {
                // Silent by design: never bother user when offline or server is closed.
            }
        }, "GhostifyAutoUpdate").start();
    }

    public static void checkForUpdate(Activity activity, String customManifestUrl, String pcHost, StatusCallback cb) {
        cb.onStatus("Checking for updates…");
        new Thread(() -> {
            String manifestUrl = null;
            String baseOrigin = null;
            try {
                String candidate = (customManifestUrl != null && !customManifestUrl.trim().isEmpty())
                        ? customManifestUrl.trim()
                        : DEFAULT_ONLINE_MANIFEST_URL;

                if (!candidate.isEmpty()) {
                    manifestUrl = candidate;
                } else {
                    String host = (pcHost != null && !pcHost.trim().isEmpty()) ? pcHost.trim() : discoverPcIp();
                    if (host == null || host.isEmpty()) {
                        cb.onStatus("No update server found. Set URL or connect Wi-Fi.");
                        return;
                    }
                    baseOrigin = "http://" + host + ":" + LAN_UPDATE_PORT;
                    manifestUrl = baseOrigin + "/apk/latest";
                }

                String raw = httpGetText(manifestUrl);
                JSONObject obj = new JSONObject(raw);
                int remoteCode = obj.optInt("versionCode", 0);
                String remoteName = obj.optString("versionName", "?");
                String dlUrl = obj.optString("downloadUrl", "");
                String notes = obj.optString("notes", "Performance & stability update.");
                long size = obj.optLong("size", 0);

                if (dlUrl.startsWith("/") && baseOrigin != null) {
                    dlUrl = baseOrigin + dlUrl;
                }

                int localCode = getInstalledVersionCode(activity);
                String localName = getInstalledVersionName(activity);

                if (remoteCode > localCode && !dlUrl.isEmpty()) {
                    final String finalDlUrl = dlUrl;
                    activity.runOnUiThread(() -> {
                        cb.onStatus("Update v" + remoteName + " available!");
                        showUpdateReadyDialog(activity, localName, remoteName, size, notes, finalDlUrl, cb);
                    });
                } else {
                    cb.onStatus("Up to date (v" + localName + ")");
                }
            } catch (Exception e) {
                cb.onStatus("Update check failed: " + e.getMessage());
            }
        }, "GhostifyUpdateCheck").start();
    }

    private static void downloadAndInstall(
            Activity activity,
            String urlStr,
            String versionName,
            String notes,
            long hintSize,
            StatusCallback cb
    ) {
        final AtomicBoolean cancelled = new AtomicBoolean(false);

        LinearLayout box = new LinearLayout(activity);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(activity, 20), dp(activity, 12), dp(activity, 20), dp(activity, 8));

        boolean dark = isDark(activity);
        TextView pctTxt = new TextView(activity);
        pctTxt.setText("Starting download…");
        pctTxt.setTextSize(13f);
        pctTxt.setTypeface(null, Typeface.BOLD);
        pctTxt.setTextColor(Color.parseColor(dark ? "#F1F5F9" : "#0F172A"));
        box.addView(pctTxt);

        ProgressBar bar = new ProgressBar(activity, null, android.R.attr.progressBarStyleHorizontal);
        bar.setMax(100);
        bar.setProgress(0);
        bar.setIndeterminate(true);
        LinearLayout.LayoutParams barLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, dp(activity, 18));
        barLp.topMargin = dp(activity, 10);
        box.addView(bar, barLp);

        TextView notesLabel = new TextView(activity);
        notesLabel.setText("Changelog");
        notesLabel.setTextSize(12f);
        notesLabel.setTypeface(null, Typeface.BOLD);
        notesLabel.setTextColor(Color.parseColor(dark ? "#94A3B8" : "#475569"));
        LinearLayout.LayoutParams nlLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        nlLp.topMargin = dp(activity, 12);
        box.addView(notesLabel, nlLp);

        box.addView(makeNotesBox(activity, notes, 95));

        final AlertDialog dlg = dialogBuilder(activity)
                .setTitle("Downloading v" + versionName + "…")
                .setView(box)
                .setCancelable(false)
                .setNegativeButton("Cancel", (d, w) -> {
                    cancelled.set(true);
                    cb.onStatus("Update cancelled");
                })
                .create();
        dlg.show();

        cb.onStatus("Downloading v" + versionName + "…");
        new Thread(() -> {
            HttpURLConnection conn = null;
            File outFile = new File(activity.getCacheDir(), "update.apk");
            try {
                conn = (HttpURLConnection) new URL(urlStr).openConnection();
                conn.setConnectTimeout(6000);
                conn.setReadTimeout(20000);
                int code = conn.getResponseCode();
                if (code != 200) throw new Exception("HTTP " + code);

                long total = conn.getContentLength();
                if (total <= 0 && hintSize > 0) total = hintSize;
                if (outFile.exists()) outFile.delete();

                InputStream in = conn.getInputStream();
                FileOutputStream out = new FileOutputStream(outFile);
                byte[] buf = new byte[8192];
                long got = 0;
                int lastPct = -1;
                int n;
                while ((n = in.read(buf)) > 0) {
                    if (cancelled.get()) {
                        out.close();
                        in.close();
                        if (outFile.exists()) outFile.delete();
                        return;
                    }
                    out.write(buf, 0, n);
                    got += n;
                    final long curGot = got;
                    final long curTotal = total;
                    if (curTotal > 0) {
                        final int pct = (int) Math.min(100, (curGot * 100) / curTotal);
                        if (pct >= lastPct + 2 || pct == 100) {
                            lastPct = pct;
                            final String label = String.format("%d%%  ·  %.0f KB / %.0f KB",
                                    pct, curGot / 1024.0, curTotal / 1024.0);
                            activity.runOnUiThread(() -> {
                                if (!cancelled.get()) {
                                    bar.setIndeterminate(false);
                                    bar.setProgress(pct);
                                    pctTxt.setText(label);
                                }
                            });
                            if (pct % 10 == 0 || pct == 100) {
                                cb.onStatus("Downloading v" + versionName + "… " + pct + "%");
                            }
                        }
                    } else {
                        final String label = String.format("Downloaded %.0f KB…", curGot / 1024.0);
                        activity.runOnUiThread(() -> {
                            if (!cancelled.get()) pctTxt.setText(label);
                        });
                    }
                }
                out.flush();
                out.close();
                in.close();

                activity.runOnUiThread(() -> {
                    try { if (dlg.isShowing()) dlg.dismiss(); } catch (Exception ignored) {}
                    if (!cancelled.get()) launchInstaller(activity, outFile, cb);
                });
            } catch (Exception e) {
                activity.runOnUiThread(() -> {
                    try { if (dlg.isShowing()) dlg.dismiss(); } catch (Exception ignored) {}
                });
                if (!cancelled.get()) {
                    cb.onStatus("Download failed: " + e.getMessage());
                }
            } finally {
                if (conn != null) conn.disconnect();
            }
        }, "GhostifyUpdateDownload").start();
    }

    private static void launchInstaller(Activity activity, File apkFile, StatusCallback cb) {
        if (Build.VERSION.SDK_INT >= 26 && !activity.getPackageManager().canRequestPackageInstalls()) {
            cb.onStatus("Allow 'Install unknown apps', then tap Update again.");
            Intent perm = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:" + activity.getPackageName()));
            activity.startActivity(perm);
            return;
        }
        try {
            Uri uri = ApkFileProvider.getUpdateUri();
            Intent install = new Intent(Intent.ACTION_VIEW);
            install.setDataAndType(uri, "application/vnd.android.package-archive");
            install.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION);
            activity.startActivity(install);
            cb.onStatus("Tap Install to finish updating!");
        } catch (Exception e) {
            cb.onStatus("Install error: " + e.getMessage());
        }
    }
}
