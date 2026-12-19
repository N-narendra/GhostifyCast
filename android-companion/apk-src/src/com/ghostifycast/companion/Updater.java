package com.ghostifycast.companion;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.pm.PackageInfo;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;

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

/**
 * Fast online & LAN APK self-updater.
 *
 * Expected JSON manifest format:
 * {
 *   "versionCode": 11,
 *   "versionName": "1.1.1",
 *   "downloadUrl": "https://.../GhostifyCast.apk" (or relative "/apk/download"),
 *   "notes": "Bug fixes and improvements"
 * }
 */
public final class Updater {
    public static final int LAN_UPDATE_PORT = 53543;
    // Public GitHub online update manifest (overridden if user sets a custom URL)
    public static final String DEFAULT_ONLINE_MANIFEST_URL =
            "https://raw.githubusercontent.com/N-narendra/GhostifyCast/main/updates/android.json";

    public interface StatusCallback {
        void onStatus(String message);
    }

    private Updater() {}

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
                    String sizeTxt = size > 0 ? String.format(" (%.0f KB)", size / 1024.0) : "";
                    activity.runOnUiThread(() -> {
                        if (activity.isFinishing()) return;
                        new AlertDialog.Builder(activity)
                                .setTitle("Update v" + remoteName + " Ready")
                                .setMessage("Installed: v" + localName + "\nAvailable: v" + remoteName + sizeTxt + "\n\n" + notes)
                                .setNegativeButton("Later", null)
                                .setPositiveButton("Update Now", (d, w) -> downloadAndInstall(activity, finalDlUrl, remoteName, cb))
                                .show();
                    });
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
                    String sizeTxt = size > 0 ? String.format(" (%.0f KB)", size / 1024.0) : "";
                    activity.runOnUiThread(() -> {
                        cb.onStatus("Update v" + remoteName + " available!");
                        new AlertDialog.Builder(activity)
                                .setTitle("Update v" + remoteName + " Ready")
                                .setMessage("Installed: v" + localName + "\nAvailable: v" + remoteName + sizeTxt + "\n\n" + notes)
                                .setNegativeButton("Later", null)
                                .setPositiveButton("Update Now", (d, w) -> downloadAndInstall(activity, finalDlUrl, remoteName, cb))
                                .show();
                    });
                } else {
                    cb.onStatus("Up to date (v" + localName + ")");
                }
            } catch (Exception e) {
                cb.onStatus("Update check failed: " + e.getMessage());
            }
        }, "GhostifyUpdateCheck").start();
    }

    private static void downloadAndInstall(Activity activity, String urlStr, String versionName, StatusCallback cb) {
        cb.onStatus("Downloading v" + versionName + "…");
        new Thread(() -> {
            HttpURLConnection conn = null;
            try {
                conn = (HttpURLConnection) new URL(urlStr).openConnection();
                conn.setConnectTimeout(6000);
                conn.setReadTimeout(20000);
                int code = conn.getResponseCode();
                if (code != 200) throw new Exception("HTTP " + code);

                long total = conn.getContentLength();
                File outFile = new File(activity.getCacheDir(), "update.apk");
                if (outFile.exists()) outFile.delete();

                InputStream in = conn.getInputStream();
                FileOutputStream out = new FileOutputStream(outFile);
                byte[] buf = new byte[16384];
                long got = 0;
                int lastPct = -1;
                int n;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                    got += n;
                    if (total > 0) {
                        int pct = (int) ((got * 100) / total);
                        if (pct >= lastPct + 10 || pct == 100) {
                            lastPct = pct;
                            cb.onStatus("Downloading v" + versionName + "… " + pct + "%");
                        }
                    }
                }
                out.flush();
                out.close();
                in.close();

                activity.runOnUiThread(() -> launchInstaller(activity, outFile, cb));
            } catch (Exception e) {
                cb.onStatus("Download failed: " + e.getMessage());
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
