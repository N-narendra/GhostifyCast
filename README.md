<p align="center">
  <img src="docs/screenshots/ghostify-logo.png" alt="GhostifyCast Logo" width="110" />
</p>

<h1 align="center">GhostifyCast</h1>

<p align="center">
  Ultra-low-latency <strong>Android-only casting studio for Windows</strong> built in <strong>Rust</strong> (~11.6 MB RAM, 0.0% idle CPU) — supporting <strong>USB Plug &amp; Play (no USB Debugging)</strong>, <strong>Wi-Fi Cast</strong>, and <strong>ADB / scrcpy</strong>.
</p>

<p align="center">
  <a href="https://github.com/N-narendra/GhostifyCast/raw/main/releases/GhostifyCast-Setup-v1.2.7.exe"><strong>⬇ Download Windows Installer (Setup v1.2.7)</strong></a>
  &nbsp;&nbsp;•&nbsp;&nbsp;
  <a href="https://github.com/N-narendra/GhostifyCast/raw/main/GhostifyCast-v1.2.7-debug.apk"><strong>⬇ Download Android APK (v1.2.7)</strong></a>
</p>

---

## Preview

### Home Screen — Ready to Cast (USB Plug & Play, Wi-Fi Cast, ADB)
![GhostifyCast Home Screen](docs/screenshots/home-ready.jpg)

### Live USB Cast + Phone Temp & Battery
![GhostifyCast Live Mirror UI](docs/screenshots/live-mirror-ui.jpg)

### Smooth Full-Screen Landscape Gaming (USB No-Debug AOA)
![GhostifyCast BGMI USB Cast](docs/screenshots/bgmi-usb-cast.jpg)

### Virtual Camera (OBS, Discord, Zoom & Meet)
![GhostifyCast Virtual Camera](docs/screenshots/virtual-cam.jpg)

### USB Drivers Status
![GhostifyCast USB Drivers](docs/screenshots/usb-drivers.png)

### System Capabilities & Auto-Updates
![GhostifyCast System Capabilities and Updates](docs/screenshots/system-updates.png)

---

## Key Features
- **Native Rust Engine (`GhostifyCast-Rust/`):** Lightweight `~12.3 MB` full Windows installer (`Setup.exe`) using only **`~11.6 MB` RAM** and **`0.0%` idle CPU** (`tokio`, `axum`, `rusb` with vendored `libusb`, `rustls`).
- **One-Click Windows Installer (`Setup.exe`):** Installs GhostifyCast cleanly with **Desktop & Start Menu shortcuts**, **Terms & Privacy consent**, **Open-Source Notices**, and Add/Remove Programs uninstaller.
- **USB No-Debug (AOA) & Wi-Fi Cast:** Plug in and mirror without enabling USB Debugging, or cast wirelessly over your local Wi-Fi network with auto-discovery and remote start prompt.
- **Tiny Android Companion APK (`~164 KB`):** Zero external dependencies, live connection status badge, `Stay Awake`, device temperature & battery telemetry, and Terms & Privacy consent.
- **Live Per-App Telemetry:** Real-time **GhostifyCast CPU %**, **RAM MB**, **FPS**, **latency**, and **phone temperature**.
- **Auto Hardware Detection:** Detects CPU architecture, GPU decoder (`NVIDIA NVDEC`, `AMD AMF`, `Intel Quick Sync`, or software fallback), system RAM, and recommends the best quality preset.
- **Virtual Camera (`GhostifyCast Virtual Camera`):** Ready for OBS Studio, Discord, Zoom, and browsers with aspect ratio, crop, zoom, blur/green background fill, and rotation controls.
- **Recording & Screenshots:** Instant PNG screenshots and buffered H.264 + AAC MP4 recordings.
- **Automatic GitHub Updates:** Both Windows and Android silently check [`updates/windows.json`](updates/windows.json) and [`updates/android.json`](updates/android.json) in the background and pop up when a new release is ready.
- **Zero-Cloud Privacy:** 100% local USB / LAN Wi-Fi streaming — no cloud relay, no ads, no tracking.

## Quick Start

### Windows (Recommended)
1. Download & run **[GhostifyCast-Setup-v1.2.7.exe](https://github.com/N-narendra/GhostifyCast/raw/main/releases/GhostifyCast-Setup-v1.2.7.exe)**.
2. Accept the **Terms of Use & Privacy Policy**, review **Open-Source Notices**, and finish setup (creates a Desktop icon automatically).
3. Launch **GhostifyCast** — the built-in Setup Wizard checks your drivers and guides you through connecting.

### Build from Source (Rust)
```powershell
cd GhostifyCast-Rust
cargo build --release
.\Launch GhostifyCast Rust.bat
```

### Android Companion APK
- Download & install **[GhostifyCast-v1.2.7-debug.apk](https://github.com/N-narendra/GhostifyCast/raw/main/GhostifyCast-v1.2.7-debug.apk)** (Android 6.0+).
- Future updates push automatically over Wi-Fi or straight from GitHub (`updates/android.json`).

## Project Structure
```text
├── GhostifyCast-Rust/        # Native Rust Windows backend & launcher (v1.2.7)
├── GhostifyCast/ui/          # Clean HTML / CSS / JS studio interface
├── GhostifyCast/tools/       # Bundled scrcpy v5.1 & UnityCapture Virtual Cam filters
├── android-companion/        # Zero-dependency Android APK source (v1.2.7)
├── updates/                  # Live GitHub auto-update manifests (windows.json, android.json)
├── docs/                     # Screenshots, Terms & Privacy, Open-Source Notices
├── releases/                 # GhostifyCast-Setup-v1.2.7.exe & portable EXE
├── GhostifyCast-Setup.iss    # Inno Setup 6 Windows installer script
└── GhostifyCast-v1.2.7-debug.apk
```

## Terms, Privacy & Open-Source Credits
- **[Changelog](CHANGELOG.md)**
- **[Terms of Use, Privacy Policy & User Consent](docs/TERMS_AND_PRIVACY.txt)**
- **[Open-Source Software Notices & Credits](docs/OPEN_SOURCE_NOTICES.txt)**

Includes open-source components under their respective licenses: `genymobile/scrcpy` (Apache-2.0), `schellingb/UnityCapture` (MIT), `libusb`/`rusb` (LGPL-2.1/MIT), and the Rust ecosystem (`tokio`, `axum`, `reqwest`, `rustls`). UI inspiration from `RayrenSX/iPhoneMirror`.
