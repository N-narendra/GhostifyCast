# GhostifyCast

Ultra-low-latency **Android-only casting studio for Windows** — supporting **USB Plug & Play (no USB Debugging)**, **Wi-Fi Cast**, and **ADB / scrcpy**, with **OBS Virtual Camera**, **MP4 + AAC Recording**, **Screenshots**, **Live Phone Temperature**, **Stay Awake**, and **built-in Auto-Updates**.

## Direct Downloads (v1.2.7)
- **Windows App (`.exe`, ~5.2 MB):** [Download GhostifyCast-v1.2.7-win-x64.exe](https://github.com/N-narendra/GhostifyCast/raw/main/releases/GhostifyCast-v1.2.7-win-x64.exe)
- **Android Companion APK (`~164 KB`):** [Download GhostifyCast-v1.2.7-debug.apk](https://github.com/N-narendra/GhostifyCast/raw/main/GhostifyCast-v1.2.7-debug.apk)

## Highlights
- **Native Rust Desktop Engine (`GhostifyCast-Rust/`):** Standalone `~5.2 MB` Windows `.exe` using only **`~11.6 MB` RAM** (`0.0%` idle CPU), powered by `tokio`, `axum`, `rusb` (vendored `libusb`), and `rustls`.
- **Android Companion APK (`v1.2.7`):** Tiny `164 KB` zero-dependency Java APK (`android-companion/apk-src/`) with USB No-Debug (AOA 1.0/2.0), Wi-Fi auto-discovery, live connection badge, `Stay Awake`, device temperature telemetry, Terms & Privacy consent, and background auto-update checks.
- **USB No-Debug (AOA) & Wi-Fi Cast:** Works out of the box without enabling USB Debugging, plus bundled `scrcpy v5.1` support for ADB mode.
- **GPU WebCodecs Decoding:** Smooth 60 FPS H.264 decoding with auto-selected hardware acceleration (`NVIDIA NVDEC`, `AMD AMF`, `Intel Quick Sync`, or software fallback).
- **Virtual Camera (`GhostifyCast Virtual Camera`):** Ready for OBS Studio, Discord, Zoom, and browsers with aspect ratio, crop, zoom, blur/green background fill, and rotation controls.
- **Zero-Cloud Privacy:** 100% local USB / LAN Wi-Fi streaming — no cloud relay, no ads, no tracking.

## Quick Start

### Windows (Native Rust — Recommended)
```powershell
cd GhostifyCast-Rust
cargo build --release
.\Launch GhostifyCast Rust.bat
```

### Android Companion APK
- Install **`GhostifyCast-v1.2.7-debug.apk`** on your Android phone (Android 6.0+).
- Future updates push automatically over Wi-Fi (`http://<PC_IP>:53543/`) or a custom HTTPS JSON manifest URL.

### Windows (Python Fallback)
```powershell
cd GhostifyCast
.\Launch GhostifyCast.bat
```

## Project Structure
```text
├── GhostifyCast-Rust/        # Native Rust Windows server & launcher (v1.2.7)
├── GhostifyCast/             # Shared UI (HTML/CSS/JS), Python backend, scrcpy & Virtual Cam tools
├── android-companion/        # Zero-dependency Android APK source (v1.2.7)
└── GhostifyCast-v1.2.7-debug.apk
```

## License & Privacy
Personal/local casting studio. Use only on devices and content you own or have permission to mirror or record.
