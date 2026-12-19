<p align="center">
  <img src="docs/screenshots/ghostify-logo.png" alt="GhostifyCast Logo" width="110" />
</p>

<h1 align="center">GhostifyCast</h1>

<p align="center">
  Ultra-low-latency <strong>Android-only casting studio for Windows</strong> built in <strong>Rust</strong> (~11.6 MB RAM, ~5.2 MB <code>.exe</code>) — supporting <strong>USB Plug &amp; Play (no USB Debugging)</strong>, <strong>Wi-Fi Cast</strong>, and <strong>ADB / scrcpy</strong>.
</p>

<p align="center">
  <a href="https://github.com/N-narendra/GhostifyCast/raw/main/releases/GhostifyCast-Setup-v1.2.7.exe"><strong>⬇ Download Windows Installer (Setup v1.2.7)</strong></a>
  &nbsp;&nbsp;•&nbsp;&nbsp;
  <a href="https://github.com/N-narendra/GhostifyCast/raw/main/GhostifyCast-v1.2.7-debug.apk"><strong>⬇ Download Android APK (v1.2.7)</strong></a>
</p>

---

## Preview

### Modern Windows UI — Live USB Cast + Phone Temp & Battery
![GhostifyCast Live Mirror UI](docs/screenshots/live-mirror-ui.jpg)

### Smooth Full-Screen Landscape Gaming (USB No-Debug AOA)
![GhostifyCast BGMI USB Cast](docs/screenshots/bgmi-usb-cast.jpg)

---

## Key Features
- **Native Rust Engine (`GhostifyCast-Rust/`):** Standalone `~5.2 MB` Windows executable using only **`~11.6 MB` RAM** and **`0.0%` idle CPU** (`tokio`, `axum`, `rusb` with vendored `libusb`, `rustls`).
- **USB No-Debug (AOA) & Wi-Fi Cast:** Plug in and mirror without enabling USB Debugging, or cast wirelessly on the same Wi-Fi network with auto-discovery.
- **Tiny Android Companion APK (`~164 KB`):** Zero external dependencies, live connection badge, `Stay Awake`, device temperature telemetry, Terms & Privacy consent, and background auto-update checks.
- **GPU WebCodecs Decoding:** Auto-selects `NVIDIA NVDEC`, `AMD AMF`, or `Intel Quick Sync` (with software fallback).
- **Recording & Screenshots:** Instant PNG screenshots and buffered H.264 + AAC MP4 recordings.
- **Virtual Camera (`GhostifyCast Virtual Camera`):** Optional one-click installer for OBS Studio, Discord, Zoom, and browsers.
- **Zero-Cloud Privacy:** 100% local USB / LAN Wi-Fi streaming — no cloud relay, no ads, no tracking.

## Quick Start

### Windows (Native Rust)
```powershell
cd GhostifyCast-Rust
cargo build --release
.\Launch GhostifyCast Rust.bat
```
Or download and run **[GhostifyCast-Setup-v1.2.7.exe](https://github.com/N-narendra/GhostifyCast/raw/main/releases/GhostifyCast-Setup-v1.2.7.exe)** (installs GhostifyCast, creates a Desktop icon & Start Menu shortcut, and bundles `scrcpy`, Virtual Cam & Android APK).

### Android Companion APK
- Download & install **[GhostifyCast-v1.2.7-debug.apk](https://github.com/N-narendra/GhostifyCast/raw/main/GhostifyCast-v1.2.7-debug.apk)** (Android 6.0+).
- Updates automatically over Wi-Fi (`http://<PC_IP>:53543/`) or a custom HTTPS manifest URL.

## Project Structure
```text
├── GhostifyCast-Rust/        # Native Rust Windows backend & launcher (v1.2.7)
├── GhostifyCast/ui/          # Clean HTML / CSS / JS studio interface
├── GhostifyCast/tools/       # Bundled scrcpy v5.1 & UnityCapture Virtual Cam filters
├── android-companion/        # Zero-dependency Android APK source (v1.2.7)
├── docs/screenshots/         # Preview images
├── releases/                 # Pre-built Windows EXE (v1.2.7)
└── GhostifyCast-v1.2.7-debug.apk
```

## License & Privacy
Personal/local casting studio. Use only on devices and content you own or have permission to mirror or record.
