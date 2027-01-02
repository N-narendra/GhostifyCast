# Changelog

All notable changes to **GhostifyCast** (Windows Rust Studio, Setup Installer, and Android Companion APK) are documented in this file.

## [1.6.26] — 2027-01-03
### Changed
- **Setup Wizard Cleanup:** Removed the redundant **`Open Folder`** button from Step 3 Card 1 (**Install the Phone App**), leaving just the direct GitHub APK link and 1-click **`Copy Link`** button.

## [1.6.25] — 2027-01-03
### Improved
- **Direct APK Download Link & `Copy Link` in Setup Wizard:** Replaced the local `192.168.x.x:53543` LAN URL in Step 3 Card 1 with the direct GitHub APK download link (`GhostifyCast-v1.3.7-debug.apk`), plus a 1-click **`Copy Link`** button with instant `Copied ✓` feedback alongside **`Open Folder`**.

## [1.6.24] — 2027-01-03
### Improved
- **Updated Setup Wizard Tutorial (Steps 3 & 4):** Added a direct **`▶ Watch on YouTube`** link, updated **Connect** instructions with **1-Click `Fix Driver`** and **20–60 ms USB audio**, updated **Stream & Record** with the new hover-expanding **Capture / Audio / Display** pods, **Deafen**, and **digital green `FPS` meter**, and updated Step 4 badges (`1080p60 Default`, `1-Click WinUSB`).

## [1.6.23] — 2027-01-03
### Improved
- **`Fix Driver` 5-Min Timer & Progress Bar:** Clicking **`Fix Driver (1 Click)`** now shows a live **`05:00` countdown timer** and animated progress bar with clear stage labels (`Waiting for Admin popup…`, `Preparing…`, `Installing WinUSB…`). Increased backend `wdi-simple.exe -o` timeout from `30s` → **`300s` (5 minutes)** to match.
- **`Unplug & Replug USB` Success Popup:** When WinUSB installation succeeds, automatically opens a clear green **`Driver Fixed! Unplug & Replug USB`** popup with 3 simple steps and a **`Done — Start Mirroring`** button.

## [1.6.22] — 2026-12-31
### Added
- **Opening-Hands Startup Animation:** Pure SVG/CSS splash entrance where two glowing stylized hands gently cup together, fan their fingers open, and part smoothly to reveal the **GhostifyCast** logo before dissolving into the live workspace (`~1.5s`, respects Light & Dark theme).

## [1.6.21] — 2026-12-31
### Added
- **Smart Live Status Glow on `CAPTURE` Pod:** Shows live status right on the collapsed pill — **Virtual Cam ON** (`Cam Live`, green icon + green breathing edge glow), **Recording ON** (`Recording`, red icon + red pulsing edge glow), and **BOTH ON** (`Cam + Rec`, green Virtual Cam icon + slow red recording edge glow).

## [1.6.20] — 2026-12-31
### Added
- **Converging Toolbar Entrance Animation:** When GhostifyCast opens, **CAPTURE** smoothly glides in from the left and **DISPLAY** glides in from the right to meet **AUDIO** at the center (`cubic-bezier(0.22, 1, 0.36, 1)` GPU keyframes).

## [1.6.19] — 2026-12-31
### Added
- **Smart Hover-Expanding Control Center Pods:** **Capture**, **Audio**, and **Display** rest as compact frosted pills and glide open smoothly on hover (`grid-template-columns` spring transition). Hovered options highlight in **iOS System Blue (`#007AFF` / `#0A84FF`)** with white text/icons. Uses a smart `260ms` grace timer and slider drag lock so pods never collapse unexpectedly while adjusting volume or clicking options.

## [1.6.18] — 2026-12-31
### Changed
- **Removed Phone App Section:** Removed the `Phone App` sidebar item and `#view-apk` page for a cleaner, more focused studio sidebar. Safely guarded `networkInfoList` and `btnOpenApkFolder` references in `app.js`.

## [1.6.17] — 2026-12-31
### Changed
- **Removed Duplicate Window Controls:** Removed the extra `—` / `□` / `×` buttons from the top header bar (native Windows title bar already provides them). Added optional chaining on their listeners in `app.js`.

## [1.6.16] — 2026-12-31
### Improved
- **`Start Mirroring First` Popup for Shot & Record:** Clicking **Shot** or **Record** when no screen mirror is active now shows a friendly in-app popup explaining why, with a direct **`Start Mirroring`** button (stopping an active recording still works normally).

## [1.6.15] — 2026-12-31
### Changed
- **YouTube Tutorial Button:** Updated the home screen guide pill to **`How to Use This App — Watch on YouTube`** linking directly to `https://youtu.be/oT8HICGATVA`.

## [1.6.14] — 2026-12-31
### Added
- **Liquid Drop Wave Theme Transition:** Switching between Light and Dark mode now plays a smooth, GPU-accelerated circular wave expanding from the theme button (`document.startViewTransition` + `clip-path: circle(...)`), paired with a subtle icon spin and a smooth CSS crossfade fallback.

## [1.6.13] — 2026-12-31
### Changed
- **Cleaner Single-Row Toolbar:** Removed the redundant **Connect (`USB` · `Wi-Fi` · `ADB`)** pod from the top action bar (connection modes remain right on the home screen cards and sidebar), giving **Capture**, **Audio**, and **Display** generous breathing room. Added optional chaining on removed pill selectors in `app.js`.

## [1.6.12] — 2026-12-31
### Improved
- **Categorized iOS Control Center Toolbar:** Grouped the crowded action dock into 4 clean, frosted category pods — **Connect** (`USB` · `Wi-Fi` · `ADB`), **Capture** (`Shot` · `Record` · `Virtual Cam`), **Audio** (`Audio` · slider · `Deafen`), and **Display** (`Stay Awake` · `Rotate` · `Pin` · `FPS` · `Fullscreen`). Added `flex-wrap` and `white-space: nowrap` so `Wi-Fi` and buttons never wrap or collapse.

## [1.6.11] — 2026-12-31
### Added
- **Optional Digital Green FPS Meter Overlay:** Displays the live captured device stream FPS in a crisp glowing neon-green digital readout (`#39FF14`) in the top-right corner of the mirroring screen. Toggle anytime with the new **`FPS`** button in the action bar or **`Show digital green FPS meter on screen`** in **Settings → Quality & Audio** (saved across restarts).

## [1.6.10] — 2026-12-31
### Fixed
- **USB Setup Modal Repeating Popup Loop:** Replaced the 8-second timer throttle with a per-session `VID:PID` guard (`usbFixAutoShownKeys`). The **`One-Time USB Setup`** modal now auto-opens **at most once** per device per session, never resets while already open, never pops up in Wi-Fi mode or while streaming, and stays closed once dismissed (manual **`Fix Driver`** buttons in **USB Drivers** still open it anytime).
- **Device Name Parsing:** Fixed regex so devices like `Samsung (04E8:6860)` keep their real name instead of falling back to `Your Android Phone / Tablet`.

## [1.6.9] & [Android 1.3.7] — 2026-12-27
### Added
- **`BETA` Label on Both Apps:** Added a clean, theme-aware **`BETA`** pill next to the **GhostifyCast** header title in both the **Windows Studio** and **Android Companion APK** (`v1.3.7`, `versionCode=26`), supporting both Light and Dark mode.

## [1.6.8] — 2026-12-26
### Fixed
- **1-Click `Fix Driver` Infinite Loop (CRITICAL):** The previous `tools\wdi-simple.exe` build silently returned `Exit Code 0` while falling back to **Generic USB CDC (`usbser.sys`)** because `WDK_DIR` was disabled in `libwdi/msvc/config.h`. Patched `wdi_is_driver_supported(WDI_WINUSB)` to use Windows 10/11's inbox `winusb.inf` / `WinUSB.sys` (without legacy Windows 7 coinstaller DLLs), rebuilt `wdi-simple.exe`, and verified it generates genuine **`Class = "USBDevice"` / `AddService = WinUSB`** INFs with zero warnings. Also passed `-s` (`--silent`) in `POST /api/drivers/auto-install`.

## [1.6.7] — 2026-12-26
### Added
- **App-Only Audio & Screen Delay Logging (`performance_metrics.json`):** New `POST /api/logs/perf` endpoint collects rolling 5-second snapshots (last 120 samples / ~10 minutes) covering `audio_buffer_ms`, `audio_base_latency_ms`, `audio_output_latency_ms`, `audio_underruns`, `audio_resets`, `stream_latency_ms`, `max_frame_gap_ms`, `decode_queue_size`, `dropped_frames`, `app_cpu_pct`, and `app_ram_mb`.
- **Automatic Spike Warnings in `ghostifycast.log`:** Logs a crisp `PERF [...]` line every ~15s while streaming (or immediately as `WARN` whenever `audio_buffer_ms > 80ms`, `decode_queue_size > 4`, or `max_frame_gap_ms > 50ms`).
- **Included in `.zip` Export:** **`Export Logs (.zip)`** now flushes a fresh snapshot and bundles **`performance_metrics.json`** with min/avg/max summary totals.

## [1.6.6] — 2026-12-26
### Fixed
- **USB Game Audio Delay:** Replaced the fixed `100–450 ms` Wi-Fi jitter buffer with an **adaptive low-latency Web Audio buffer**: **`20–60 ms` on USB** (snaps back to `25 ms` on drift) and **`45–140 ms` on Wi-Fi**. Added `latencyHint: "interactive"` on `AudioContext`.
- **Audio Latency Setting:** Added **`Auto (Ultra-Low on USB)`** / **`Ultra-Low Gaming`** / **`Balanced Wi-Fi`** / **`Stable`** dropdown in **Settings → Quality & Audio**.

## [1.6.5] — 2026-12-23
### Improved
- **Sharp Clean iOS / macOS UI Polish:** Refined `styles.css` with authentic iOS light (`#F2F2F7` / `#007AFF`) and OLED dark (`#000000` / `#0A84FF`) tokens, `saturate(180%) blur(24px)` frosted glass, crisp `0.5px` hairline borders, clean SF-style segmented controls, flat specular primary pills, `tabular-nums` telemetry, subtle press-scale feedback, and slim rounded scrollbars.

## [1.6.4] — 2026-12-23
### Improved
- **Native Windows Main Speaker Deafen (`IAudioEndpointVolume::SetMute`):** Clicking **`Deafen`** now mutes your **main Windows speakers** directly via zero-dependency Core Audio COM (`GET/POST /api/audio/deafen`) — no virtual cable needed for **OBS `Application Audio Capture`**. Automatically unmutes your speakers when GhostifyCast closes so you're never left muted.

## [1.6.3] — 2026-12-23
### Added
- **Deafen (OBS Background Audio) & Output Device Routing:** Added a **`Deafen`** button in the top toolbar and inside the **Virtual Camera** tab along with an **`OBS / Deafen Output Device`** dropdown (`AudioContext.setSinkId`). Auto-detects virtual cables (`VB-Cable` / `CABLE Input` / `VoiceMeeter`) and keeps audio at full volume on that output so **OBS captures clean audio while your speakers stay completely silent** (saved across restarts).

## [1.6.2] — 2026-12-23
### Fixed
- **FPS Skipping / Stuttering (Both Virtual Cam & Mirroring at 1080p60):**
  - Switched Virtual Cam FFmpeg decoder from `-thread_type slice` (often single-threaded on Android hardware H.264) to **`-threads 4 -thread_type frame+slice`**.
  - Added a dedicated **non-blocking writer thread** (`ghostify-vcam-writer`) for Virtual Cam `stdin` so FFmpeg backpressure never stalls the mirroring stream or recorder.
  - Removed the synchronous **`8.3 MB` `buf.clone()`** every 30 frames inside the real-time FFmpeg reader loop (freezes lazily on pause instead).
  - Tightened UnityCapture mutex timeout (`20ms → 8ms`).
  - Doubled `ws_bin_tx` broadcast buffer (`256 → 512`) and handled `RecvError::Lagged` cleanly in WebSocket sender loop.

## [1.6.1] — 2026-12-23
### Changed
- **Default Resolution 1920×1080:** Set **1920×1080 (Full HD)** as the default across **USB / Wi-Fi / ADB screen mirroring**, **Virtual Camera output**, and **recording fallback**.

## [1.6.0] — 2026-12-22
### Added
- **Native 1-Click WinUSB Driver Installer (`tools\wdi-simple.exe`):** Compiled directly from official open-source `pbatard/libwdi` v1.5.1 (611 KB, x64 MSVC). New `POST /api/drivers/auto-install` route installs **WinUSB** for the exact detected `VID:PID` (`04E8:6860`, `18D1:4EE1`, etc.) with one click — zero Zadig menus or dropdowns!
- **Simplified `One-Time USB Setup` Modal:** Replaced the 5-step manual Zadig checklist with a single **`Fix Driver (1 Click)`** button, live progress/status feedback, **`Use Wi-Fi Instead`**, and automatic driver re-scan after completion (Zadig 2.9 remains tucked under *Advanced*).

## [1.5.6] — 2026-12-22
### Added
- **Bundled Offline Zadig 2.9 (`tools\zadig-2.9.exe`):** Included the official unmodified open-source Zadig 2.9 (`pbatard/libwdi`, GPL-3.0) inside GhostifyCast Setup so `Open Zadig Helper` launches **instantly offline** with zero download wait (keeps online fallback if missing).
- **Open-Source Attribution:** Added `pbatard/libwdi — Zadig v2.9 (GPL-3.0)` credit and official source repository link to `docs/OPEN_SOURCE_NOTICES.txt`.

## [1.5.5] — 2026-12-22
### Fixed
- **USB Drivers Setup Card Text Clipping:** Replaced the non-wrapping `.kv-list` rows in the **1-Click WinUSB Driver Setup** card with clean numbered badge rows that wrap naturally at any window width.

## [1.5.4] — 2026-12-22
### Added
- **Non-Tech Guided USB Setup Modal (`#usbFixModal`):** Automatically opens when a phone/tablet hits an OEM/MTP driver error (`Entity not found`, `WinUSB`, `AOA handshake failed`), replacing scary red toast spam with a calm plain-English guide showing the exact detected device name (e.g. `Samsung (04E8:6860)` or `Google Pixel (18D1:4EE1)`), a **Copy** button, 5 simple steps, an **Open Zadig Helper** button, a **Use Wi-Fi Instead** shortcut, and an expandable **How to undo** tip.
- **Per-Row `Fix Driver` Buttons:** Every `Needs WinUSB` / `OEM Driver` / `MTP / OEM` row in **USB Drivers** now has a **`Fix Driver`** button that opens the guided modal pre-filled with that exact device.

### Fixed
- **Google Pixel (`18D1:4EE1`) Handshake Error Hint:** Explicitly catches `rusb::Error::NotFound` during `send_aoa_handshake` in `src/usb_aoa.rs` with clear WinUSB/Zadig guidance.

## [1.5.3] — 2026-12-22
### Fixed
- **USB Drivers Table `undefined` Bug:** Fixed JSON field mismatch between `GET /api/drivers` and the UI table (`name`, `vid`, `pid`, `mi`, `service`, `driver_mode`, `driver_label`, `recommendation`). Now properly displays Windows PnP devices like **Ansh's Tab S9+ (`04E8:6860`)**, `SAMSUNG Mobile USB Composite Device`, `SAMSUNG Mobile USB Modem`, etc., with safe fallbacks.
- **Samsung / OEM `Entity not found` Hint:** Explicitly handles `rusb::Error::NotFound` in `src/usb_aoa.rs` with clear guidance to bind **WinUSB** via **Setup USB Driver (Zadig)** (instead of showing a cryptic `Entity not found` error).

## [1.5.2] — 2026-12-22
### Added
- **1-Click USB Driver Setup (Zadig):** Added a **Setup USB Driver (Zadig)** button in both the **USB Drivers** tab and **First-Run Setup Wizard** (Step 2). Calls `POST /api/drivers/zadig` to download official **Zadig 2.9** to `%LOCALAPPDATA%\GhostifyCast\tools\zadig-2.9.exe` (via `curl.exe` with PowerShell fallback) and launches it elevated for one-click **WinUSB** binding on any Android phone or tablet (Samsung, OnePlus, Xiaomi, Oppo, Realme, Vivo, Motorola, Pixel, Lenovo, etc.).
- **3-Step WinUSB Guide Card:** Added concise visual instructions in the **USB Drivers** tab explaining how to select your device and click **Replace Driver**.

## [1.5.1] — 2026-12-22
### Improved
- **First-Run FFmpeg Auto-Setup:** Added a **Download & Setup** button right inside Step 2 of the **Setup Wizard** and an automatic **FFmpeg Media Engine Required** modal when clicking **Record** without FFmpeg installed.
- **Faster, Reliable Downloader (`curl.exe` + `tar.exe`):** Replaced the slow PowerShell-only downloader with Windows built-in `curl.exe -L --fail --retry 2` and `tar.exe -xf` (with PowerShell fallback) plus `-version` verification. Fixed `/api/setup/status` to use the smart `ffmpeg_status()` finder instead of bare `PATH`.

## [1.5.0] — 2026-12-22
### Added
- **Built-In Log Reader & Export (.zip):** Persists logs to `%LOCALAPPDATA%\GhostifyCast\logs\ghostifycast.log` (5 MB auto-rotate). New **Log Reader & Diagnostics** card in **Settings** with `All` / `Info` / `Errors` filters, **Refresh**, **Copy**, **Clear**, and one-click **Export Logs (.zip)** that writes `GhostifyCast-Logs-YYYYMMDD-HHMMSS.zip` directly to your **Downloads** folder (includes `ghostifycast.log`, `system_info.json`, `usb_devices.json`, and `settings.json`).
- **One-Click FFmpeg Installer & Smart Lookup:** Automatically checks bundled `tools\ffmpeg\`, `%LOCALAPPDATA%\GhostifyCast\tools\ffmpeg\`, `C:\ffmpeg\bin\`, and `PATH`. Added an **FFmpeg Media Engine** card in **Settings** with a one-click **Install FFmpeg** downloader for PCs missing FFmpeg.
- **Bundled Android APK `v1.3.6`:** Installer now bundles the latest APK with system Dark Mode and tablet/foldable support.

### Fixed
- **Samsung Tablet & OnePlus USB Detection:** Expanded `ANDROID_VIDS` (`Samsung 04E8`, `OnePlus 2A70 / 22D9`, `Lenovo 17EF`, `Amazon Fire 1949`, `Nokia/HMD`, `TCL`, etc.), added real Windows PnP scanning to `/api/drivers`, and replaced silent `open()` failures with clear, logged WinUSB/libusbK driver hints.

## [Android 1.3.6] — 2026-12-22
### Added
- **System-Based Dark Mode:** Automatically matches Android's system Light/Dark theme across the home screen, status/navigation bars, live status pill, **Audio Mixer**, **Wi-Fi IP**, **Terms & Privacy**, **Update Ready**, and **Download Progress** dialogs. Updates live when toggling system Dark Mode.
- **Tablet & Foldable Support:** Removed forced portrait orientation lock, added `<supports-screens>` and `android:resizeableActivity="true"` for split-screen/freeform windows, and added a responsive max-width container with a two-column landscape layout on tablets (`screenWidthDp >= 720`).

## [Android 1.3.5] — 2026-12-19
### Added
- **Screen Timeout Shortcut:** Added a one-tap **Screen Timeout (Display Settings)** button on the Android companion home screen to open Display Settings directly — zero extra permissions, fully Play-Protect safe.

## [1.4.8] — 2026-12-19
### Added
- **Windows Audio Mute & Volume Slider:** Added a smooth pill volume slider (`0–100%`) with dynamic mute/unmute icon right in the top toolbar, powered by a Web Audio `GainNode` for click-free real-time adjustments (saved across restarts).
- **Virtual Camera Audio Controls & Guide:** Added a synced Mute & Volume slider right inside the **Virtual Camera** tab along with OBS Studio (`Application Audio Capture` / `Desktop Audio`) and Discord/Zoom (`VB-Cable`) audio routing instructions (since DirectShow virtual cameras are video-only by Windows design).
- **Bundled Clean APK:** Updated Windows installer to bundle **Android Companion `v1.3.4`** (no `SYSTEM_ALERT_WINDOW`, UTF-8 fix).

## [Android 1.3.4] — 2026-12-19
### Fixed
- **Play Protect & Restricted Settings Block:** Removed `SYSTEM_ALERT_WINDOW` (`Display over other apps`) and its prompt from the Android APK — sideloaded apps requesting overlay permission trigger Android 14–16 *"App was denied access"* and Play Protect blocks. Keeps the UTF-8 encoding fix and timed 30s wake-lock renewal.

## [Android 1.3.3] — 2026-12-19
### Fixed
- **Garbled UTF-8 Text (Mojibake):** Rebuilt the Android APK with `javac -encoding UTF-8` so arrows (`→`), dots (`·`), bullets (`•`), ellipses (`…`), and multiplication signs (`×`) render cleanly instead of `â†’` / `Â·`.

## [1.4.7] — 2026-12-19
### Improved
- **Ultra-Low-Latency Virtual Camera (`src/virtual_cam.rs`):**
  - Switched FFmpeg decoder to **`-thread_type slice`** (eliminates 2–4 frames / ~33–66 ms of frame-threading delay).
  - Reduced `-probesize 16384 -analyzeduration 50000`, added `-flush_packets 1`, and switched scaling to `flags=fast_bilinear`.
  - Flushed H.264 stdin pipe immediately after every chunk.
  - Eliminated double `buf.clone()` per frame with **zero-copy** direct writes into `UnityCapture_Data` (saves ~440 MB/s RAM copying at 1080p/60 FPS) and replaced `INFINITE` mutex wait with a 20 ms cap.

## [1.4.6] / [Android 1.3.2] — 2026-12-19
### Fixed
- **Stay Awake on USB & Wi-Fi (Android 14–16 / ColorOS):** Added `SYSTEM_ALERT_WINDOW` permission and a 1×1 transparent `FLAG_KEEP_SCREEN_ON` overlay window in `CastService.java`, plus timed 10-minute wake-lock renewal every 30s so OEM battery managers never drop Stay Awake.
- **Stay Awake on Windows:** Moved `SetThreadExecutionState` onto a dedicated background thread refreshing every 15s (previously called on transient Tokio worker threads, which could drop the keep-awake flag).
- **One-Tap Setup Tip:** Android app shows a clean amber pill (`Tap to allow Stay Awake in background`) when overlay permission hasn't been granted yet.

## [1.4.5] — 2026-12-19
### Fixed
- **Virtual Camera Final Root Cause (`UnityCapture_Data` Suffix):** Fixed `UnityCaptureSender::open(0)` creating `UnityCapture_Data0` instead of `UnityCapture_Data` (`Mutx`/`Sent`/`Want`). Capture Device #1 (`index == 0`) uses **no trailing digit** in `UnityCaptureFilter64.dll`; only Device #2+ append `1`, `2`, etc. Verified live end-to-end via DirectShow (`ffmpeg -f dshow`).

## [1.4.4] — 2026-12-19
### Fixed
- **Virtual Camera `0 fps` / Green Screen Fix:** Removed `-fflags nobuffer -flags low_delay` and the `fps=` filter from the raw H.264 FFmpeg pipe (which caused FFmpeg to emit `0` RGBA frames), replaced with `-probesize 65536 -analyzeduration 100000`, and prevented seeding the initial keyframe twice on decoder spawn.

## [1.4.3] — 2026-12-19
### Fixed
- **Virtual Camera Green/Diagonal Output:** Added the missing 8th field (`timeout: i32 = 1000`) to `SharedMemHeader` (32 bytes total, matching `UnityCaptureFilter64.dll` byte-for-byte) so OBS/Discord receive clean, unshifted frames.
- **Wi-Fi Audio Mute/Unmute & Desync:** Widened the Web Audio jitter buffer (`0.10s` lead, `0.45s` burst headroom, `0.08s` smooth recovery, 64-sample ramp) and reset audio clock on stream stop so bursty Wi-Fi packets play continuously without cuts.

## [1.4.2] — 2026-12-19
### Fixed
- **Auto-Disconnect & Exit on Window Close:** Closing the GhostifyCast Windows window now cleanly disconnects any active Wi-Fi/USB phone stream (sends `MSG_SINK_NOT_AVAILABLE`), stops recording & Virtual Camera, and exits the background process after a 4-second grace period (so `F5` refreshes still work).

## [1.4.1] — 2026-12-19
### Added
- **In-App MP4 Video Player & Image Lightbox:** Click any Capture card thumbnail to watch MP4 recordings with full controls & HTTP `Range` seeking (or inspect PNGs full-screen) right inside GhostifyCast. MP4 cards now show actual first-frame previews with a centered **Play** badge.

### Fixed
- **Wi-Fi Recording Color Glitch:** Removed duplicate SPS prepending on mid-recording rotation, started recordings only on fresh live keyframes, and cleared cached SPS/PPS/IDR on disconnect (`clear_cache()`).
- **Temp Segment Clutter & Concat Reliability:** Moved all temporary recording/norm/concat files to `%TEMP%\ghostifycast_rec`, filtered `.tmp.*` & `0 KB` files from `/api/captures`, and added `-video_track_timescale 30000` so rotated MP4 segments merge cleanly.

## [1.4.0] — 2026-12-19
### Added
- **Native Rust Virtual Camera (`src/virtual_cam.rs`):** Replaced the stubbed `/api/vcam/*` endpoints with a full native Rust → UnityCapture shared-memory pipeline (`UnityCapture_Data0` / `UnityCapture_Mutx0` / `UnityCapture_Sent0`). Streams live USB No-Debug AOA and Wi-Fi H.264 directly into **`GhostifyCast Virtual Camera`** for OBS Studio, Discord, Zoom, and Google Meet — zero Python required!
- **Full Live Controls:** Supports resolution (`720p`/`1080p`), frame rate (`30`/`60 FPS`), aspect override, fit/fill/stretch, background fill (`black`/`green`/`navy`), flip/mirror, rotation (`0/90/180/270`), crop, brightness/contrast, freeze frame, and instant Re-Sync.

## [1.3.10] — 2026-12-19
### Fixed
- **Auto-Close Old Window on Update:** After starting an in-app update, the old GhostifyCast window now closes automatically so only the single newly updated window stays open.

## [1.3.9] — 2026-12-19
### Improved
- **In-App Delete Confirmation Modal:** Replaced the native browser `127.0.0.1:53542 says` confirm dialog when deleting captures with a themed in-app modal featuring a trash icon badge, filename preview, `Escape`/backdrop dismiss, and a red `Delete` action button.

## [1.3.8] — 2026-12-19
### Fixed
- **Self-Update Killing Itself (`Failed to fetch`):** Removed `/T` (kill process tree) from `taskkill.exe` in `GhostifyCast-Setup.iss` — previously, when GhostifyCast launched the updater as a child process, `taskkill /F /T /IM ghostifycast.exe` terminated the installer itself along with the app before the HTTP response completed.
- **Detached Installer Launch:** `api_app_update_install` now closes background `adb.exe`/`scrcpy.exe`, spawns Setup with `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`, and waits `1200ms` before exiting.

## [1.3.7] — 2026-12-19
### Improved
- **Bitrate Presets (`20 / 30 / 50 Mbps`):** Replaced the free-form bitrate input in **Settings** with a clean dropdown preset selector (`20 Mbps (Balanced)`, `30 Mbps (High)`, and `50 Mbps (Max)`). Older saved values automatically map to the closest preset.

## [1.3.6] — 2026-12-19
### Improved
- **Captures Card UI Redesign:** Replaced plain text buttons with a sleek 5-column SVG icon action bar (`Copy`, `Cut`, `Share`, `Info`, `Delete`) on a subtle divided footer, added `PNG` / `MP4` corner badges, hover elevation & thumbnail zoom, and added `?v=1.3.6` cache-busting on `styles.css` / `app.js` so updates never display stale unstyled buttons.

## [1.3.5] — 2026-12-19
### Fixed
- **In-App Auto-Update Hang (`adb.exe` Lock):** Fixed silent updates getting stuck in Windows RestartManager when the bundled `adb.exe` server was still running. `InitializeSetup()` now cleanly terminates `ghostifycast.exe`, `scrcpy.exe`, and `adb.exe` before replacing files.
- **Bundled Android APK:** Updated the Windows installer to bundle **Android Companion `v1.3.1`** (Mic/Internal Audio Mixer & Update Progress Bar).

## [Android 1.3.1] — 2026-12-19
### Added
- **Mic / Internal Audio Mixer:** Tap the **Audio** chip in the Android companion app to choose **Internal Audio**, **Microphone**, or **Both** (real-time PCM mix with clipping guard), complete with live independent volume sliders (`0–100%`). Long-press to quickly mute/unmute.
- **In-App Update Progress Bar & Changelog:** Update confirmation now shows a scrollable **What's New** changelog box, and downloading shows a live horizontal progress bar (`%` and `KB / KB`) with a **Cancel** button before launching the Android installer.

## [1.3.4] — 2026-12-19
### Added
- **Hardware-Accelerated Recording (NVENC / AMF / QSV):** Wired auto-detected GPU vendor hints into the Rust recorder (`src/recorder.rs`). Rotated MP4 segment normalization now probes and uses `h264_nvenc`, `h264_amf`, or `h264_qsv` (with automatic `libx264` CPU fallback) for faster, low-CPU exports.
- **Encoder Logging:** Activity log and `/api/stream/record` response now report which encoder finalized each MP4 (`NVIDIA NVENC`, `AMD AMF`, `Intel Quick Sync`, `CPU (libx264)`, or `Stream Copy`).

## [1.3.3] — 2026-12-19
### Fixed
- **Rotation-Safe MP4 Recording:** Automatically splits H.264 segments whenever the phone rotates between portrait and landscape mid-recording, normalizing and concatenating them cleanly (`scale + pad`) so videos never turn blank or glitched.
- **Audio/Video Sync & Delay Fix:** Audio capture now starts only once the first video keyframe is written (both start at `t = 0.000s`), with `aresample=async=1` and per-segment frame-rate calculation to prevent audio drift/lag.

## [1.3.2] — 2026-12-19
### Added
- **Captures File Actions:** Every screenshot and MP4 recording card now includes **Copy**, **Cut** (native Windows clipboard), **Share** (reveal in Explorer), **Info** (File Properties modal with preview, type, size, date & path), and **Delete** (with confirmation).
- **Real Modified Dates:** Captures list now displays actual file modified timestamps.

## [1.3.1] — 2026-12-19
### Added
- **UI Click Sound Effects:** Subtle synthesized Web Audio feedback for buttons, navigation tabs, toggles, and primary actions (zero external files).
- **Settings Toggle:** New **UI click sound effects** checkbox in **Settings** (enabled by default, takes effect immediately).

## [1.3.0] — 2026-12-19
### Added
- **In-App Self-Install Updater:** Windows app now downloads and silently installs new updates in-place with user consent (no browser redirect).
- **Animated Stick-Man "How to Use" Guide:** Interactive 4-step SVG motion graphic player right on the main Cast page (`Install → Connect → Allow → Stream`).

### Fixed
- **Setup.exe Auto-Close & Clean Uninstall:** Fixed `DeleteFile failed; code 5` by auto-closing any running `ghostifycast.exe`, removing leftover folders on uninstall, and disabling the *"Folder Exists"* reinstall prompt.
- **UI Button Alignment & Text Wrapping:** Fixed vertical centering inside `primary-pill` and `card-btn` buttons (`Install Update`, `Download Update`) and clean status note wrapping in Software Updates.
- **Update Popup Modal:** Clicking **Check for Updates** now immediately opens the update popup modal when a newer release is available.

## [1.2.7] — 2026-12-19
### Added
- **Native Rust Windows Backend (`GhostifyCast-Rust/`):** Standalone Windows executable using only `~11.6 MB` RAM and `0.0%` idle CPU (`tokio`, `axum`, `rusb` with vendored `libusb`, `rustls`).
- **One-Click Windows Installer (`GhostifyCast-Setup-v1.2.7.exe`, `~12.3 MB`):** Installs cleanly with Desktop & Start Menu icons, **Terms of Use & Privacy Policy consent**, **Open-Source Notices**, and clean uninstaller.
- **Live GitHub Auto-Updates:** Background update checks powered by `updates/windows.json` and `updates/android.json` with automatic popups on both Windows and Android.
- **Live Per-App Telemetry:** Real-time **GhostifyCast CPU %**, **RAM MB**, **FPS** (1-decimal), **latency (ms)**, and **Android device temperature & battery %**.
- **Auto Hardware Detection:** Detects CPU architecture, GPU decoder (`NVIDIA NVDEC`, `AMD AMF`, `Intel Quick Sync`, or software fallback), system RAM, and recommends a quality preset.

### Fixed
- **Zero Flashing CMD Windows:** Added `hidden_cmd()` (`CREATE_NO_WINDOW`) for all background subprocesses (`ffmpeg`, `reg`, `powershell`, `adb`, `scrcpy`).
- **Single-Instance Launch:** Launching GhostifyCast when already running now opens/focuses the UI window instead of exiting on port conflict.
- **Clean Uninstall & Reinstall:** Removed leftover `{app}` folder, `settings.json`, and `captures/` on uninstall, and disabled the *"Folder Exists"* reinstall prompt (`DirExistsWarning=no`).
- **Wi-Fi & USB Startup Glitch:** Prevented premature `cachedPps` clearing and mid-GOP P-frame drops on Wi-Fi TCP bursts.

## [1.2.6] — 2026-12-19
### Added
- Terms of Use, Privacy Policy, and first-launch user consent flow in both Windows Setup Wizard and Android Companion APK.

## [1.2.5] — 2026-12-19
### Added
- Remote Wi-Fi start prompt (UDP `53544`) from Windows to Android.
- Startup keyframe sync burst for sharper first-second video.

## [1.2.4] — 2026-12-18
### Added
- 1-click **Stay Awake** toolbar control keeping both Windows PC and Android phone awake during casting.

## [1.2.3] — 2026-12-18
### Added
- Color-coded live connection status pill (`Live`, `Connecting`, `Paused`, `Disconnected`) and 6 s PC heartbeat watchdog in the Android APK.

## [1.2.2] — 2026-12-18
### Fixed
- Ignored portrait lockscreen rotation events while locked and added clean unlock orientation recovery.

## [1.2.0] — 2026-12-18
### Added
- Live Android battery temperature, level %, and charging status telemetry (`MSG_DEVICE_TEMP`).

## [1.1.0] — 2026-12-18
### Added
- Simplified Android Companion UI with built-in online/LAN APK self-updater (`ApkFileProvider` + `Updater`).

## [1.0.0] — 2026-12-18
### Added
- Initial GhostifyCast release with USB No-Debug (AOA), Wi-Fi Cast, bundled `scrcpy v5.1`, Screenshot, MP4 + AAC Recording, and Virtual Camera support.
