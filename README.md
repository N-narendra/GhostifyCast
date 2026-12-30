<p align="center">
  <img src="docs/screenshots/ghostify-logo.png" alt="GhostifyCast Logo" width="110" />
</p>

<h1 align="center">GhostifyCast</h1>

<p align="center">
  Ultra-low-latency <strong>Android-only casting studio for Windows</strong> built in <strong>Rust</strong> (~11.6 MB RAM, 0.0% idle CPU) — supporting <strong>USB Plug &amp; Play (no USB Debugging)</strong>, <strong>Wi-Fi Cast</strong>, and <strong>ADB / scrcpy</strong>.
</p>

<p align="center">
  <a href="https://github.com/N-narendra/GhostifyCast/raw/main/releases/GhostifyCast-Setup-v1.6.18.exe"><strong>⬇ Download Windows Installer (Setup v1.6.18)</strong></a>
  &nbsp;&nbsp;•&nbsp;&nbsp;
  <a href="https://github.com/N-narendra/GhostifyCast/raw/main/GhostifyCast-v1.3.7-debug.apk"><strong>⬇ Download Android APK (v1.3.7)</strong></a>
</p>

---

## Preview

### Home Screen — Ready to Cast (USB Plug & Play, Wi-Fi Cast, ADB)
![GhostifyCast Home Screen](docs/screenshots/home-ready.jpg)

### Virtual Camera (OBS, Discord, Zoom & Meet)
![GhostifyCast Virtual Camera](docs/screenshots/virtual-cam.jpg)

### USB Drivers Status
![GhostifyCast USB Drivers](docs/screenshots/usb-drivers.png)

### System Capabilities & Auto-Updates
![GhostifyCast System Capabilities and Updates](docs/screenshots/system-updates.png)

---

## Key Features
- **Native Rust Engine (`GhostifyCast-Rust/`):** Compact `~17.6 MB` full Windows installer (`Setup.exe`) using minimal RAM and `0.0%` idle CPU (`tokio`, `axum`, `rusb` with vendored `libusb`, `rustls`).
- **One-Click Windows Installer (`Setup.exe`):** Installs cleanly with **Desktop & Start Menu shortcuts**, **Terms & Privacy consent**, **Open-Source Notices**, silent auto-updating, and an Add/Remove Programs uninstaller.
- **Native 1-Click WinUSB Driver Setup (`libwdi`):** Built-in `wdi-simple.exe` (compiled from `pbatard/libwdi v1.5.1`) installs **WinUSB** for your exact detected Android phone or tablet (Samsung Galaxy Tab/Phone, Google Pixel, OnePlus, Xiaomi, Oppo, Realme, Vivo, Lenovo, etc.) with one click — no dropdowns or menus! Classic **Zadig 2.9** is also bundled offline as an optional fallback.
- **USB No-Debug (AOA) & Wi-Fi Cast:** Plug in and mirror without enabling USB Debugging, or cast wirelessly over your local Wi-Fi network with auto-discovery, smooth jitter-buffered audio, and remote start prompt.
- **Android Companion APK `v1.3.7` (`~169 KB`):** Zero external dependencies, **system-based Dark Mode**, **tablet & foldable support** (split-screen + landscape two-column layout), **Mic / Internal Audio Mixer** with live volume sliders, **In-App Update Progress Bar**, one-tap **Screen Timeout** shortcut, `Stay Awake`, device temperature & battery telemetry, and Terms & Privacy consent.
- **Audio Mute & Volume Slider:** Real-time Web Audio `GainNode` volume slider (`0–100%`) and mute toggle in the top toolbar and **Virtual Camera** tab (with OBS/Discord audio routing guide).
- **Ultra-Low-Latency Virtual Camera (`GhostifyCast Virtual Camera`):** Native Rust DirectShow shared-memory feed for OBS Studio, Discord, Zoom, and browsers with aspect ratio, crop, zoom, blur/green background fill, and rotation controls.
- **Rotation-Safe HW-Accelerated Recording & In-App Player:** Splits MP4 segments cleanly on orientation changes and normalizes with **NVENC / AMF / QSV** GPU acceleration (with `libx264` fallback), plus a built-in **MP4 Video Player & Lightbox** with seeking and `Copy` / `Cut` / `Share` / `Info` / `Delete` actions.
- **One-Click FFmpeg Auto-Setup:** Fast built-in `curl.exe` + `tar.exe` downloader right inside **Settings** and the **First-Run Setup Wizard** (with automatic prompt modal when recording without FFmpeg).
- **Built-In Log Reader & Diagnostics:** Live filterable logs (`All` / `Info` / `Errors`) with 5 MB auto-rotation and one-click **Export Logs (.zip)** straight to your **Downloads** folder.
- **Dedicated Windows Stay Awake & Live Telemetry:** OS-level `SetThreadExecutionState` thread plus real-time **GhostifyCast CPU %**, **RAM MB**, **FPS**, **latency**, and **phone temperature**.
- **Automatic GitHub Updates:** Both Windows and Android silently check [`updates/windows.json`](updates/windows.json) and [`updates/android.json`](updates/android.json) in the background and install cleanly with user consent.
- **Zero-Cloud Privacy:** 100% local USB / LAN Wi-Fi streaming — no cloud relay, no ads, no tracking.

## Quick Start

### Windows (Recommended)
1. Download & run **[GhostifyCast-Setup-v1.6.18.exe](https://github.com/N-narendra/GhostifyCast/raw/main/releases/GhostifyCast-Setup-v1.6.18.exe)** (`~17.6 MB`).
2. Accept the **Terms of Use & Privacy Policy**, review **Open-Source Notices**, and finish setup (creates a Desktop icon automatically).
3. Launch **GhostifyCast** — the built-in Setup Wizard checks **FFmpeg**, **Virtual Camera**, and **USB Drivers**, and offers 1-click setup for each.

### Build from Source (Rust)
```powershell
cd GhostifyCast-Rust
cargo build --release
.\Launch GhostifyCast Rust.bat
```

### Android Companion APK
- Download & install **[GhostifyCast-v1.3.7-debug.apk](https://github.com/N-narendra/GhostifyCast/raw/main/GhostifyCast-v1.3.7-debug.apk)** (`~169 KB`, Android 6.0+).
- Future updates push automatically over Wi-Fi or straight from GitHub (`updates/android.json`).

## Project Structure
```text
├── GhostifyCast-Rust/        # Native Rust Windows backend & launcher (v1.6.18)
├── GhostifyCast/ui/          # Clean HTML / CSS / JS studio interface
├── GhostifyCast/tools/       # Bundled wdi-simple.exe, Zadig 2.9, scrcpy v5.1 & UnityCapture Virtual Cam
├── android-companion/        # Zero-dependency Android APK source (v1.3.7)
├── updates/                  # Live GitHub auto-update manifests (windows.json, android.json)
├── docs/                     # Screenshots, Terms & Privacy, Open-Source Notices
├── releases/                 # GhostifyCast-Setup-v1.6.18.exe & portable EXE
├── GhostifyCast-Setup.iss    # Inno Setup 6 Windows installer script
└── GhostifyCast-v1.3.7-debug.apk
```

## License, Terms, Privacy & Open-Source Credits
- **[License — GNU GPL v3.0](LICENSE)**
- **[Changelog](CHANGELOG.md)**
- **[Terms of Use, Privacy Policy & User Consent](docs/TERMS_AND_PRIVACY.txt)**
- **[Open-Source Software Notices & Credits](docs/OPEN_SOURCE_NOTICES.txt)**

Includes open-source components under their respective licenses: `pbatard/libwdi` / Zadig (GPL-3.0 / LGPL-3.0), `genymobile/scrcpy` (Apache-2.0), `schellingb/UnityCapture` (MIT), `libusb`/`rusb` (LGPL-2.1/MIT), and the Rust ecosystem (`tokio`, `axum`, `reqwest`, `rustls`). UI inspiration from `RayrenSX/iPhoneMirror`.
