#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! GhostifyCast — Ultra-low-latency native Rust Windows casting studio.
//!
//! Serves the existing GhostifyCast/ui/ web studio over 127.0.0.1:53542 with:
//!   - Native multi-threaded USB No-Debug AOA (rusb + vendored libusb)
//!   - Async Wi-Fi Cast server (UDP 53540, TCP 53541, prompt broadcast 53544)
//!   - Read-only LAN APK Update Server (0.0.0.0:53543)
//!   - Live device temperature & battery telemetry
//!   - Zero-deadlock buffered H.264 + AAC MP4 recorder & PNG screenshot fallback
//!   - Native Windows Stay Awake (SetThreadExecutionState + phone wake control)
//!   - Silent background auto-update checks

mod protocol;
mod recorder;
mod usb_aoa;
mod virtual_cam;
mod wifi_server;

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::Router;
use base64::Engine;
use chrono::Local;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{broadcast, Mutex};
use tower_http::services::ServeDir;

use crate::protocol::{
    has_key_nal, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, DEFAULT_HTTP_PORT, DISCOVERY_PORT,
    STREAM_PORT, UPDATE_PORT, WS_TAG_AUDIO_PCM, WS_TAG_H264_DELTA, WS_TAG_H264_KEY,
};
use crate::recorder::Recorder;
use crate::usb_aoa::{AoaEvent, UsbAoaManager};
use crate::virtual_cam::VirtualCam;
use crate::wifi_server::{
    broadcast_wifi_prompt, get_local_ips, run_tcp_server, run_udp_discovery, WifiConfig, WifiHub,
};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_UPDATE_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/N-narendra/GhostifyCast/main/updates/windows.json";

#[derive(Clone, Serialize, Deserialize)]
struct LogEntry {
    time: String,
    level: String,
    message: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct DeviceInfo {
    id: String,
    name: String,
    mode: String,
    #[serde(default)]
    model_version: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct CastState {
    streaming: bool,
    mode: Option<String>,
    device: Option<DeviceInfo>,
    width: i32,
    height: i32,
    fps: f32,
    latency_ms: i32,
    audio_rate: u32,
    audio_ch: u8,
    codec: String,
    temp_c: Option<f32>,
    battery_pct: Option<i32>,
    charging: bool,
    cpu_pct: f64,
    app_cpu_pct: f64,
    ram_pct: f64,
    ram_used_gb: f64,
    ram_total_gb: f64,
    app_ram_mb: f64,
    recording: bool,
    record_file: Option<String>,
}

impl Default for CastState {
    fn default() -> Self {
        Self {
            streaming: false,
            mode: None,
            device: None,
            width: 0,
            height: 0,
            fps: 0.0,
            latency_ms: 0,
            audio_rate: AUDIO_SAMPLE_RATE,
            audio_ch: AUDIO_CHANNELS,
            codec: "H.264".to_string(),
            temp_c: None,
            battery_pct: None,
            charging: false,
            cpu_pct: 0.0,
            app_cpu_pct: 0.0,
            ram_pct: 0.0,
            ram_used_gb: 0.0,
            ram_total_gb: 0.0,
            app_ram_mb: 0.0,
            recording: false,
            record_file: None,
        }
    }
}

struct Metrics {
    fps_counter: u32,
    fps_window_start: Instant,
    last_frame_ts: Option<Instant>,
    max_frame_gap_ms: f64,
}

struct AppState {
    base_dir: PathBuf,
    project_root: PathBuf,
    ui_dir: PathBuf,
    captures_dir: PathBuf,
    settings_path: PathBuf,
    settings: Mutex<Value>,
    cast: std::sync::Mutex<CastState>,
    metrics: std::sync::Mutex<Metrics>,
    logs: std::sync::Mutex<Vec<LogEntry>>,
    perf_samples: std::sync::Mutex<Vec<Value>>,
    aoa: Mutex<UsbAoaManager>,
    wifi_hub: Arc<WifiHub>,
    wifi_cfg: Arc<Mutex<WifiConfig>>,
    recorder: Arc<Recorder>,
    vcam: Arc<VirtualCam>,
    ws_text_tx: broadcast::Sender<String>,
    ws_bin_tx: broadcast::Sender<Bytes>,
    ws_clients: std::sync::atomic::AtomicUsize,
    deafened_by_app: std::sync::atomic::AtomicBool,
    headless: bool,
    pending_update: std::sync::Mutex<Option<Value>>,
    http_port: u16,
    hw_caps: Value,
}

fn log_file_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let dir = base.join("GhostifyCast").join("logs");
    let _ = fs::create_dir_all(&dir);
    dir.join("ghostifycast.log")
}

fn downloads_dir_path() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let d = PathBuf::from(profile).join("Downloads");
        if d.is_dir() {
            return d;
        }
    }
    std::env::temp_dir()
}

fn append_log_line(entry: &LogEntry) {
    let p = log_file_path();
    // Auto-rotate at 5 MB
    if let Ok(meta) = fs::metadata(&p) {
        if meta.len() > 5 * 1024 * 1024 {
            let bak = p.with_extension("log.old");
            let _ = fs::rename(&p, bak);
        }
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&p) {
        use std::io::Write;
        let _ = writeln!(
            f,
            "[{} {}] [{}] {}",
            Local::now().format("%Y-%m-%d"),
            entry.time,
            entry.level.to_uppercase(),
            entry.message
        );
    }
}

fn scan_pnp_android_devices() -> Vec<Value> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$devs = Get-PnpDevice -PresentOnly | Where-Object {
  $_.InstanceId -like 'USB\VID_*' -and (
    $_.FriendlyName -match 'Samsung|Galaxy|OnePlus|OPPO|Realme|Xiaomi|Redmi|POCO|Pixel|Android|ADB|MTP|Phone|Tablet|Qualcomm|Motorola|Lenovo|Huawei|Honor|vivo|Nokia|Nothing' -or
    $_.InstanceId -match 'VID_(04E8|2A70|22D9|18D1|2717|12D1|22B8|1004|0FCE|0BB4|2D95|17EF|1949|0E8D|05C6|2B0E|2970)'
  )
} | Select-Object Status, Class, FriendlyName, InstanceId
$devs | ConvertTo-Json -Compress
"#;
        let raw = hidden_cmd("powershell")
            .args(["-NoProfile", "-Command", script])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        if !raw.is_empty() {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if let Some(arr) = v.as_array() {
                    out.extend(arr.iter().cloned());
                } else if v.is_object() {
                    out.push(v);
                }
            }
        }
    }
    out
}

impl AppState {
    fn log(&self, msg: impl Into<String>, level: &str) {
        let entry = LogEntry {
            time: Local::now().format("%H:%M:%S").to_string(),
            level: level.to_string(),
            message: msg.into(),
        };
        append_log_line(&entry);
        if let Ok(mut logs) = self.logs.lock() {
            logs.push(entry.clone());
            if logs.len() > 400 {
                let excess = logs.len() - 400;
                logs.drain(0..excess);
            }
        }
        let _ = self.ws_text_tx.send(json!({ "type": "log", "entry": entry }).to_string());
    }

    fn broadcast_state(&self, kind: &str) {
        let s = self.cast.lock().unwrap().clone();
        let _ = self.ws_text_tx.send(json!({ "type": kind, "state": s }).to_string());
    }

    fn save_settings(&self, val: &Value) {
        if let Ok(text) = serde_json::to_string_pretty(val) {
            let _ = fs::write(&self.settings_path, text);
        }
    }

    fn find_latest_apk(&self) -> Option<(PathBuf, u32, String)> {
        let mut best: Option<((u32, u32, u32), PathBuf, String)> = None;
        let entries = fs::read_dir(&self.project_root).ok()?;
        for e in entries.flatten() {
            let p = e.path();
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else { continue };
            if name.starts_with("GhostifyCast-v") && name.ends_with("-debug.apk") {
                let ver_part = name
                    .trim_start_matches("GhostifyCast-v")
                    .trim_end_matches("-debug.apk");
                let nums: Vec<u32> = ver_part.split('.').filter_map(|x| x.parse().ok()).collect();
                if nums.len() == 3 {
                    let key = (nums[0], nums[1], nums[2]);
                    if best.as_ref().map(|b| key > b.0).unwrap_or(true) {
                        let ver_owned = ver_part.to_string();
                        best = Some((key, p, ver_owned));
                    }
                }
            }
        }
        best.map(|(k, p, vname)| {
            let vcode = match vname.as_str() {
                "1.3.0" => 19,
                "1.2.7" => 18,
                "1.2.6" => 17,
                "1.2.5" => 16,
                "1.2.4" => 15,
                "1.2.3" => 14,
                "1.2.2" => 13,
                "1.2.1" => 12,
                "1.2.0" => 11,
                "1.1.0" => 10,
                "1.0.8" => 9,
                _ => k.0 * 10000 + k.1 * 100 + k.2,
            };
            (p, vcode, vname)
        })
    }

    fn handle_event(&self, evt: AoaEvent, mode: &str) {
        match evt {
            AoaEvent::Connected(name) => {
                {
                    let mut s = self.cast.lock().unwrap();
                    s.streaming = true;
                    s.mode = Some(mode.to_string());
                    s.device = Some(DeviceInfo {
                        id: name.clone(),
                        name: name.clone(),
                        mode: mode.to_string(),
                        model_version: String::new(),
                    });
                }
                self.log(format!("Connected: {name} ({mode})"), "info");
                self.broadcast_state("state");
            }
            AoaEvent::Disconnected => {
                let was_rec = {
                    let mut s = self.cast.lock().unwrap();
                    let r = s.recording;
                    s.streaming = false;
                    s.fps = 0.0;
                    s.latency_ms = 0;
                    s.width = 0;
                    s.height = 0;
                    s.device = None;
                    s.mode = None;
                    s.temp_c = None;
                    s.battery_pct = None;
                    s.charging = false;
                    s.recording = false;
                    s.record_file = None;
                    r
                };
                if was_rec {
                    let _ = self.recorder.stop();
                }
                self.recorder.clear_cache();
                self.log("Device disconnected.", "info");
                self.broadcast_state("state");
            }
            AoaEvent::Resolution(w, h) => {
                {
                    let mut s = self.cast.lock().unwrap();
                    s.width = w;
                    s.height = h;
                }
                self.vcam.set_src_size(w as u32, h as u32);
                self.log(format!("Stream resolution: {w}x{h}"), "info");
                self.broadcast_state("telemetry");
            }
            AoaEvent::PhoneInfo(name, mv) => {
                {
                    let mut s = self.cast.lock().unwrap();
                    if let Some(d) = s.device.as_mut() {
                        d.name = name;
                        d.model_version = mv;
                    }
                }
                self.broadcast_state("state");
            }
            AoaEvent::DeviceTemp(temp_c, battery, charging) => {
                {
                    let mut s = self.cast.lock().unwrap();
                    s.temp_c = Some(temp_c);
                    s.battery_pct = battery;
                    s.charging = charging;
                }
                self.broadcast_state("telemetry");
            }
            AoaEvent::Video(payload, is_key) => {
                let has_key = is_key || has_key_nal(&payload);
                if has_key {
                    self.recorder.cache_h264(&payload);
                }
                let tag = if has_key { WS_TAG_H264_KEY } else { WS_TAG_H264_DELTA };
                let mut pkt = Vec::with_capacity(1 + payload.len());
                pkt.push(tag);
                pkt.extend_from_slice(&payload);
                let _ = self.ws_bin_tx.send(Bytes::from(pkt));

                let recording = self.cast.lock().unwrap().recording;
                if recording {
                    self.recorder.push_video(&payload, has_key);
                }
                self.vcam.push_h264(&payload, has_key);

                let now = Instant::now();
                let mut emit = false;
                {
                    let mut m = self.metrics.lock().unwrap();
                    let mut s = self.cast.lock().unwrap();
                    if let Some(prev) = m.last_frame_ts {
                        let dms = (now - prev).as_secs_f64() * 1000.0;
                        if dms > m.max_frame_gap_ms && dms < 5000.0 {
                            m.max_frame_gap_ms = dms;
                        }
                        if dms < 250.0 {
                            let old = if s.latency_ms > 0 { s.latency_ms as f64 } else { dms };
                            s.latency_ms = (old * 0.7 + dms * 0.3).round().max(1.0) as i32;
                        }
                    }
                    m.last_frame_ts = Some(now);
                    m.fps_counter += 1;
                    s.streaming = true;
                    let elapsed = (now - m.fps_window_start).as_secs_f32();
                    if elapsed >= 0.5 {
                        let raw_fps = m.fps_counter as f32 / elapsed;
                        s.fps = (raw_fps * 10.0).round() / 10.0;
                        m.fps_counter = 0;
                        m.fps_window_start = now;
                        emit = true;
                    }
                }
                if emit {
                    self.broadcast_state("telemetry");
                }
            }
            AoaEvent::Audio(pcm) => {
                let (recording, enable_audio) = {
                    let s = self.cast.lock().unwrap();
                    let ea = self
                        .settings
                        .try_lock()
                        .ok()
                        .and_then(|v| v.get("enable_audio").and_then(|b| b.as_bool()))
                        .unwrap_or(true);
                    (s.recording, ea)
                };
                if recording {
                    self.recorder.push_audio(&pcm);
                }
                if enable_audio {
                    let mut pkt = Vec::with_capacity(1 + pcm.len());
                    pkt.push(WS_TAG_AUDIO_PCM);
                    pkt.extend_from_slice(&pcm);
                    let _ = self.ws_bin_tx.send(Bytes::from(pkt));
                }
            }
            AoaEvent::Status(msg) => {
                self.log(msg.clone(), "info");
                let _ = self
                    .ws_text_tx
                    .send(json!({ "type": "toast", "level": "info", "message": msg }).to_string());
            }
            AoaEvent::Error(msg) => {
                self.log(msg.clone(), "error");
                let _ = self
                    .ws_text_tx
                    .send(json!({ "type": "toast", "level": "error", "message": msg }).to_string());
            }
            AoaEvent::Log(msg) => {
                self.log(msg, "info");
            }
        }
    }
}

#[cfg(windows)]
fn apply_windows_stay_awake(enabled: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;

    static STAY_AWAKE_FLAG: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    let flag = STAY_AWAKE_FLAG.get_or_init(|| {
        let f = Arc::new(AtomicBool::new(enabled));
        let f_thr = Arc::clone(&f);
        // SetThreadExecutionState is per-thread! Keep a dedicated OS thread alive so
        // Tokio worker thread hops never drop Windows Stay Awake.
        std::thread::Builder::new()
            .name("ghostify-stay-awake".into())
            .spawn(move || {
                #[link(name = "kernel32")]
                extern "system" {
                    fn SetThreadExecutionState(es_flags: u32) -> u32;
                }
                const ES_CONTINUOUS: u32 = 0x8000_0000;
                const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
                const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
                loop {
                    let on = f_thr.load(Ordering::Relaxed);
                    unsafe {
                        let flags = if on {
                            ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                        } else {
                            ES_CONTINUOUS
                        };
                        let _ = SetThreadExecutionState(flags);
                    }
                    std::thread::sleep(Duration::from_secs(15));
                }
            })
            .ok();
        f
    });
    flag.store(enabled, Ordering::Relaxed);
}

#[cfg(not(windows))]
fn apply_windows_stay_awake(_enabled: bool) {}

#[cfg(windows)]
#[derive(Default, Clone, Copy)]
struct CpuTimes {
    idle: u64,
    kernel: u64,
    user: u64,
}

#[cfg(windows)]
fn read_sys_cpu_times() -> CpuTimes {
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    }
    let to_u64 = |ft: &FileTime| ((ft.high as u64) << 32) | (ft.low as u64);
    let (mut i, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default());
    unsafe {
        if GetSystemTimes(&mut i, &mut k, &mut u) != 0 {
            return CpuTimes {
                idle: to_u64(&i),
                kernel: to_u64(&k),
                user: to_u64(&u),
            };
        }
    }
    CpuTimes::default()
}

#[cfg(windows)]
fn read_sys_mem() -> (f64, f64, f64) {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    }
    let mut ms = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    unsafe {
        if GlobalMemoryStatusEx(&mut ms) != 0 && ms.ull_total_phys > 0 {
            let total_gb = ms.ull_total_phys as f64 / 1_073_741_824.0;
            let used_gb = (ms.ull_total_phys - ms.ull_avail_phys) as f64 / 1_073_741_824.0;
            let pct = ms.dw_memory_load as f64;
            return (pct, (used_gb * 10.0).round() / 10.0, (total_gb * 10.0).round() / 10.0);
        }
    }
    (0.0, 0.0, 0.0)
}

#[cfg(windows)]
fn read_app_cpu_total() -> u64 {
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessTimes(
            proc_handle: *mut std::ffi::c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    let to_u64 = |ft: &FileTime| ((ft.high as u64) << 32) | (ft.low as u64);
    let (mut c, mut e, mut k, mut u) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) != 0 {
            return to_u64(&k).saturating_add(to_u64(&u));
        }
    }
    0
}

#[cfg(windows)]
fn read_app_ram_mb() -> f64 {
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            proc_handle: *mut std::ffi::c_void,
            pmc: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    let mut pmc = unsafe { std::mem::zeroed::<ProcessMemoryCounters>() };
    pmc.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
    unsafe {
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            return ((pmc.working_set_size as f64 / 1_048_576.0) * 10.0).round() / 10.0;
        }
    }
    0.0
}

fn default_settings() -> Value {
    json!({
        "theme": "light",
        "resolution": 1920,
        "fps": 60,
        "bitrate_mbps": 20,
        "enable_audio": true,
        "stay_awake": true,
        "turn_screen_off": false,
        "always_on_top": false,
        "scrcpy_dir": "",
        "aoa_profile": "ghostifycast",
        "mirror_mode": "aoa",
        "video_codec": "h264",
        "setup_completed": false,
        "terms_accepted": false,
        "terms_accepted_at": "",
        "update_manifest_url": DEFAULT_UPDATE_MANIFEST_URL
    })
}

fn locate_base_dir() -> (PathBuf, PathBuf) {
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors() {
            let candidate = anc.join("GhostifyCast");
            if candidate.join("ui").join("index.html").is_file() {
                return (candidate, anc.to_path_buf());
            }
            if anc.join("ui").join("index.html").is_file() {
                let root = anc.parent().unwrap_or(anc).to_path_buf();
                return (anc.to_path_buf(), root);
            }
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("GhostifyCast").join("ui").is_dir() {
        return (cwd.join("GhostifyCast"), cwd);
    }
    (cwd.clone(), cwd.parent().unwrap_or(&cwd).to_path_buf())
}

fn hidden_cmd<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn ffmpeg_available() -> bool {
    hidden_cmd("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn scrcpy_paths(base_dir: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let tools = base_dir.join("tools").join("scrcpy");
    let scrcpy = if tools.join("scrcpy.exe").is_file() {
        Some(tools.join("scrcpy.exe"))
    } else {
        None
    };
    let adb = if tools.join("adb.exe").is_file() {
        Some(tools.join("adb.exe"))
    } else {
        None
    };
    (scrcpy, adb)
}

fn parse_semver(ver: &str) -> (u32, u32, u32) {
    let nums: Vec<u32> = ver
        .trim_start_matches(['v', 'V'])
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse().ok())
        .collect();
    (
        *nums.first().unwrap_or(&0),
        *nums.get(1).unwrap_or(&0),
        *nums.get(2).unwrap_or(&0),
    )
}

async fn fetch_update_manifest(url: &str) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .user_agent(format!("GhostifyCast/{APP_VERSION}"))
        .build()
        .map_err(|e| e.to_string())?;
    let data: Value = client
        .get(url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let remote = data
        .get("version")
        .or_else(|| data.get("versionName"))
        .or_else(|| data.get("tag_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim_start_matches(['v', 'V'])
        .trim()
        .to_string();
    if remote.is_empty() {
        return Err("Manifest missing 'version' field.".to_string());
    }
    let dl = data
        .get("downloadUrl")
        .or_else(|| data.get("html_url"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let notes = data
        .get("notes")
        .or_else(|| data.get("body"))
        .and_then(|v| v.as_str())
        .unwrap_or("Bug fixes and improvements.")
        .chars()
        .take(400)
        .collect::<String>();
    let avail = parse_semver(&remote) > parse_semver(APP_VERSION);
    Ok(json!({
        "ok": true,
        "configured": true,
        "current_version": APP_VERSION,
        "remote_version": remote,
        "update_available": avail,
        "download_url": dl,
        "notes": notes,
        "message": if avail { format!("Update v{remote} available!") } else { format!("Up to date (v{APP_VERSION})") }
    }))
}

#[cfg(windows)]
fn vcam_registered_name() -> Option<String> {
    let out = hidden_cmd("reg")
        .args([
            "query",
            r"HKLM\SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance",
            "/s",
            "/f",
            "GhostifyCast Virtual Camera",
        ])
        .output()
        .ok()?;
    if out.status.success() {
        Some("GhostifyCast Virtual Camera".to_string())
    } else {
        None
    }
}

#[cfg(windows)]
fn detect_system_capabilities() -> Value {
    let arch = std::env::var("PROCESSOR_ARCHITECTURE").unwrap_or_else(|_| "AMD64".to_string());
    let arch_up = arch.to_uppercase();
    let arch_label = match arch_up.as_str() {
        "AMD64" | "X64" => "x64 (64-bit)",
        "ARM64" => "ARM64",
        other => other,
    };
    let cpu_name = hidden_cmd("reg")
        .args([
            "query",
            r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            "/v",
            "ProcessorNameString",
        ])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .find(|l| l.contains("ProcessorNameString"))
                .and_then(|l| l.split("REG_SZ").nth(1))
                .map(|s| s.trim().to_string())
        })
        .unwrap_or_else(|| "x64 Processor".to_string());

    let gpu_out = hidden_cmd("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "(Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name) -join ' | '",
        ])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let gpu_lower = gpu_out.to_lowercase();
    let decoder = if gpu_lower.contains("nvidia") {
        "NVIDIA NVDEC (Hardware)"
    } else if gpu_lower.contains("amd") || gpu_lower.contains("radeon") {
        "AMD AMF (Hardware)"
    } else if gpu_lower.contains("intel") {
        "Intel Quick Sync (Hardware)"
    } else {
        "WebCodecs Auto (Hardware / Software fallback)"
    };
    let (_, _, ram_total_gb) = read_sys_mem();
    let recommended = if gpu_lower.contains("nvidia") || gpu_lower.contains("radeon") || gpu_lower.contains("iris") || ram_total_gb >= 15.0 {
        "1080p / 1600px · 60 FPS Smooth"
    } else if ram_total_gb >= 7.5 {
        "720p–1600px · 60 FPS Balanced"
    } else {
        "720p · 30 FPS Low-Memory"
    };
    json!({
        "arch": arch_label,
        "cpu": cpu_name,
        "gpu": if gpu_out.is_empty() { "Standard Display Adapter".to_string() } else { gpu_out },
        "decoder": decoder,
        "ram_total_gb": ram_total_gb,
        "recommended": recommended,
        "note": format!("Runs natively on {arch_label}. WebCodecs auto-selects {decoder} with software fallback.")
    })
}

#[cfg(not(windows))]
fn detect_system_capabilities() -> Value {
    json!({ "arch": "64-bit", "cpu": "Processor", "gpu": "GPU", "decoder": "WebCodecs Auto", "ram_total_gb": 0, "recommended": "1080p · 60 FPS", "note": "" })
}

#[cfg(not(windows))]
fn vcam_registered_name() -> Option<String> {
    None
}

// ---- HTTP Handlers ----

async fn serve_index(State(st): State<Arc<AppState>>) -> Response {
    match fs::read_to_string(st.ui_dir.join("index.html")) {
        Ok(html) => Html(html).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "UI index.html not found").into_response(),
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(st): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |sock| handle_ws(sock, st))
}

async fn handle_ws(sock: WebSocket, st: Arc<AppState>) {
    st.ws_clients.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let (mut sender, mut receiver) = sock.split();
    let init = json!({ "type": "state", "state": st.cast.lock().unwrap().clone() }).to_string();
    let _ = sender.send(Message::Text(init)).await;
    let pending_upd = st.pending_update.lock().unwrap().clone();
    if let Some(upd) = pending_upd {
        let _ = sender
            .send(Message::Text(
                json!({ "type": "app_update_available", "update": upd }).to_string(),
            ))
            .await;
    }

    let mut rx_text = st.ws_text_tx.subscribe();
    let mut rx_bin = st.ws_bin_tx.subscribe();

    let send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                res = rx_text.recv() => match res {
                    Ok(txt) => {
                        if sender.send(Message::Text(txt)).await.is_err() { break; }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
                res = rx_bin.recv() => match res {
                    Ok(bin) => {
                        if sender.send(Message::Binary(bin.to_vec())).await.is_err() { break; }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(t) = msg {
            if t == "ping" {
                let _ = st.ws_text_tx.send(json!({"type": "pong"}).to_string());
            }
        }
    }
    send_task.abort();
    let prev = st.ws_clients.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    if prev <= 1 && !st.headless {
        // Grace period (4s) so browser refresh (F5) cancels auto-shutdown cleanly,
        // while closing the GhostifyCast window immediately disconnects the phone & exits.
        let st_exit = st.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(4)).await;
            if st_exit.ws_clients.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                if st_exit.deafened_by_app.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    let _ = set_system_speaker_mute(false);
                }
                let _ = st_exit.recorder.stop();
                st_exit.vcam.stop();
                st_exit.aoa.lock().await.stop();
                st_exit.wifi_hub.disconnect_all().await;
                tokio::time::sleep(Duration::from_millis(200)).await;
                std::process::exit(0);
            }
        });
    }
}

async fn api_state(State(st): State<Arc<AppState>>) -> Json<Value> {
    let (aoa_ok, aoa_note) = UsbAoaManager::capabilities_note();
    let (scrcpy_p, adb_p) = scrcpy_paths(&st.base_dir);
    let apk = st.find_latest_apk();
    let gcam = vcam_registered_name();
    let settings = st.settings.lock().await.clone();
    let cast = st.cast.lock().unwrap().clone();
    let logs: Vec<LogEntry> = st.logs.lock().unwrap().iter().rev().take(40).rev().cloned().collect();
    Json(json!({
        "version": APP_VERSION,
        "engine": "rust",
        "state": cast,
        "settings": settings,
        "network": {
            "ips": get_local_ips(),
            "discovery_port": DISCOVERY_PORT,
            "stream_port": STREAM_PORT,
            "update_port": UPDATE_PORT,
            "latest_apk": apk.as_ref().map(|a| a.0.file_name().unwrap().to_string_lossy().to_string()),
            "latest_apk_version": apk.as_ref().map(|a| a.2.clone()),
            "latest_apk_code": apk.as_ref().map(|a| a.1).unwrap_or(0),
            "http_port": st.http_port,
        },
        "tools": {
            "ffmpeg_available": ffmpeg_available(),
            "scrcpy_available": scrcpy_p.is_some(),
            "adb_available": adb_p.is_some(),
            "scrcpy_path": scrcpy_p,
            "adb_path": adb_p,
        },
        "aoa": {
            "pyusb_installed": true,
            "libusb_ready": aoa_ok,
            "note": aoa_note,
            "active": st.aoa.lock().await.is_running(),
        },
        "vcam": {
            "available": false,
            "ghostify_cam_installed": gcam.is_some(),
            "device": gcam.unwrap_or_else(|| "OBS Virtual Camera".to_string()),
            "running": false,
            "send_fps": 0,
            "frames_sent": 0,
            "source_size": "—",
            "config": {
                "width": 1920, "height": 1080, "fps": 30, "backend": "auto",
                "fit": "fit", "aspect": "auto", "bg_mode": "black", "zoom": 100,
                "crop_top": 0, "crop_bottom": 0, "crop_left": 0, "crop_right": 0,
                "mirror_h": false, "flip_v": false, "rotation": 0, "paused": false,
                "brightness": 0, "contrast": 1.0
            }
        },
        "audio": { "sample_rate": AUDIO_SAMPLE_RATE, "channels": AUDIO_CHANNELS, "bits": 16 },
        "hardware": st.hw_caps,
        "logs": logs
    }))
}

async fn api_settings(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Json<Value> {
    let mut settings = st.settings.lock().await;
    if let (Some(dst), Some(src)) = (settings.as_object_mut(), body.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    let sa = settings.get("stay_awake").and_then(|v| v.as_bool()).unwrap_or(true);
    let res = settings.get("resolution").and_then(|v| v.as_i64()).unwrap_or(1920) as i32;
    let fps = settings.get("fps").and_then(|v| v.as_i64()).unwrap_or(60) as i32;
    let br = settings.get("bitrate_mbps").and_then(|v| v.as_i64()).unwrap_or(10) as i32 * 1_000_000;
    let aud = settings.get("enable_audio").and_then(|v| v.as_bool()).unwrap_or(true);
    st.save_settings(&settings);
    let snapshot = settings.clone();
    drop(settings);

    {
        let mut wc = st.wifi_cfg.lock().await;
        wc.width = res;
        wc.fps = fps;
        wc.bitrate = br;
        wc.enable_audio = aud;
        wc.stay_awake = sa;
    }
    st.aoa.lock().await.set_stay_awake(sa);
    apply_windows_stay_awake(sa);
    st.wifi_hub.send_stay_awake_all(sa).await;
    st.log("Settings updated.", "info");
    Json(json!({ "ok": true, "settings": snapshot }))
}

async fn api_stay_awake(State(st): State<Arc<AppState>>, body: Option<Json<Value>>) -> Json<Value> {
    let mut settings = st.settings.lock().await;
    let cur = settings.get("stay_awake").and_then(|v| v.as_bool()).unwrap_or(true);
    let enabled = body
        .and_then(|b| b.get("enabled").and_then(|v| v.as_bool()))
        .unwrap_or(!cur);
    if let Some(obj) = settings.as_object_mut() {
        obj.insert("stay_awake".to_string(), json!(enabled));
    }
    st.save_settings(&settings);
    drop(settings);

    st.wifi_cfg.lock().await.stay_awake = enabled;
    st.aoa.lock().await.set_stay_awake(enabled);
    apply_windows_stay_awake(enabled);
    st.wifi_hub.send_stay_awake_all(enabled).await;
    st.log(
        format!("Stay Awake {} (PC + Phone).", if enabled { "ON" } else { "OFF" }),
        "info",
    );
    Json(json!({ "ok": true, "stay_awake": enabled }))
}

async fn api_aoa_start(State(st): State<Arc<AppState>>) -> Json<Value> {
    let (res, fps, br, aud, sa, generic) = {
        let s = st.settings.lock().await;
        (
            s.get("resolution").and_then(|v| v.as_i64()).unwrap_or(1920) as i32,
            s.get("fps").and_then(|v| v.as_i64()).unwrap_or(60) as i32,
            s.get("bitrate_mbps").and_then(|v| v.as_i64()).unwrap_or(10) as i32 * 1_000_000,
            s.get("enable_audio").and_then(|v| v.as_bool()).unwrap_or(true),
            s.get("stay_awake").and_then(|v| v.as_bool()).unwrap_or(true),
            s.get("aoa_profile").and_then(|v| v.as_str()) == Some("generic_aoa"),
        )
    };
    let st_cb = st.clone();
    let mut aoa = st.aoa.lock().await;
    aoa.set_stay_awake(sa);
    aoa.start(res, 1080, 320, fps, br, aud, generic, move |evt| {
        st_cb.handle_event(evt, "aoa");
    });
    Json(json!({ "ok": true }))
}

async fn api_aoa_stop(State(st): State<Arc<AppState>>) -> Json<Value> {
    st.aoa.lock().await.stop();
    Json(json!({ "ok": true }))
}

async fn api_wifi_prompt(State(st): State<Arc<AppState>>) -> Json<Value> {
    match broadcast_wifi_prompt() {
        Ok(host) => {
            st.log(format!("Sent Wi-Fi start prompt (UDP 53544 → {host})."), "info");
            Json(json!({ "ok": true, "host": host }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}

async fn api_screenshot(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Json<Value> {
    let ctype = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    let raw_opt: Option<(Vec<u8>, &str)> = if ctype.starts_with("image/") && body.len() > 64 {
        let ext = if ctype.contains("jpeg") { "jpg" } else { "png" };
        Some((body.to_vec(), ext))
    } else if let Ok(v) = serde_json::from_slice::<Value>(&body) {
        v.get("data_url")
            .and_then(|d| d.as_str())
            .and_then(|du| du.split_once(','))
            .and_then(|(_, b64)| base64::engine::general_purpose::STANDARD.decode(b64).ok())
            .map(|bytes| (bytes, "png"))
    } else {
        None
    };

    let saved = match raw_opt {
        Some((bytes, ext)) => Some((bytes, ext)),
        None => {
            let rec = st.recorder.clone();
            tokio::task::spawn_blocking(move || rec.render_cached_png())
                .await
                .ok()
                .flatten()
                .map(|b| (b, "png"))
        }
    };

    match saved {
        Some((bytes, ext)) => {
            let name = format!("ghostify_{}.{}", Local::now().format("%Y%m%d_%H%M%S"), ext);
            let fp = st.captures_dir.join(&name);
            if fs::write(&fp, &bytes).is_ok() {
                st.log(format!("Screenshot saved: {name}"), "info");
                return Json(json!({ "ok": true, "file": name, "url": format!("/captures/{name}") }));
            }
            Json(json!({ "ok": false, "error": "Failed to write screenshot." }))
        }
        None => Json(json!({ "ok": false, "error": "No active frame to capture." })),
    }
}

async fn api_record(State(st): State<Arc<AppState>>, body: Option<Json<Value>>) -> Json<Value> {
    let action = body
        .and_then(|b| b.get("action").and_then(|v| v.as_str()).map(String::from))
        .unwrap_or_else(|| "toggle".to_string());
    let is_rec = st.cast.lock().unwrap().recording;
    if action == "stop" || (action == "toggle" && is_rec) {
        {
            let mut s = st.cast.lock().unwrap();
            s.recording = false;
            s.record_file = None;
        }
        let rec = st.recorder.clone();
        let res = tokio::task::spawn_blocking(move || rec.stop()).await.unwrap_or(Ok(None));
        st.broadcast_state("state");
        return match res {
            Ok(Some(p)) => {
                let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                let enc = st.recorder.last_encoder.lock().unwrap().clone();
                if enc.is_empty() {
                    st.log(format!("Recording saved: {name}"), "info");
                } else {
                    st.log(format!("Recording saved: {name} [{enc}]"), "info");
                }
                Json(json!({ "ok": true, "recording": false, "file": name, "encoder": enc, "url": format!("/captures/{name}") }))
            }
            Ok(None) => Json(json!({ "ok": false, "recording": false, "error": "No frames recorded." })),
            Err(e) => {
                st.log(format!("Recording failed: {e}"), "error");
                Json(json!({ "ok": false, "recording": false, "error": e }))
            }
        };
    }

    let name = format!("ghostify_{}.mp4", Local::now().format("%Y%m%d_%H%M%S"));
    let fp = st.captures_dir.join(&name);
    match st.recorder.start(fp) {
        Ok(()) => {
            {
                let mut s = st.cast.lock().unwrap();
                s.recording = true;
                s.record_file = Some(name.clone());
            }
            st.broadcast_state("state");
            st.log(format!("Recording started: {name}"), "info");
            Json(json!({ "ok": true, "recording": true, "file": name }))
        }
        Err(e) => Json(json!({ "ok": false, "recording": false, "error": e })),
    }
}

async fn api_captures(State(st): State<Arc<AppState>>) -> Json<Value> {
    let mut items = Vec::new();
    if let Ok(rd) = fs::read_dir(&st.captures_dir) {
        let mut files: Vec<_> = rd.flatten().collect();
        files.sort_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
        files.reverse();
        for e in files {
            let p = e.path();
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            // Never show internal temporary segment files in Captures
            if name.contains(".tmp.") || name.ends_with(".tmp") {
                continue;
            }
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "mp4" | "mkv") {
                let meta = e.metadata().ok();
                let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                if size == 0 {
                    continue;
                }
                let modified = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .map(|t| chrono::DateTime::<Local>::from(t).format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default();
                items.push(json!({
                    "name": name,
                    "type": if ext == "mp4" || ext == "mkv" { "video" } else { "image" },
                    "size": size,
                    "modified": modified,
                    "url": format!("/captures/{name}")
                }));
            }
        }
    }
    Json(json!({ "items": items, "folder": st.captures_dir.to_string_lossy() }))
}

fn safe_capture_path(captures_dir: &Path, raw_name: &str) -> Option<PathBuf> {
    let base = Path::new(raw_name).file_name()?;
    let fp = captures_dir.join(base);
    if fp.is_file() { Some(fp) } else { None }
}

async fn api_capture_delete(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Json<Value> {
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let Some(fp) = safe_capture_path(&st.captures_dir, name) else {
        return Json(json!({ "ok": false, "error": "File not found." }));
    };
    match fs::remove_file(&fp) {
        Ok(()) => {
            st.log(format!("Deleted capture: {name}"), "info");
            Json(json!({ "ok": true }))
        }
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn api_capture_clipboard(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Json<Value> {
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let mode = body.get("mode").and_then(|v| v.as_str()).unwrap_or("copy");
    let Some(fp) = safe_capture_path(&st.captures_dir, name) else {
        return Json(json!({ "ok": false, "error": "File not found." }));
    };
    let path_str = fp.to_string_lossy().replace('\'', "''");
    // Copy or Cut (Preferred DropEffect: 5=Copy, 2=Move/Cut) to native Windows clipboard
    let effect: u8 = if mode == "cut" { 2 } else { 5 };
    let ps_script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; \
         $d = New-Object System.Windows.Forms.DataObject; \
         $col = New-Object System.Collections.Specialized.StringCollection; \
         [void]$col.Add('{path_str}'); \
         $d.SetFileDropList($col); \
         $ms = New-Object System.IO.MemoryStream; \
         $ms.Write(@({effect},0,0,0),0,4); \
         $d.SetData('Preferred DropEffect',$ms); \
         [System.Windows.Forms.Clipboard]::SetDataObject($d,$true)"
    );
    let out = hidden_cmd("powershell")
        .args(["-NoProfile", "-STA", "-Command", &ps_script])
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let label = if mode == "cut" { "Cut" } else { "Copied" };
            st.log(format!("{label} to clipboard: {name}"), "info");
            Json(json!({ "ok": true, "mode": mode }))
        }
        Ok(o) => Json(json!({ "ok": false, "error": String::from_utf8_lossy(&o.stderr).trim().to_string() })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn api_capture_share(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Json<Value> {
    let name = body.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let Some(fp) = safe_capture_path(&st.captures_dir, name) else {
        return Json(json!({ "ok": false, "error": "File not found." }));
    };
    let arg = format!("/select,{}", fp.to_string_lossy());
    let _ = Command::new("explorer").arg(arg).spawn();
    Json(json!({ "ok": true, "path": fp.to_string_lossy() }))
}

#[derive(Deserialize)]
struct CapPropQuery {
    name: String,
}

async fn api_capture_properties(State(st): State<Arc<AppState>>, Query(q): Query<CapPropQuery>) -> Json<Value> {
    let Some(fp) = safe_capture_path(&st.captures_dir, &q.name) else {
        return Json(json!({ "ok": false, "error": "File not found." }));
    };
    let meta = match fs::metadata(&fp) {
        Ok(m) => m,
        Err(e) => return Json(json!({ "ok": false, "error": e.to_string() })),
    };
    let size = meta.len();
    let ext = fp.extension().and_then(|s| s.to_str()).unwrap_or("").to_uppercase();
    let modified = meta
        .modified()
        .ok()
        .map(|t| chrono::DateTime::<Local>::from(t).format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default();
    let name = fp.file_name().unwrap().to_string_lossy().to_string();
    Json(json!({
        "ok": true,
        "name": name,
        "path": fp.to_string_lossy(),
        "type": if ext == "MP4" || ext == "MKV" { format!("{ext} Video") } else { format!("{ext} Image") },
        "size": size,
        "modified": modified,
        "url": format!("/captures/{name}")
    }))
}

async fn api_setup_status(State(st): State<Arc<AppState>>) -> Json<Value> {
    let (aoa_ok, aoa_note) = UsbAoaManager::capabilities_note();
    let (scrcpy_p, adb_p) = scrcpy_paths(&st.base_dir);
    let gcam = vcam_registered_name();
    let apk = st.find_latest_apk();
    let ip = get_local_ips().first().cloned().unwrap_or_else(|| "127.0.0.1".to_string());
    let setup_done = st
        .settings
        .lock()
        .await
        .get("setup_completed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Json(json!({
        "ok": true,
        "setup_completed": setup_done,
        "checks": {
            "aoa_backend": aoa_ok,
            "aoa_note": aoa_note,
            "ffmpeg": crate::recorder::ffmpeg_status().0,
            "vcam_python": gcam.is_some(),
            "vcam_named": gcam.is_some(),
            "vcam_device": gcam.unwrap_or_else(|| "OBS Virtual Camera".to_string()),
            "scrcpy": scrcpy_p.is_some(),
            "adb": adb_p.is_some(),
            "android_usb_count": 0,
            "aoa_ready_count": 0
        },
        "apk": {
            "name": apk.as_ref().map(|a| a.0.file_name().unwrap().to_string_lossy().to_string()),
            "version": apk.as_ref().map(|a| a.2.clone()),
            "code": apk.as_ref().map(|a| a.1).unwrap_or(0),
            "url": format!("http://{ip}:{UPDATE_PORT}/")
        },
        "hardware": st.hw_caps
    }))
}

#[derive(Deserialize)]
struct UpdateQuery {
    url: Option<String>,
}

async fn api_app_update_check(
    State(st): State<Arc<AppState>>,
    Query(q): Query<UpdateQuery>,
) -> Json<Value> {
    let url = q
        .url
        .filter(|u| !u.trim().is_empty())
        .or_else(|| {
            st.settings
                .try_lock()
                .ok()
                .and_then(|s| s.get("update_manifest_url").and_then(|v| v.as_str()).map(String::from))
                .filter(|u| !u.trim().is_empty())
        })
        .unwrap_or_else(|| DEFAULT_UPDATE_MANIFEST_URL.to_string())
        .trim()
        .to_string();
    if url.is_empty() {
        return Json(json!({
            "ok": true,
            "configured": false,
            "current_version": APP_VERSION,
            "update_available": false,
            "message": format!("You are on v{APP_VERSION} (Rust). Add an update manifest URL to check online updates.")
        }));
    }
    match fetch_update_manifest(&url).await {
        Ok(res) => {
            if res.get("update_available").and_then(|b| b.as_bool()).unwrap_or(false) {
                *st.pending_update.lock().unwrap() = Some(res.clone());
            }
            Json(res)
        }
        Err(e) => Json(json!({ "ok": false, "error": format!("Update check failed: {e}") })),
    }
}

async fn api_app_update_open(Json(body): Json<Value>) -> Json<Value> {
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Json(json!({ "ok": false, "error": "Invalid update URL." }));
    }
    let _ = hidden_cmd("cmd").args(["/C", "start", "", url]).spawn();
    Json(json!({ "ok": true }))
}

async fn api_app_update_install(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Json<Value> {
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Json(json!({ "ok": false, "error": "Invalid update URL." }));
    }
    st.log(format!("Downloading update from {url}…"), "info");
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(format!("GhostifyCast/{APP_VERSION}"))
        .build()
    {
        Ok(c) => c,
        Err(e) => return Json(json!({ "ok": false, "error": e.to_string() })),
    };
    let resp = match client.get(&url).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => return Json(json!({ "ok": false, "error": format!("Download failed: HTTP {}", r.status()) })),
        Err(e) => return Json(json!({ "ok": false, "error": format!("Download failed: {e}") })),
    };
    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => return Json(json!({ "ok": false, "error": format!("Read error: {e}") })),
    };
    if bytes.len() < 100_000 {
        return Json(json!({ "ok": false, "error": "Downloaded installer looks incomplete." }));
    }
    let installer_path = std::env::temp_dir().join("GhostifyCast-Update-Setup.exe");
    if let Err(e) = fs::write(&installer_path, &bytes) {
        return Json(json!({ "ok": false, "error": format!("Could not save installer: {e}") }));
    }
    st.log(format!("Update downloaded ({} KB). Starting installer…", bytes.len() / 1024), "info");
    // Release any background adb/scrcpy file locks before Setup starts
    let _ = hidden_cmd("taskkill").args(["/F", "/IM", "adb.exe"]).output();
    let _ = hidden_cmd("taskkill").args(["/F", "/IM", "scrcpy.exe"]).output();
    // Launch GUI installer detached in its own process group so exiting GhostifyCast never kills it
    let mut cmd = Command::new(&installer_path);
    cmd.args(["/SP-", "/SILENT", "/NORESTART", "/CLOSEAPPLICATIONS", "/FORCECLOSEAPPLICATIONS"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0208); // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
    }
    match cmd.spawn() {
        Ok(_) => {
            // Give the browser time to receive the JSON response before exiting so Setup can replace ghostifycast.exe
            tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(1200)).await;
                std::process::exit(0);
            });
            Json(json!({ "ok": true, "message": "Installing update — GhostifyCast will restart shortly." }))
        }
        Err(e) => Json(json!({ "ok": false, "error": format!("Could not start installer: {e}") })),
    }
}

async fn api_open_folder(State(st): State<Arc<AppState>>, body: Option<Json<Value>>) -> Json<Value> {
    let target = body
        .and_then(|b| b.get("target").and_then(|v| v.as_str()).map(String::from))
        .unwrap_or_else(|| "captures".to_string());
    let path = if target == "captures" {
        st.captures_dir.clone()
    } else {
        st.project_root.clone()
    };
    let _ = Command::new("explorer").arg(&path).spawn();
    Json(json!({ "ok": true, "path": path.to_string_lossy() }))
}

async fn api_vcam_status(State(st): State<Arc<AppState>>) -> Json<Value> {
    let gcam = vcam_registered_name();
    if let Some(ref name) = gcam {
        st.vcam.set_device_name(name.clone());
    }
    Json(json!({
        "ok": true,
        "vcam": st.vcam.status_json(gcam.is_some()),
    }))
}

async fn api_vcam_start(State(st): State<Arc<AppState>>, body: Option<Json<Value>>) -> Json<Value> {
    let gcam = vcam_registered_name();
    if let Some(ref name) = gcam {
        st.vcam.set_device_name(name.clone());
    }
    let patch = body.as_ref().map(|b| &b.0);
    match st.vcam.start(patch) {
        Ok(()) => {
            let status = st.vcam.status_json(gcam.is_some());
            st.log("Virtual Camera started (native Rust -> UnityCapture).", "info");
            Json(json!({ "ok": true, "vcam": status }))
        }
        Err(e) => {
            st.log(format!("Virtual Camera error: {e}"), "error");
            Json(json!({ "ok": false, "error": e, "vcam": st.vcam.status_json(gcam.is_some()) }))
        }
    }
}

async fn api_vcam_stop(State(st): State<Arc<AppState>>) -> Json<Value> {
    st.vcam.stop();
    st.log("Virtual Camera stopped.", "info");
    let gcam = vcam_registered_name();
    Json(json!({ "ok": true, "vcam": st.vcam.status_json(gcam.is_some()) }))
}

async fn api_vcam_config(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Json<Value> {
    st.vcam.update_config(&body);
    let gcam = vcam_registered_name();
    Json(json!({ "ok": true, "vcam": st.vcam.status_json(gcam.is_some()) }))
}

async fn api_vcam_resync(State(st): State<Arc<AppState>>) -> Json<Value> {
    st.vcam.resync();
    let gcam = vcam_registered_name();
    Json(json!({ "ok": true, "vcam": st.vcam.status_json(gcam.is_some()) }))
}

async fn api_vcam_install(State(st): State<Arc<AppState>>) -> Json<Value> {
    let bat = st.base_dir.join("Install GhostifyCast Camera.bat");
    if !bat.is_file() {
        return Json(json!({ "ok": false, "error": "Install GhostifyCast Camera.bat not found." }));
    }
    let _ = hidden_cmd("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("Start-Process -FilePath '{}' -ArgumentList '/silent' -Verb RunAs", bat.to_string_lossy()),
        ])
        .spawn();
    Json(json!({ "ok": true }))
}

fn parse_pnp_id_part(instance_id: &str, key: &str) -> Option<String> {
    let upper = instance_id.to_uppercase();
    let idx = upper.find(key)?;
    let rest = &upper[idx + key.len()..];
    let val: String = rest
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    if val.is_empty() { None } else { Some(val) }
}

async fn api_drivers(State(st): State<Arc<AppState>>) -> Json<Value> {
    let (_aoa_ok, aoa_note) = UsbAoaManager::capabilities_note();
    let usb_list = tokio::task::spawn_blocking(crate::usb_aoa::list_usb_devices)
        .await
        .unwrap_or_default();
    let pnp_list = tokio::task::spawn_blocking(scan_pnp_android_devices)
        .await
        .unwrap_or_default();

    let total_usb = usb_list.len();
    let aoa_ready = usb_list.iter().filter(|d| d.is_aoa).count();
    let mut android_devices: Vec<Value> = usb_list
        .iter()
        .filter(|d| d.is_android)
        .map(|d| {
            let (driver_mode, driver_label, service, recommendation) = if d.is_aoa && d.can_open {
                ("AOA_READY", "AOA Ready", "WinUSB / libusb", "Ready for No-Debug USB Cast.")
            } else if d.can_open {
                ("WINUSB", "WinUSB OK", "WinUSB / libusb", "Driver OK — click Start USB Cast to switch to AOA.")
            } else {
                (
                    "NEEDS_WINUSB",
                    "Needs WinUSB",
                    "OEM / MTP Driver",
                    "Click 'Setup USB Driver (Zadig)' above → select this device → WinUSB → Replace Driver.",
                )
            };
            json!({
                "id": d.id,
                "name": format!("{} ({}:{})", d.vendor, d.vid, d.pid),
                "vendor": d.vendor,
                "vid": d.vid,
                "pid": d.pid,
                "mi": "",
                "service": service,
                "driver_mode": driver_mode,
                "driver_label": driver_label,
                "recommendation": recommendation,
                "is_aoa": d.is_aoa,
                "can_open": d.can_open,
                "status": d.status,
                "source": "libusb"
            })
        })
        .collect();
    for p in &pnp_list {
        let name = p.get("FriendlyName").and_then(|v| v.as_str()).unwrap_or("Android Device");
        let id = p.get("InstanceId").and_then(|v| v.as_str()).unwrap_or("");
        let cls = p.get("Class").and_then(|v| v.as_str()).unwrap_or("USB");
        let status = p.get("Status").and_then(|v| v.as_str()).unwrap_or("OK");
        let vid = parse_pnp_id_part(id, "VID_").unwrap_or_else(|| "—".to_string());
        let pid = parse_pnp_id_part(id, "PID_").unwrap_or_else(|| "—".to_string());
        let mi = parse_pnp_id_part(id, "MI_").unwrap_or_default();
        let vendor = if vid != "—" {
            u16::from_str_radix(&vid, 16)
                .map(crate::usb_aoa::vendor_name)
                .unwrap_or("Android")
        } else {
            "Android"
        };
        let is_adb_iface = name.to_uppercase().contains("ADB")
            || cls.eq_ignore_ascii_case("AndroidUsbDeviceClass");
        let is_winusb = cls.eq_ignore_ascii_case("USBDevice")
            || name.to_uppercase().contains("WINUSB");
        let is_composite = name.to_uppercase().contains("COMPOSITE");
        let (driver_mode, driver_label, recommendation): (&str, &str, String) = if is_adb_iface {
            ("ADB_READY", "ADB Ready", "Ready for USB Debug (scrcpy) mode.".to_string())
        } else if is_winusb {
            ("WINUSB", "WinUSB OK", "Ready for USB No-Debug (AOA) Cast.".to_string())
        } else if is_composite {
            (
                "NEEDS_WINUSB",
                "OEM Driver",
                "In Zadig: Options → List All Devices → select this Composite Device → WinUSB → Replace Driver.".to_string(),
            )
        } else {
            (
                "NEEDS_WINUSB",
                "MTP / OEM",
                format!("Windows PnP: {status} ({cls}). Bind WinUSB via Zadig for No-Debug USB Cast, or use Wi-Fi Cast."),
            )
        };
        android_devices.push(json!({
            "id": id,
            "name": name,
            "vendor": vendor,
            "vid": vid,
            "pid": pid,
            "mi": mi,
            "class": cls,
            "service": cls,
            "driver_mode": driver_mode,
            "driver_label": driver_label,
            "recommendation": recommendation,
            "is_aoa": false,
            "can_open": is_winusb,
            "status": format!("Windows PnP: {status} ({cls})"),
            "source": "pnp"
        }));
    }

    let (_, adb_p) = scrcpy_paths(&st.base_dir);
    let mut adb_ready = 0usize;
    if let Some(adb) = &adb_p {
        if let Ok(out) = hidden_cmd(adb).arg("devices").output() {
            let text = String::from_utf8_lossy(&out.stdout);
            adb_ready = text
                .lines()
                .skip(1)
                .filter(|l| l.ends_with("\tdevice") || l.contains(" device"))
                .count();
        }
    }

    let (ff_ok, ff_path) = crate::recorder::ffmpeg_status();
    let android_candidates = android_devices.len();
    st.log(
        format!(
            "Driver scan: {total_usb} USB, {android_candidates} Android/PnP candidates, {aoa_ready} AOA, {adb_ready} ADB, ffmpeg={}",
            if ff_ok { "OK" } else { "MISSING" }
        ),
        "info",
    );

    Json(json!({
        "summary": {
            "total_usb": total_usb,
            "android_candidates": android_candidates,
            "aoa_ready": aoa_ready,
            "adb_ready": adb_ready,
            "ffmpeg_ok": ff_ok,
        },
        "ffmpeg": { "ok": ff_ok, "path": ff_path },
        "android_devices": android_devices,
        "devices": usb_list,
        "pnp_devices": pnp_list,
        "supported_drivers": [
            { "name": "libusbK / WinUSB (Zadig)", "purpose": aoa_note },
            { "name": "Samsung Mobile USB Driver", "purpose": "Required for Galaxy phones & tablets (VID 04E8). For No-Debug AOA, bind WinUSB in Zadig." },
            { "name": "OnePlus / OPPO USB Driver", "purpose": "Required for OnePlus phones (VID 2A70 / 22D9). Close OEM sync tools if access is denied." },
            { "name": "FFmpeg (Record & Virtual Cam)", "purpose": if ff_ok { format!("Installed: {ff_path}") } else { "Missing — click 'Install FFmpeg' in Settings to enable Recording & Virtual Camera.".to_string() } }
        ]
    }))
}

#[derive(serde::Deserialize, Default)]
struct AutoDriverReq {
    vid: Option<String>,
    pid: Option<String>,
    name: Option<String>,
    mi: Option<String>,
}

// ---- Native Windows Core Audio Main Speaker Mute (Deafen) ----
#[cfg(windows)]
mod win_audio {
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    #[derive(Copy, Clone)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
        data1: 0xBCDE0395,
        data2: 0xE52F,
        data3: 0x467C,
        data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
    };
    const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid {
        data1: 0xA95664D2,
        data2: 0x9614,
        data3: 0x4F35,
        data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
    };
    const IID_IAUDIO_ENDPOINT_VOLUME: Guid = Guid {
        data1: 0x5CDF2C82,
        data2: 0x841E,
        data3: 0x4546,
        data4: [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A],
    };

    const CLSCTX_ALL: u32 = 23;
    const COINIT_MULTITHREADED: u32 = 0;

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
    }

    unsafe fn release(obj: *mut c_void) {
        if obj.is_null() {
            return;
        }
        let vtbl = *(obj as *mut *const *const c_void);
        let f: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
        let _ = f(obj);
    }

    fn with_endpoint_volume<T, F: FnOnce(*mut c_void) -> Result<T, String>>(func: F) -> Result<T, String> {
        unsafe {
            let hr_init = CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED);
            let need_uninit = hr_init == 0 || hr_init == 1; // S_OK or S_FALSE

            let mut enumerator: *mut c_void = ptr::null_mut();
            let hr = CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enumerator,
            );
            if hr < 0 || enumerator.is_null() {
                if need_uninit { CoUninitialize(); }
                return Err(format!("CoCreateInstance(MMDeviceEnumerator) failed: 0x{hr:08X}"));
            }

            // IMMDeviceEnumerator::GetDefaultAudioEndpoint (slot 4): eRender=0, eConsole=0
            let e_vtbl = *(enumerator as *mut *const *const c_void);
            let get_default: extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32 =
                std::mem::transmute(*e_vtbl.add(4));
            let mut device: *mut c_void = ptr::null_mut();
            let hr_dev = get_default(enumerator, 0, 0, &mut device);
            if hr_dev < 0 || device.is_null() {
                release(enumerator);
                if need_uninit { CoUninitialize(); }
                return Err(format!("GetDefaultAudioEndpoint failed: 0x{hr_dev:08X}"));
            }

            // IMMDevice::Activate (slot 3)
            let d_vtbl = *(device as *mut *const *const c_void);
            let activate: extern "system" fn(
                *mut c_void,
                *const Guid,
                u32,
                *mut c_void,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(*d_vtbl.add(3));
            let mut vol: *mut c_void = ptr::null_mut();
            let hr_act = activate(device, &IID_IAUDIO_ENDPOINT_VOLUME, CLSCTX_ALL, ptr::null_mut(), &mut vol);
            if hr_act < 0 || vol.is_null() {
                release(device);
                release(enumerator);
                if need_uninit { CoUninitialize(); }
                return Err(format!("Activate(IAudioEndpointVolume) failed: 0x{hr_act:08X}"));
            }

            let out = func(vol);
            release(vol);
            release(device);
            release(enumerator);
            if need_uninit { CoUninitialize(); }
            out
        }
    }

    pub fn set_mute(mute: bool) -> Result<(), String> {
        with_endpoint_volume(|vol| unsafe {
            let vtbl = *(vol as *mut *const *const c_void);
            // IAudioEndpointVolume::SetMute (slot 14)
            let set_m: extern "system" fn(*mut c_void, i32, *const c_void) -> i32 =
                std::mem::transmute(*vtbl.add(14));
            let hr = set_m(vol, if mute { 1 } else { 0 }, ptr::null());
            if hr < 0 {
                Err(format!("SetMute failed: 0x{hr:08X}"))
            } else {
                Ok(())
            }
        })
    }

    pub fn get_mute() -> Result<bool, String> {
        with_endpoint_volume(|vol| unsafe {
            let vtbl = *(vol as *mut *const *const c_void);
            // IAudioEndpointVolume::GetMute (slot 15)
            let get_m: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(*vtbl.add(15));
            let mut val: i32 = 0;
            let hr = get_m(vol, &mut val);
            if hr < 0 {
                Err(format!("GetMute failed: 0x{hr:08X}"))
            } else {
                Ok(val != 0)
            }
        })
    }
}

fn set_system_speaker_mute(mute: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        return win_audio::set_mute(mute);
    }
    #[cfg(not(windows))]
    {
        let _ = mute;
        Err("Only supported on Windows".to_string())
    }
}

fn get_system_speaker_mute() -> Result<bool, String> {
    #[cfg(windows)]
    {
        return win_audio::get_mute();
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

async fn api_audio_deafen_get() -> Json<Value> {
    match tokio::task::spawn_blocking(get_system_speaker_mute).await {
        Ok(Ok(m)) => Json(json!({ "ok": true, "deafened": m })),
        Ok(Err(e)) => Json(json!({ "ok": false, "deafened": false, "error": e })),
        Err(e) => Json(json!({ "ok": false, "deafened": false, "error": e.to_string() })),
    }
}

#[derive(serde::Deserialize, Default)]
struct DeafenReq {
    enabled: Option<bool>,
}

async fn api_audio_deafen_post(
    State(st): State<Arc<AppState>>,
    Json(req): Json<DeafenReq>,
) -> Json<Value> {
    let target = match req.enabled {
        Some(v) => v,
        None => !get_system_speaker_mute().unwrap_or(false),
    };
    let res = tokio::task::spawn_blocking(move || set_system_speaker_mute(target))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    match res {
        Ok(()) => {
            st.deafened_by_app.store(target, std::sync::atomic::Ordering::SeqCst);
            st.log(
                if target {
                    "Deafen ON: main Windows speakers muted (OBS Application Audio Capture keeps full audio)."
                } else {
                    "Deafen OFF: main Windows speakers unmuted."
                },
                "info",
            );
            Json(json!({ "ok": true, "deafened": target }))
        }
        Err(e) => {
            st.log(format!("Deafen failed: {e}"), "error");
            Json(json!({ "ok": false, "error": e }))
        }
    }
}

async fn api_drivers_auto_install(
    State(st): State<Arc<AppState>>,
    Json(req): Json<AutoDriverReq>,
) -> Json<Value> {
    let vid = req
        .vid
        .unwrap_or_default()
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X")
        .to_uppercase();
    let pid = req
        .pid
        .unwrap_or_default()
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X")
        .to_uppercase();
    if vid.len() != 4 || pid.len() != 4 || !vid.chars().all(|c| c.is_ascii_hexdigit()) || !pid.chars().all(|c| c.is_ascii_hexdigit()) {
        return Json(json!({ "ok": false, "error": "Invalid USB VID/PID. Please pick your device from USB Drivers." }));
    }
    let clean_name: String = req
        .name
        .unwrap_or_else(|| "Android Device".to_string())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')'))
        .collect();
    let dev_name = if clean_name.trim().is_empty() {
        "Android Device".to_string()
    } else {
        clean_name.trim().to_string()
    };
    let mi_clean = req
        .mi
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>();

    let wdi = st.base_dir.join("tools").join("wdi-simple.exe");
    if !wdi.is_file() {
        return Json(json!({ "ok": false, "fallback": "zadig", "error": "Built-in installer (wdi-simple.exe) not found. Use Open Zadig instead." }));
    }

    st.log(format!("Running native libwdi WinUSB installer for {dev_name} ({vid}:{pid})…"), "info");
    let vid_out = vid.clone();
    let pid_out = pid.clone();
    let res = tokio::task::spawn_blocking(move || {
        let tmp_dir = std::env::temp_dir().join(format!("ghostify_winusb_{vid}_{pid}"));
        let _ = fs::create_dir_all(&tmp_dir);
        let mut args = format!(
            "-n \"{}\" -v 0x{vid} -p 0x{pid} -t 0 -d \"{}\" -b -s -o 300000",
            dev_name,
            tmp_dir.display()
        );
        if !mi_clean.is_empty() {
            args.push_str(&format!(" -i 0x{mi_clean}"));
        }
        let ps_cmd = format!(
            "$p = Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -Wait -PassThru -WindowStyle Hidden; if ($null -eq $p) {{ exit 99 }} else {{ exit $p.ExitCode }}",
            wdi.display(),
            args.replace('\'', "''")
        );
        let out = hidden_cmd("powershell")
            .args(["-NoProfile", "-Command", &ps_cmd])
            .output()
            .map_err(|e| format!("Could not launch native driver installer: {e}"))?;
        let code = out.status.code().unwrap_or(-1);
        if code == 0 {
            Ok(0)
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() {
                format!("Driver install cancelled or failed (code {code}).")
            } else {
                err
            })
        }
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));

    match res {
        Ok(_) => {
            st.log(format!("Native WinUSB driver installed for {vid_out}:{pid_out}!"), "info");
            Json(json!({ "ok": true, "vid": vid_out, "pid": pid_out }))
        }
        Err(e) => {
            st.log(format!("Native WinUSB install failed ({vid_out}:{pid_out}): {e}"), "error");
            Json(json!({ "ok": false, "error": e }))
        }
    }
}

async fn api_drivers_zadig(State(st): State<Arc<AppState>>) -> Json<Value> {
    st.log("Preparing bundled Zadig WinUSB driver helper…", "info");
    let bundled = st.base_dir.join("tools").join("zadig-2.9.exe");
    let res = tokio::task::spawn_blocking(move || {
        // 1. Prefer the bundled offline copy in tools\zadig-2.9.exe (instant, no download)
        let exe_path = if bundled.is_file()
            && fs::metadata(&bundled).map(|m| m.len()).unwrap_or(0) > 1_000_000
        {
            bundled
        } else {
            let local =
                std::env::var("LOCALAPPDATA").map_err(|_| "LOCALAPPDATA missing".to_string())?;
            let dest_dir = PathBuf::from(local).join("GhostifyCast").join("tools");
            let _ = fs::create_dir_all(&dest_dir);
            let p = dest_dir.join("zadig-2.9.exe");
            let need_dl = !p.is_file()
                || fs::metadata(&p).map(|m| m.len()).unwrap_or(0) < 1_000_000;
            if need_dl {
                let url = "https://github.com/pbatard/libwdi/releases/download/v1.5.1/zadig-2.9.exe";
                let curl_ok = hidden_cmd("curl.exe")
                    .args([
                        "-L",
                        "--fail",
                        "--retry",
                        "2",
                        "--connect-timeout",
                        "15",
                        "-o",
                        &p.to_string_lossy(),
                        url,
                    ])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
                    && fs::metadata(&p).map(|m| m.len()).unwrap_or(0) > 1_000_000;
                if !curl_ok {
                    let ps_dl = format!(
                        "$ErrorActionPreference='Stop'; [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; Invoke-WebRequest -Uri '{url}' -OutFile '{}' -UseBasicParsing",
                        p.display()
                    );
                    let out = hidden_cmd("powershell")
                        .args(["-NoProfile", "-Command", &ps_dl])
                        .output()
                        .map_err(|e| format!("Download failed: {e}"))?;
                    if !out.status.success() {
                        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
                    }
                }
            }
            p
        };
        // Launch Zadig via ShellExecute (PowerShell Start-Process -Verb RunAs) so UAC prompt shows cleanly
        let ps_run = format!(
            "Start-Process -FilePath '{}' -Verb RunAs",
            exe_path.display()
        );
        hidden_cmd("powershell")
            .args(["-NoProfile", "-Command", &ps_run])
            .spawn()
            .map_err(|e| format!("Could not launch Zadig: {e}"))?;
        Ok::<String, String>(exe_path.to_string_lossy().to_string())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));

    match res {
        Ok(p) => {
            st.log(format!("Launched Zadig WinUSB helper: {p}"), "info");
            Json(json!({ "ok": true, "path": p }))
        }
        Err(e) => {
            st.log(format!("Zadig launch failed: {e}"), "error");
            Json(json!({ "ok": false, "error": e }))
        }
    }
}

async fn api_ffmpeg_status() -> Json<Value> {
    let (ok, path) = tokio::task::spawn_blocking(crate::recorder::ffmpeg_status)
        .await
        .unwrap_or((false, String::new()));
    Json(json!({ "ok": ok, "installed": ok, "path": path }))
}

async fn api_ffmpeg_install(State(st): State<Arc<AppState>>) -> Json<Value> {
    st.log("Downloading & installing FFmpeg to %LOCALAPPDATA%\\GhostifyCast\\tools\\ffmpeg…", "info");
    let res = tokio::task::spawn_blocking(|| {
        let local = std::env::var("LOCALAPPDATA").map_err(|_| "LOCALAPPDATA missing".to_string())?;
        let dest = PathBuf::from(local).join("GhostifyCast").join("tools").join("ffmpeg");
        let _ = fs::create_dir_all(&dest);
        let zip_path = std::env::temp_dir().join("ghostifycast-ffmpeg.zip");
        let ext_dir = std::env::temp_dir().join("gc-ffmpeg-ext");
        let _ = fs::remove_file(&zip_path);
        let _ = fs::remove_dir_all(&ext_dir);
        let _ = fs::create_dir_all(&ext_dir);
        let url = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";

        // 1. Download using fast built-in curl.exe (Windows 10/11), fallback to PowerShell
        let curl_ok = hidden_cmd("curl.exe")
            .args([
                "-L",
                "--fail",
                "--retry",
                "2",
                "--connect-timeout",
                "15",
                "-o",
                &zip_path.to_string_lossy(),
                url,
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
            && fs::metadata(&zip_path).map(|m| m.len()).unwrap_or(0) > 10_000_000;

        if !curl_ok {
            let ps_dl = format!(
                "$ErrorActionPreference='Stop'; [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; Invoke-WebRequest -Uri '{url}' -OutFile '{}' -UseBasicParsing",
                zip_path.display()
            );
            let out = hidden_cmd("powershell")
                .args(["-NoProfile", "-Command", &ps_dl])
                .output()
                .map_err(|e| format!("Download failed: {e}"))?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
        }

        // 2. Extract using fast built-in tar.exe (Windows 10/11), fallback to Expand-Archive
        let tar_ok = hidden_cmd("tar.exe")
            .args([
                "-xf",
                &zip_path.to_string_lossy(),
                "-C",
                &ext_dir.to_string_lossy(),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        if !tar_ok {
            let ps_ex = format!(
                "$ErrorActionPreference='Stop'; Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                zip_path.display(),
                ext_dir.display()
            );
            let out = hidden_cmd("powershell")
                .args(["-NoProfile", "-Command", &ps_ex])
                .output()
                .map_err(|e| format!("Extract failed: {e}"))?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
        }

        // 3. Locate & copy ffmpeg.exe + ffprobe.exe
        let ps_cp = format!(
            "$ErrorActionPreference='Stop'; \
             $ff = Get-ChildItem '{}' -Recurse -Filter 'ffmpeg.exe' | Select-Object -First 1; \
             $fp = Get-ChildItem '{}' -Recurse -Filter 'ffprobe.exe' | Select-Object -First 1; \
             if (-not $ff) {{ throw 'ffmpeg.exe not found in downloaded archive' }}; \
             Copy-Item $ff.FullName '{}' -Force; \
             if ($fp) {{ Copy-Item $fp.FullName '{}' -Force }}",
            ext_dir.display(),
            ext_dir.display(),
            dest.join("ffmpeg.exe").display(),
            dest.join("ffprobe.exe").display(),
        );
        let cp_out = hidden_cmd("powershell")
            .args(["-NoProfile", "-Command", &ps_cp])
            .output()
            .map_err(|e| format!("Copy failed: {e}"))?;
        let _ = fs::remove_dir_all(&ext_dir);
        let _ = fs::remove_file(&zip_path);
        if !cp_out.status.success() {
            return Err(String::from_utf8_lossy(&cp_out.stderr).trim().to_string());
        }

        // 4. Verify installed binary actually runs
        let ff_exe = dest.join("ffmpeg.exe");
        let ver_ok = hidden_cmd(&ff_exe)
            .arg("-version")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ver_ok {
            return Err("Downloaded ffmpeg.exe failed to run (-version check)".to_string());
        }
        Ok::<String, String>(ff_exe.to_string_lossy().to_string())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));

    match res {
        Ok(p) => {
            st.log(format!("FFmpeg installed successfully: {p}"), "info");
            Json(json!({ "ok": true, "installed": true, "path": p }))
        }
        Err(e) => {
            st.log(format!("FFmpeg install failed: {e}"), "error");
            Json(json!({ "ok": false, "installed": false, "error": e }))
        }
    }
}

async fn api_logs_get(State(st): State<Arc<AppState>>) -> Json<Value> {
    let entries: Vec<LogEntry> = st.logs.lock().unwrap().clone();
    let p = log_file_path();
    let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    Json(json!({
        "ok": true,
        "path": p.to_string_lossy(),
        "file_size": size,
        "logs": entries,
    }))
}

async fn api_logs_clear(State(st): State<Arc<AppState>>) -> Json<Value> {
    st.logs.lock().unwrap().clear();
    let p = log_file_path();
    let _ = fs::write(&p, "");
    st.log("Logs cleared by user.", "info");
    Json(json!({ "ok": true }))
}

async fn api_logs_perf_post(
    State(st): State<Arc<AppState>>,
    Json(payload): Json<Value>,
) -> Json<Value> {
    let cast = st.cast.lock().unwrap().clone();
    let max_gap = {
        let mut m = st.metrics.lock().unwrap();
        let g = (m.max_frame_gap_ms * 10.0).round() / 10.0;
        m.max_frame_gap_ms = 0.0;
        g
    };
    let sample = json!({
        "time": Local::now().format("%H:%M:%S").to_string(),
        "mode": cast.mode,
        "streaming": cast.streaming,
        "video": {
            "fps": cast.fps,
            "stream_latency_ms": cast.latency_ms,
            "max_frame_gap_ms": max_gap,
            "width": cast.width,
            "height": cast.height,
            "decode_queue_size": payload.get("decode_queue_size").and_then(|v| v.as_i64()).unwrap_or(0),
            "dropped_frames": payload.get("dropped_frames").and_then(|v| v.as_i64()).unwrap_or(0),
            "vcam_running": st.vcam.is_running(),
        },
        "audio": {
            "latency_mode": payload.get("audio_latency_mode").and_then(|v| v.as_str()).unwrap_or("auto"),
            "buffer_ms": payload.get("audio_buffer_ms").and_then(|v| v.as_f64()).unwrap_or(0.0),
            "base_latency_ms": payload.get("audio_base_latency_ms").and_then(|v| v.as_f64()).unwrap_or(0.0),
            "output_latency_ms": payload.get("audio_output_latency_ms").and_then(|v| v.as_f64()).unwrap_or(0.0),
            "underruns": payload.get("audio_underruns").and_then(|v| v.as_i64()).unwrap_or(0),
            "resets": payload.get("audio_resets").and_then(|v| v.as_i64()).unwrap_or(0),
            "muted": payload.get("audio_muted").and_then(|v| v.as_bool()).unwrap_or(false),
            "deafened": payload.get("audio_deafened").and_then(|v| v.as_bool()).unwrap_or(false),
        },
        "app": {
            "cpu_pct": cast.app_cpu_pct,
            "ram_mb": cast.app_ram_mb,
            "recording": cast.recording,
        }
    });

    let aud_buf = sample["audio"]["buffer_ms"].as_f64().unwrap_or(0.0);
    let dec_q = sample["video"]["decode_queue_size"].as_i64().unwrap_or(0);
    let und = sample["audio"]["underruns"].as_i64().unwrap_or(0);
    let rst = sample["audio"]["resets"].as_i64().unwrap_or(0);
    let drp = sample["video"]["dropped_frames"].as_i64().unwrap_or(0);
    let is_spike = aud_buf > 80.0 || dec_q > 4 || max_gap > 50.0;
    {
        let mut arr = st.perf_samples.lock().unwrap();
        arr.push(sample);
        let count = arr.len();
        if count > 120 {
            arr.drain(0..count - 120);
        }
        if is_spike || count % 3 == 0 {
            st.log(
                format!(
                    "PERF [{}] fps={:.1} screen_lat={}ms max_gap={:.1}ms dec_q={} drops={} | audio_buf={:.1}ms underruns={} resets={} | app_cpu={:.1}% app_ram={:.1}MB",
                    cast.mode.as_deref().unwrap_or("idle"),
                    cast.fps,
                    cast.latency_ms,
                    max_gap,
                    dec_q,
                    drp,
                    aud_buf,
                    und,
                    rst,
                    cast.app_cpu_pct,
                    cast.app_ram_mb
                ),
                if is_spike { "warn" } else { "info" },
            );
        }
    }
    Json(json!({ "ok": true }))
}

async fn api_logs_export(State(st): State<Arc<AppState>>) -> Json<Value> {
    let ts = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let stage = std::env::temp_dir().join(format!("ghostifycast-logs-{ts}"));
    let _ = fs::remove_dir_all(&stage);
    if let Err(e) = fs::create_dir_all(&stage) {
        return Json(json!({ "ok": false, "error": e.to_string() }));
    }

    // 1. Copy full disk log (plus in-memory snapshot)
    let log_src = log_file_path();
    if log_src.is_file() {
        let _ = fs::copy(&log_src, stage.join("ghostifycast.log"));
    } else {
        let mem: Vec<String> = st
            .logs
            .lock()
            .unwrap()
            .iter()
            .map(|l| format!("[{}] [{}] {}", l.time, l.level.to_uppercase(), l.message))
            .collect();
        let _ = fs::write(stage.join("ghostifycast.log"), mem.join("\n"));
    }

    // 2. Write system_info.json
    let (ff_ok, ff_path) = crate::recorder::ffmpeg_status();
    let cast = st.cast.lock().unwrap().clone();
    let sys_info = json!({
        "app_version": APP_VERSION,
        "exported_at": Local::now().to_rfc3339(),
        "hardware": st.hw_caps,
        "ffmpeg": { "ok": ff_ok, "path": ff_path },
        "virtual_cam_running": st.vcam.is_running(),
        "virtual_cam_device": vcam_registered_name(),
        "cast_state": cast,
    });
    let _ = fs::write(
        stage.join("system_info.json"),
        serde_json::to_string_pretty(&sys_info).unwrap_or_default(),
    );

    // 3. Write usb_devices.json (libusb + Windows PnP)
    let usb_list = tokio::task::spawn_blocking(crate::usb_aoa::list_usb_devices)
        .await
        .unwrap_or_default();
    let pnp_list = tokio::task::spawn_blocking(scan_pnp_android_devices)
        .await
        .unwrap_or_default();
    let usb_dump = json!({ "libusb": usb_list, "windows_pnp": pnp_list });
    let _ = fs::write(
        stage.join("usb_devices.json"),
        serde_json::to_string_pretty(&usb_dump).unwrap_or_default(),
    );

    // 4. Write settings snapshot
    let settings = st.settings.lock().await.clone();
    let _ = fs::write(
        stage.join("settings.json"),
        serde_json::to_string_pretty(&settings).unwrap_or_default(),
    );

    // 5. Write app-only audio & screen delay performance_metrics.json
    let samples = st.perf_samples.lock().unwrap().clone();
    let (mut sum_aud, mut max_aud, mut sum_gap, mut max_gap) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut n_aud = 0usize;
    for s in &samples {
        let ab = s["audio"]["buffer_ms"].as_f64().unwrap_or(0.0);
        let gp = s["video"]["max_frame_gap_ms"].as_f64().unwrap_or(0.0);
        if ab > 0.0 {
            sum_aud += ab;
            n_aud += 1;
            if ab > max_aud { max_aud = ab; }
        }
        sum_gap += gp;
        if gp > max_gap { max_gap = gp; }
    }
    let last = samples.last();
    let perf_dump = json!({
        "app_version": APP_VERSION,
        "sample_count": samples.len(),
        "summary": {
            "avg_audio_buffer_ms": if n_aud > 0 { ((sum_aud / n_aud as f64) * 10.0).round() / 10.0 } else { 0.0 },
            "max_audio_buffer_ms": (max_aud * 10.0).round() / 10.0,
            "avg_screen_gap_ms": if !samples.is_empty() { ((sum_gap / samples.len() as f64) * 10.0).round() / 10.0 } else { 0.0 },
            "max_screen_gap_ms": (max_gap * 10.0).round() / 10.0,
            "last_audio_underruns": last.and_then(|v| v["audio"]["underruns"].as_i64()).unwrap_or(0),
            "last_audio_resets": last.and_then(|v| v["audio"]["resets"].as_i64()).unwrap_or(0),
            "last_video_drops": last.and_then(|v| v["video"]["dropped_frames"].as_i64()).unwrap_or(0),
            "app_cpu_pct": cast.app_cpu_pct,
            "app_ram_mb": cast.app_ram_mb,
            "virtual_cam_running": st.vcam.is_running(),
        },
        "samples": samples,
    });
    let _ = fs::write(
        stage.join("performance_metrics.json"),
        serde_json::to_string_pretty(&perf_dump).unwrap_or_default(),
    );

    // 5. Compress into user's Downloads folder
    let zip_name = format!("GhostifyCast-Logs-{ts}.zip");
    let zip_path = downloads_dir_path().join(&zip_name);
    let _ = fs::remove_file(&zip_path);
    let ps_cmd = format!(
        "Compress-Archive -Path '{}' -DestinationPath '{}' -Force",
        stage.join("*").display(),
        zip_path.display()
    );
    let out = hidden_cmd("powershell")
        .args(["-NoProfile", "-Command", &ps_cmd])
        .output();
    let _ = fs::remove_dir_all(&stage);

    match out {
        Ok(o) if o.status.success() && zip_path.is_file() => {
            let p_str = zip_path.to_string_lossy().to_string();
            st.log(format!("Logs exported to {p_str}"), "info");
            // Reveal ZIP in Explorer so user can attach/send it immediately
            let _ = Command::new("explorer").args(["/select,", &p_str]).spawn();
            Json(json!({ "ok": true, "file": zip_name, "path": p_str }))
        }
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            st.log(format!("Log export failed: {err}"), "error");
            Json(json!({ "ok": false, "error": err }))
        }
        Err(e) => {
            st.log(format!("Log export failed: {e}"), "error");
            Json(json!({ "ok": false, "error": e.to_string() }))
        }
    }
}

async fn api_adb_devices(State(st): State<Arc<AppState>>) -> Json<Value> {
    let (scrcpy_p, adb_p) = scrcpy_paths(&st.base_dir);
    let mut devices = Vec::new();
    if let Some(adb) = &adb_p {
        if let Ok(out) = hidden_cmd(adb).arg("devices").output() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines().skip(1) {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 2 {
                    devices.push(json!({
                        "serial": parts[0],
                        "model": parts[0],
                        "state": parts[1],
                        "transport": if parts[0].contains(':') { "wifi" } else { "usb" },
                        "ready": parts[1] == "device",
                        "casting": false
                    }));
                }
            }
        }
    }
    Json(json!({ "devices": devices, "scrcpy_available": scrcpy_p.is_some(), "adb_available": adb_p.is_some() }))
}

async fn api_scrcpy_start(State(st): State<Arc<AppState>>, Json(body): Json<Value>) -> Json<Value> {
    let serial = body.get("serial").and_then(|v| v.as_str()).unwrap_or("");
    let (Some(scrcpy), _) = scrcpy_paths(&st.base_dir) else {
        return Json(json!({ "ok": false, "error": "scrcpy.exe not found in tools/scrcpy/" }));
    };
    let mut cmd = hidden_cmd(scrcpy);
    if !serial.is_empty() {
        cmd.args(["-s", serial]);
    }
    cmd.args(["--stay-awake", "--window-title", &format!("GhostifyCast — {serial}")]);
    match cmd.spawn() {
        Ok(c) => Json(json!({ "ok": true, "pid": c.id() })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

async fn api_ok() -> Json<Value> {
    Json(json!({ "ok": true }))
}

async fn serve_capture(
    State(st): State<Arc<AppState>>,
    AxumPath(name): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    let safe = Path::new(&name).file_name().unwrap_or_default();
    let fp = st.captures_dir.join(safe);
    match fs::read(&fp) {
        Ok(bytes) => {
            let ct = if name.ends_with(".png") {
                "image/png"
            } else if name.ends_with(".mp4") {
                "video/mp4"
            } else if name.ends_with(".mkv") {
                "video/x-matroska"
            } else {
                "image/jpeg"
            };
            let total = bytes.len();
            if let Some(range_hdr) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
                if let Some(spec) = range_hdr.strip_prefix("bytes=") {
                    let parts: Vec<&str> = spec.split('-').collect();
                    let start = parts.first().and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
                    let end = parts
                        .get(1)
                        .and_then(|s| if s.is_empty() { None } else { s.parse::<usize>().ok() })
                        .unwrap_or(total.saturating_sub(1))
                        .min(total.saturating_sub(1));
                    if start <= end && start < total {
                        let slice = bytes[start..=end].to_vec();
                        let cr = format!("bytes {start}-{end}/{total}");
                        return (
                            StatusCode::PARTIAL_CONTENT,
                            [
                                (header::CONTENT_TYPE, ct.to_string()),
                                (header::ACCEPT_RANGES, "bytes".to_string()),
                                (header::CONTENT_RANGE, cr),
                            ],
                            slice,
                        )
                            .into_response();
                    }
                }
            }
            (
                [
                    (header::CONTENT_TYPE, ct.to_string()),
                    (header::ACCEPT_RANGES, "bytes".to_string()),
                ],
                bytes,
            )
                .into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "Not found").into_response(),
    }
}

// ---- LAN APK Update Server (0.0.0.0:53543) ----

async fn upd_landing(State(st): State<Arc<AppState>>) -> Response {
    match st.find_latest_apk() {
        Some((p, _, vname)) => {
            let kb = fs::metadata(&p).map(|m| m.len() / 1024).unwrap_or(0);
            Html(format!(
                "<html><body style='font-family:sans-serif;text-align:center;padding:48px;background:#eef3fb;color:#0f172a'>\
                 <h2>GhostifyCast v{vname}</h2>\
                 <p><a href='/apk/download' style='display:inline-block;padding:14px 28px;background:#2563eb;color:#fff;border-radius:99px;text-decoration:none;font-weight:bold'>Download APK ({kb} KB)</a></p>\
                 </body></html>"
            ))
            .into_response()
        }
        None => (StatusCode::NOT_FOUND, "No APK found").into_response(),
    }
}

async fn upd_latest(State(st): State<Arc<AppState>>) -> Response {
    match st.find_latest_apk() {
        Some((p, vcode, vname)) => {
            let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            Json(json!({
                "versionCode": vcode,
                "versionName": vname,
                "downloadUrl": "/apk/download",
                "size": size,
                "notes": "Served natively from GhostifyCast Rust server."
            }))
            .into_response()
        }
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": "No APK found" }))).into_response(),
    }
}

async fn upd_download(State(st): State<Arc<AppState>>) -> Response {
    match st.find_latest_apk() {
        Some((p, _, _)) => match fs::read(&p) {
            Ok(bytes) => {
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                (
                    [
                        (header::CONTENT_TYPE, "application/vnd.android.package-archive".to_string()),
                        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
                    ],
                    bytes,
                )
                    .into_response()
            }
            Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Read error").into_response(),
        },
        None => (StatusCode::NOT_FOUND, "No APK found").into_response(),
    }
}

fn open_app_window(url: &str) {
    #[cfg(windows)]
    {
        let edge_paths = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ];
        for ep in edge_paths {
            if Path::new(ep).is_file() {
                if Command::new(ep)
                    .args([&format!("--app={url}"), "--window-size=1200,780"])
                    .spawn()
                    .is_ok()
                {
                    return;
                }
            }
        }
        let _ = hidden_cmd("cmd").args(["/C", "start", "", url]).spawn();
    }
}

#[tokio::main]
async fn main() {
    let (base_dir, project_root) = locate_base_dir();
    let ui_dir = base_dir.join("ui");
    let captures_dir = base_dir.join("captures");
    let _ = fs::create_dir_all(&captures_dir);
    let settings_path = base_dir.join("settings.json");

    let mut settings = default_settings();
    if let Ok(text) = fs::read_to_string(&settings_path) {
        if let Ok(Value::Object(loaded)) = serde_json::from_str::<Value>(&text) {
            if let Some(dst) = settings.as_object_mut() {
                for (k, v) in loaded {
                    dst.insert(k, v);
                }
            }
        }
    }

    let sa = settings.get("stay_awake").and_then(|v| v.as_bool()).unwrap_or(true);
    let wifi_cfg = Arc::new(Mutex::new(WifiConfig {
        width: settings.get("resolution").and_then(|v| v.as_i64()).unwrap_or(1920) as i32,
        height: 1080,
        dpi: 320,
        fps: settings.get("fps").and_then(|v| v.as_i64()).unwrap_or(60) as i32,
        bitrate: settings.get("bitrate_mbps").and_then(|v| v.as_i64()).unwrap_or(10) as i32 * 1_000_000,
        enable_audio: settings.get("enable_audio").and_then(|v| v.as_bool()).unwrap_or(true),
        stay_awake: sa,
    }));
    apply_windows_stay_awake(sa);

    let (ws_text_tx, _) = broadcast::channel::<String>(128);
    let (ws_bin_tx, _) = broadcast::channel::<Bytes>(512);

    let state = Arc::new(AppState {
        base_dir: base_dir.clone(),
        project_root,
        ui_dir: ui_dir.clone(),
        captures_dir,
        settings_path,
        settings: Mutex::new(settings),
        cast: std::sync::Mutex::new(CastState::default()),
        metrics: std::sync::Mutex::new(Metrics {
            fps_counter: 0,
            fps_window_start: Instant::now(),
            last_frame_ts: None,
            max_frame_gap_ms: 0.0,
        }),
        logs: std::sync::Mutex::new(Vec::new()),
        perf_samples: std::sync::Mutex::new(Vec::new()),
        aoa: Mutex::new(UsbAoaManager::new()),
        wifi_hub: Arc::new(WifiHub::default()),
        wifi_cfg: wifi_cfg.clone(),
        recorder: Arc::new(Recorder::new()),
        vcam: Arc::new(VirtualCam::new()),
        ws_text_tx,
        ws_bin_tx,
        ws_clients: std::sync::atomic::AtomicUsize::new(0),
        deafened_by_app: std::sync::atomic::AtomicBool::new(false),
        headless: std::env::args().any(|a| a == "--headless"),
        pending_update: std::sync::Mutex::new(None),
        http_port: DEFAULT_HTTP_PORT,
        hw_caps: detect_system_capabilities(),
    });
    state.aoa.lock().await.set_stay_awake(sa);
    if let Some(gpu_name) = state.hw_caps.get("gpu").and_then(|v| v.as_str()) {
        state.recorder.set_gpu_hint(gpu_name);
    }

    // Spawn UDP discovery & Wi-Fi TCP stream server
    tokio::spawn(run_udp_discovery());
    let st_wifi = state.clone();
    tokio::spawn(run_tcp_server(
        state.wifi_hub.clone(),
        wifi_cfg,
        Arc::new(move |evt| st_wifi.handle_event(evt, "wifi_apk")),
    ));

    // Spawn GhostifyCast app + Windows CPU / RAM telemetry sampler (every 2s, zero overhead)
    let st_sys = state.clone();
    tokio::spawn(async move {
        #[cfg(windows)]
        let mut prev_cpu = read_sys_cpu_times();
        #[cfg(windows)]
        let mut prev_app_cpu = read_app_cpu_total();
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            #[cfg(windows)]
            {
                let cur = read_sys_cpu_times();
                let cur_app = read_app_cpu_total();
                let idle_d = cur.idle.saturating_sub(prev_cpu.idle);
                let total_d = cur
                    .kernel
                    .saturating_sub(prev_cpu.kernel)
                    .saturating_add(cur.user.saturating_sub(prev_cpu.user));
                let app_d = cur_app.saturating_sub(prev_app_cpu);
                prev_cpu = cur;
                prev_app_cpu = cur_app;
                let cpu_pct = if total_d > 0 {
                    (((total_d.saturating_sub(idle_d)) as f64 / total_d as f64) * 1000.0).round() / 10.0
                } else {
                    0.0
                };
                let app_cpu_pct = if total_d > 0 {
                    ((app_d as f64 / total_d as f64) * 1000.0).round() / 10.0
                } else {
                    0.0
                };
                let (ram_pct, ram_used_gb, ram_total_gb) = read_sys_mem();
                let app_ram_mb = read_app_ram_mb();
                {
                    let mut s = st_sys.cast.lock().unwrap();
                    s.cpu_pct = cpu_pct;
                    s.app_cpu_pct = app_cpu_pct;
                    s.ram_pct = ram_pct;
                    s.ram_used_gb = ram_used_gb;
                    s.ram_total_gb = ram_total_gb;
                    s.app_ram_mb = app_ram_mb;
                }
                st_sys.broadcast_state("telemetry");
            }
        }
    });

    // Spawn silent background auto-update checker
    let st_upd = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(8)).await;
        loop {
            let url = {
                let s = st_upd.settings.lock().await;
                s.get("update_manifest_url")
                    .and_then(|v| v.as_str())
                    .filter(|u| !u.trim().is_empty())
                    .unwrap_or(DEFAULT_UPDATE_MANIFEST_URL)
                    .trim()
                    .to_string()
            };
            if url.starts_with("https://") || url.starts_with("http://") {
                if let Ok(res) = fetch_update_manifest(&url).await {
                    if res.get("update_available").and_then(|b| b.as_bool()).unwrap_or(false) {
                        *st_upd.pending_update.lock().unwrap() = Some(res.clone());
                        let _ = st_upd
                            .ws_text_tx
                            .send(json!({ "type": "app_update_available", "update": res }).to_string());
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    });

    // Spawn read-only LAN APK update server on 0.0.0.0:53543
    let upd_app = Router::new()
        .route("/", get(upd_landing))
        .route("/apk/latest", get(upd_latest))
        .route("/apk/download", get(upd_download))
        .with_state(state.clone());
    tokio::spawn(async move {
        if let Ok(listener) = tokio::net::TcpListener::bind(format!("0.0.0.0:{UPDATE_PORT}")).await {
            let _ = axum::serve(listener, upd_app).await;
        }
    });

    let app = Router::new()
        .route("/", get(serve_index))
        .route("/ws", get(ws_handler))
        .route("/api/state", get(api_state))
        .route("/api/settings", post(api_settings))
        .route("/api/stay_awake", post(api_stay_awake))
        .route("/api/aoa/start", post(api_aoa_start))
        .route("/api/aoa/stop", post(api_aoa_stop))
        .route("/api/wifi/prompt", post(api_wifi_prompt))
        .route("/api/stream/screenshot", post(api_screenshot))
        .route("/api/stream/record", post(api_record))
        .route("/api/stream/selftest", post(api_ok))
        .route("/api/captures", get(api_captures))
        .route("/api/captures/delete", post(api_capture_delete))
        .route("/api/captures/clipboard", post(api_capture_clipboard))
        .route("/api/captures/share", post(api_capture_share))
        .route("/api/captures/properties", get(api_capture_properties))
        .route("/api/setup/status", get(api_setup_status))
        .route("/api/app/update/check", get(api_app_update_check))
        .route("/api/app/update/open", post(api_app_update_open))
        .route("/api/app/update/install", post(api_app_update_install))
        .route("/api/open_folder", post(api_open_folder))
        .route("/api/vcam/status", get(api_vcam_status))
        .route("/api/vcam/start", post(api_vcam_start))
        .route("/api/vcam/stop", post(api_vcam_stop))
        .route("/api/vcam/config", post(api_vcam_config))
        .route("/api/vcam/resync", post(api_vcam_resync))
        .route("/api/vcam/install", post(api_vcam_install))
        .route("/api/drivers", get(api_drivers))
        .route("/api/audio/deafen", get(api_audio_deafen_get).post(api_audio_deafen_post))
        .route("/api/drivers/auto-install", post(api_drivers_auto_install))
        .route("/api/drivers/zadig", post(api_drivers_zadig))
        .route("/api/ffmpeg/status", get(api_ffmpeg_status))
        .route("/api/ffmpeg/install", post(api_ffmpeg_install))
        .route("/api/logs", get(api_logs_get))
        .route("/api/logs/clear", post(api_logs_clear))
        .route("/api/logs/export", post(api_logs_export))
        .route("/api/logs/perf", post(api_logs_perf_post))
        .route("/api/adb/devices", get(api_adb_devices))
        .route("/api/scrcpy/start", post(api_scrcpy_start))
        .route("/api/scrcpy/stop", post(api_ok))
        .route("/captures/:name", get(serve_capture))
        .nest_service("/ui", ServeDir::new(ui_dir))
        .layer(DefaultBodyLimit::max(32 * 1024 * 1024))
        .with_state(state.clone());

    let addr: SocketAddr = format!("127.0.0.1:{DEFAULT_HTTP_PORT}").parse().unwrap();
    let url = format!("http://127.0.0.1:{DEFAULT_HTTP_PORT}/");
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(_) => {
            // Single-instance: GhostifyCast is already running on 53542 — just open/focus the UI window cleanly!
            if !std::env::args().any(|a| a == "--headless") {
                open_app_window(&url);
            }
            return;
        }
    };
    println!("GhostifyCast Rust v{APP_VERSION} running at {url}");
    let (ff_ok, ff_path) = crate::recorder::ffmpeg_status();
    state.log(
        format!(
            "GhostifyCast Rust v{APP_VERSION} ready on {url} | ffmpeg={}",
            if ff_ok { ff_path.as_str() } else { "MISSING (install in Settings)" }
        ),
        if ff_ok { "info" } else { "error" },
    );

    if !std::env::args().any(|a| a == "--headless") {
        open_app_window(&url);
    }

    let _ = axum::serve(listener, app).await;
    apply_windows_stay_awake(false);
}
