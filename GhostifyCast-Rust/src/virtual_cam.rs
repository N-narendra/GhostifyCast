//! Native Rust Virtual Camera pipeline for GhostifyCast.
//!
//! Decodes live Annex-B H.264 chunks through a hidden low-latency `ffmpeg` pipe
//! into raw RGBA frames and writes directly into the `GhostifyCast Virtual Camera`
//! (UnityCapture DirectShow filter) Windows shared-memory ring — zero Python required.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::split_annexb_nals;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct VCamConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub backend: String,
    pub fit: String,    // "fit" | "fill" | "stretch"
    pub aspect: String, // "auto" | "16:9" | "16:10" | "20:9" | "9:16" | "9:20" | "4:3"
    pub bg_mode: String, // "black" | "blur" | "green" | "navy"
    pub zoom: u32,      // 50..200
    pub crop_top: u32,
    pub crop_bottom: u32,
    pub crop_left: u32,
    pub crop_right: u32,
    pub mirror_h: bool,
    pub flip_v: bool,
    pub rotation: u32, // 0 | 90 | 180 | 270
    pub paused: bool,
    pub brightness: i32, // -100..100
    pub contrast: f32,   // 0.5..2.0
}

impl Default for VCamConfig {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            fps: 30,
            backend: "auto".to_string(),
            fit: "fit".to_string(),
            aspect: "auto".to_string(),
            bg_mode: "black".to_string(),
            zoom: 100,
            crop_top: 0,
            crop_bottom: 0,
            crop_left: 0,
            crop_right: 0,
            mirror_h: false,
            flip_v: false,
            rotation: 0,
            paused: false,
            brightness: 0,
            contrast: 1.0,
        }
    }
}

impl VCamConfig {
    pub fn patch(&mut self, v: &Value) {
        if let Some(x) = v.get("width").and_then(|v| v.as_u64()) {
            self.width = (x as u32).clamp(320, 3840) & !1;
        }
        if let Some(x) = v.get("height").and_then(|v| v.as_u64()) {
            self.height = (x as u32).clamp(240, 2160) & !1;
        }
        if let Some(x) = v.get("fps").and_then(|v| v.as_u64()) {
            self.fps = (x as u32).clamp(15, 60);
        }
        if let Some(x) = v.get("backend").and_then(|v| v.as_str()) {
            self.backend = x.to_string();
        }
        if let Some(x) = v.get("fit").and_then(|v| v.as_str()) {
            self.fit = x.to_string();
        }
        if let Some(x) = v.get("aspect").and_then(|v| v.as_str()) {
            self.aspect = x.to_string();
        }
        if let Some(x) = v.get("bg_mode").and_then(|v| v.as_str()) {
            self.bg_mode = x.to_string();
        }
        if let Some(x) = v.get("zoom").and_then(|v| v.as_u64()) {
            self.zoom = (x as u32).clamp(50, 200);
        }
        if let Some(x) = v.get("crop_top").and_then(|v| v.as_u64()) {
            self.crop_top = (x as u32).min(40);
        }
        if let Some(x) = v.get("crop_bottom").and_then(|v| v.as_u64()) {
            self.crop_bottom = (x as u32).min(40);
        }
        if let Some(x) = v.get("crop_left").and_then(|v| v.as_u64()) {
            self.crop_left = (x as u32).min(40);
        }
        if let Some(x) = v.get("crop_right").and_then(|v| v.as_u64()) {
            self.crop_right = (x as u32).min(40);
        }
        if let Some(x) = v.get("mirror_h").and_then(|v| v.as_bool()) {
            self.mirror_h = x;
        }
        if let Some(x) = v.get("flip_v").and_then(|v| v.as_bool()) {
            self.flip_v = x;
        }
        if let Some(x) = v.get("rotation").and_then(|v| v.as_u64()) {
            self.rotation = match x {
                90 | 180 | 270 => x as u32,
                _ => 0,
            };
        }
        if let Some(x) = v.get("paused").and_then(|v| v.as_bool()) {
            self.paused = x;
        }
        if let Some(x) = v.get("brightness").and_then(|v| v.as_i64()) {
            self.brightness = (x as i32).clamp(-100, 100);
        }
        if let Some(x) = v.get("contrast").and_then(|v| v.as_f64()) {
            self.contrast = (x as f32).clamp(0.5, 2.0);
        }
    }
}

fn hidden_ffmpeg() -> Command {
    let mut cmd = Command::new(crate::recorder::find_ffmpeg_tool("ffmpeg"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn extract_sps(chunk: &[u8]) -> Option<Vec<u8>> {
    for nal in split_annexb_nals(chunk) {
        if (nal[0] & 0x1F) == 7 {
            return Some(nal.to_vec());
        }
    }
    None
}

fn build_filter_graph(cfg: &VCamConfig) -> String {
    let mut chain: Vec<String> = Vec::new();
    let w = cfg.width;
    let h = cfg.height;

    // 1. Crop percentages
    if cfg.crop_top > 0 || cfg.crop_bottom > 0 || cfg.crop_left > 0 || cfg.crop_right > 0 {
        let cw = (100 - cfg.crop_left - cfg.crop_right).max(20) as f32 / 100.0;
        let ch = (100 - cfg.crop_top - cfg.crop_bottom).max(20) as f32 / 100.0;
        let cx = cfg.crop_left as f32 / 100.0;
        let cy = cfg.crop_top as f32 / 100.0;
        chain.push(format!("crop=iw*{cw:.3}:ih*{ch:.3}:iw*{cx:.3}:ih*{cy:.3}"));
    }

    // 2. Rotation
    match cfg.rotation {
        90 => chain.push("transpose=1".to_string()),
        180 => chain.push("transpose=2,transpose=2".to_string()),
        270 => chain.push("transpose=2".to_string()),
        _ => {}
    }

    // 3. Mirror / Flip
    if cfg.mirror_h {
        chain.push("hflip".to_string());
    }
    if cfg.flip_v {
        chain.push("vflip".to_string());
    }

    // 4. Optional aspect override (unsquish stretched streams)
    let aspect_val: Option<f32> = match cfg.aspect.as_str() {
        "16:9" => Some(16.0 / 9.0),
        "16:10" => Some(16.0 / 10.0),
        "20:9" => Some(20.0 / 9.0),
        "9:16" => Some(9.0 / 16.0),
        "9:20" => Some(9.0 / 20.0),
        "4:3" => Some(4.0 / 3.0),
        _ => None,
    };
    if let Some(a) = aspect_val {
        chain.push(format!("scale=trunc(ih*{a:.4}/2)*2:ih"));
    }

    // 5. Fit / Fill / Stretch + Background fill
    let bg_color = match cfg.bg_mode.as_str() {
        "green" => "0x00FF00",
        "navy" => "0x0B1224",
        _ => "black",
    };
    match cfg.fit.as_str() {
        "stretch" => chain.push(format!("scale={w}:{h}:flags=fast_bilinear")),
        "fill" => {
            chain.push(format!(
                "scale={w}:{h}:force_original_aspect_ratio=increase:flags=fast_bilinear,crop={w}:{h}"
            ));
        }
        _ => {
            chain.push(format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease:flags=fast_bilinear,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color={bg_color}"
            ));
        }
    }

    // 6. Brightness / Contrast
    if cfg.brightness != 0 || (cfg.contrast - 1.0).abs() > 0.01 {
        let br = (cfg.brightness as f32 / 100.0).clamp(-1.0, 1.0);
        chain.push(format!("eq=brightness={br:.2}:contrast={:.2}", cfg.contrast));
    }

    // 7. UnityCapture expects bottom-up RGBA pixels (skip fps filter on raw H.264 pipe!)
    chain.push("setsar=1,vflip".to_string());
    chain.join(",")
}

#[cfg(windows)]
mod win_shm {
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    struct SharedMemHeader {
        max_size: u32,
        width: i32,
        height: i32,
        stride: i32,
        format: i32,      // 0 = FORMAT_UINT8 (RGBA8)
        resize_mode: i32, // 1 = LinearResize
        mirror_mode: i32, // 0 = Disabled
        timeout: i32,     // Timeout in ms (must be 32-byte header total!)
    }

    const INFINITE: u32 = 0xFFFF_FFFF;
    const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;
    const PAGE_READWRITE: u32 = 0x04;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(lp_attr: *const c_void, b_initial_owner: i32, lp_name: *const u16) -> *mut c_void;
        fn CreateEventW(lp_attr: *const c_void, b_manual: i32, b_initial: i32, lp_name: *const u16) -> *mut c_void;
        fn CreateFileMappingW(
            h_file: *mut c_void,
            lp_attr: *const c_void,
            fl_protect: u32,
            max_high: u32,
            max_low: u32,
            lp_name: *const u16,
        ) -> *mut c_void;
        fn MapViewOfFile(
            h_map: *mut c_void,
            desired_access: u32,
            off_high: u32,
            off_low: u32,
            bytes: usize,
        ) -> *mut c_void;
        fn UnmapViewOfFile(lp_base: *const c_void) -> i32;
        fn WaitForSingleObject(h_obj: *mut c_void, ms: u32) -> u32;
        fn ReleaseMutex(h_mutex: *mut c_void) -> i32;
        fn SetEvent(h_event: *mut c_void) -> i32;
        fn CloseHandle(h_obj: *mut c_void) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct UnityCaptureSender {
        mutex: *mut c_void,
        sent_event: *mut c_void,
        _want_event: *mut c_void,
        mapping: *mut c_void,
        view: *mut u8,
        cap_bytes: usize,
    }

    unsafe impl Send for UnityCaptureSender {}

    impl UnityCaptureSender {
        pub fn open(index: u32, max_frame_bytes: usize) -> Result<Self, String> {
            unsafe {
                // UnityCapture Device #1 (index 0) uses NO suffix: "UnityCapture_Data"
                // Only Device #2+ append the digit ("UnityCapture_Data1", etc.)
                let suffix = if index == 0 { String::new() } else { index.to_string() };
                let mut_name = wide(&format!("UnityCapture_Mutx{suffix}"));
                let want_name = wide(&format!("UnityCapture_Want{suffix}"));
                let sent_name = wide(&format!("UnityCapture_Sent{suffix}"));
                let data_name = wide(&format!("UnityCapture_Data{suffix}"));

                let mutex = CreateMutexW(ptr::null(), 0, mut_name.as_ptr());
                if mutex.is_null() {
                    return Err("CreateMutexW failed".to_string());
                }
                let want_event = CreateEventW(ptr::null(), 0, 0, want_name.as_ptr());
                let sent_event = CreateEventW(ptr::null(), 0, 0, sent_name.as_ptr());
                if sent_event.is_null() {
                    CloseHandle(mutex);
                    if !want_event.is_null() { CloseHandle(want_event); }
                    return Err("CreateEventW failed".to_string());
                }

                let header_sz = std::mem::size_of::<SharedMemHeader>();
                // Allocate at least 4K RGBA or requested size so OBS/Discord resizing never overflows
                let payload_sz = max_frame_bytes.max(1920 * 1080 * 4);
                let total = header_sz + payload_sz;
                let mapping = CreateFileMappingW(
                    INVALID_HANDLE_VALUE as *mut c_void,
                    ptr::null(),
                    PAGE_READWRITE,
                    ((total as u64) >> 32) as u32,
                    (total & 0xFFFF_FFFF) as u32,
                    data_name.as_ptr(),
                );
                if mapping.is_null() {
                    CloseHandle(sent_event);
                    if !want_event.is_null() { CloseHandle(want_event); }
                    CloseHandle(mutex);
                    return Err("CreateFileMappingW failed".to_string());
                }
                let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, total) as *mut u8;
                if view.is_null() {
                    CloseHandle(mapping);
                    CloseHandle(sent_event);
                    if !want_event.is_null() { CloseHandle(want_event); }
                    CloseHandle(mutex);
                    return Err("MapViewOfFile failed".to_string());
                }
                Ok(Self {
                    mutex,
                    sent_event,
                    _want_event: want_event,
                    mapping,
                    view,
                    cap_bytes: payload_sz,
                })
            }
        }

        pub fn send_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) {
            let header_sz = std::mem::size_of::<SharedMemHeader>();
            let need = (width * height * 4) as usize;
            if need > self.cap_bytes || rgba.len() < need {
                return;
            }
            unsafe {
                // Short 8ms mutex timeout so a slow receiver never stalls the 60 FPS reader loop
                if WaitForSingleObject(self.mutex, 8) != 0 {
                    return;
                }
                let hdr = SharedMemHeader {
                    max_size: self.cap_bytes as u32,
                    width: width as i32,
                    height: height as i32,
                    stride: width as i32,
                    format: 0,      // FORMAT_UINT8
                    resize_mode: 1, // LinearResize
                    mirror_mode: 0,
                    timeout: 1000,
                };
                ptr::write(self.view as *mut SharedMemHeader, hdr);
                ptr::copy_nonoverlapping(rgba.as_ptr(), self.view.add(header_sz), need);
                ReleaseMutex(self.mutex);
                SetEvent(self.sent_event);
            }
        }
    }

    impl Drop for UnityCaptureSender {
        fn drop(&mut self) {
            unsafe {
                if !self.view.is_null() { UnmapViewOfFile(self.view as *const c_void); }
                if !self.mapping.is_null() { CloseHandle(self.mapping); }
                if !self.sent_event.is_null() { CloseHandle(self.sent_event); }
                if !self._want_event.is_null() { CloseHandle(self._want_event); }
                if !self.mutex.is_null() { CloseHandle(self.mutex); }
            }
        }
    }
}

struct DecoderPipe {
    child: Child,
    tx: std::sync::mpsc::SyncSender<Vec<u8>>,
    width: u32,
    height: u32,
}

pub struct VirtualCam {
    pub config: Mutex<VCamConfig>,
    running: AtomicBool,
    frames_sent: AtomicU64,
    send_fps: Mutex<f64>,
    src_size: Mutex<(u32, u32)>,
    device_name: Mutex<String>,
    last_error: Mutex<Option<String>>,
    decoder: Mutex<Option<DecoderPipe>>,
    last_sps: Mutex<Option<Vec<u8>>>,
    cached_key: Mutex<Option<Vec<u8>>>,
    frozen_frame: Mutex<Option<Vec<u8>>>,
    latest_frame: Mutex<Option<Vec<u8>>>,
    need_restart: AtomicBool,
    #[cfg(windows)]
    shm: Arc<Mutex<Option<win_shm::UnityCaptureSender>>>,
}

impl Default for VirtualCam {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualCam {
    pub fn new() -> Self {
        Self {
            config: Mutex::new(VCamConfig::default()),
            running: AtomicBool::new(false),
            frames_sent: AtomicU64::new(0),
            send_fps: Mutex::new(0.0),
            src_size: Mutex::new((0, 0)),
            device_name: Mutex::new("GhostifyCast Virtual Camera".to_string()),
            last_error: Mutex::new(None),
            decoder: Mutex::new(None),
            last_sps: Mutex::new(None),
            cached_key: Mutex::new(None),
            frozen_frame: Mutex::new(None),
            latest_frame: Mutex::new(None),
            need_restart: AtomicBool::new(false),
            #[cfg(windows)]
            shm: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_device_name(&self, name: impl Into<String>) {
        *self.device_name.lock().unwrap() = name.into();
    }

    pub fn set_src_size(&self, w: u32, h: u32) {
        *self.src_size.lock().unwrap() = (w, h);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn status_json(&self, gcam_installed: bool) -> Value {
        let cfg = self.config.lock().unwrap().clone();
        let (sw, sh) = *self.src_size.lock().unwrap();
        let fps = *self.send_fps.lock().unwrap();
        let dev = self.device_name.lock().unwrap().clone();
        let err = self.last_error.lock().unwrap().clone();
        json!({
            "available": true,
            "running": self.is_running(),
            "ghostify_cam_installed": gcam_installed,
            "device": dev,
            "backend": "GhostifyCast Native (Rust)",
            "width": cfg.width,
            "height": cfg.height,
            "src_width": sw,
            "src_height": sh,
            "fps": cfg.fps,
            "send_fps": (fps * 10.0).round() / 10.0,
            "frames_sent": self.frames_sent.load(Ordering::Relaxed),
            "config": cfg,
            "error": err,
        })
    }

    pub fn start(self: &Arc<Self>, patch: Option<&Value>) -> Result<(), String> {
        if let Some(p) = patch {
            self.config.lock().unwrap().patch(p);
        }
        let cfg = self.config.lock().unwrap().clone();
        let frame_bytes = (cfg.width * cfg.height * 4) as usize;

        #[cfg(windows)]
        {
            let sender = win_shm::UnityCaptureSender::open(0, frame_bytes)?;
            *self.shm.lock().unwrap() = Some(sender);
        }

        self.frames_sent.store(0, Ordering::Relaxed);
        *self.send_fps.lock().unwrap() = 0.0;
        *self.last_error.lock().unwrap() = None;
        *self.last_sps.lock().unwrap() = None;
        *self.frozen_frame.lock().unwrap() = None;
        self.running.store(true, Ordering::Relaxed);
        self.need_restart.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(mut d) = self.decoder.lock().unwrap().take() {
            let _ = d.child.kill();
            let _ = d.child.wait();
        }
        #[cfg(windows)]
        {
            *self.shm.lock().unwrap() = None;
        }
        *self.send_fps.lock().unwrap() = 0.0;
        *self.frozen_frame.lock().unwrap() = None;
    }

    pub fn update_config(self: &Arc<Self>, patch: &Value) {
        let was_paused = self.config.lock().unwrap().paused;
        let now_paused = {
            let mut c = self.config.lock().unwrap();
            c.patch(patch);
            c.paused
        };
        if now_paused && !was_paused {
            let latest = self.latest_frame.lock().unwrap().clone();
            *self.frozen_frame.lock().unwrap() = latest;
        } else if !now_paused && was_paused {
            *self.frozen_frame.lock().unwrap() = None;
        }
        self.need_restart.store(true, Ordering::Relaxed);
    }

    pub fn resync(&self) {
        *self.last_sps.lock().unwrap() = None;
        self.need_restart.store(true, Ordering::Relaxed);
    }

    fn respawn_decoder(self: &Arc<Self>) -> Result<(), String> {
        if let Some(mut old) = self.decoder.lock().unwrap().take() {
            let _ = old.child.kill();
            let _ = old.child.wait();
        }
        let cfg = self.config.lock().unwrap().clone();
        let vf = build_filter_graph(&cfg);
        let mut child = hidden_ffmpeg()
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "h264",
                "-probesize",
                "16384",
                "-analyzeduration",
                "50000",
                "-threads",
                "4",
                "-thread_type",
                "frame+slice",
                "-i",
                "pipe:0",
                "-vf",
                &vf,
                "-pix_fmt",
                "rgba",
                "-flush_packets",
                "1",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("ffmpeg spawn failed: {e}"))?;

        let mut stdin = child.stdin.take().ok_or("ffmpeg stdin missing")?;
        let mut stdout = child.stdout.take().ok_or("ffmpeg stdout missing")?;
        let w = cfg.width;
        let h = cfg.height;
        let frame_bytes = (w * h * 4) as usize;
        let me = Arc::clone(self);

        // Non-blocking writer thread so FFmpeg backpressure never stalls mirroring
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(60);
        let me_w = Arc::clone(self);
        std::thread::Builder::new()
            .name("ghostify-vcam-writer".to_string())
            .spawn(move || {
                while let Ok(pkt) = rx.recv() {
                    if stdin.write_all(&pkt).is_err() || stdin.flush().is_err() {
                        me_w.need_restart.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            })
            .ok();

        std::thread::Builder::new()
            .name("ghostify-vcam-reader".to_string())
            .spawn(move || {
                let mut buf = vec![0u8; frame_bytes];
                let mut win_start = Instant::now();
                let mut win_frames = 0u64;
                while me.is_running() {
                    if stdout.read_exact(&mut buf).is_err() {
                        break;
                    }
                    let paused = me.config.lock().unwrap().paused;
                    #[cfg(windows)]
                    {
                        if let Some(ref mut s) = *me.shm.lock().unwrap() {
                            if paused {
                                let guard = me.frozen_frame.lock().unwrap();
                                let src = guard.as_deref().unwrap_or(&buf);
                                s.send_rgba(w, h, src);
                            } else {
                                // Zero-copy direct send into UnityCapture shared memory!
                                s.send_rgba(w, h, &buf);
                            }
                        }
                    }
                    // Capture freeze frame lazily only when paused and not yet stored
                    if paused && me.frozen_frame.lock().unwrap().is_none() {
                        *me.frozen_frame.lock().unwrap() = Some(buf.clone());
                    }
                    me.frames_sent.fetch_add(1, Ordering::Relaxed);
                    win_frames += 1;
                    let elapsed = win_start.elapsed().as_secs_f64();
                    if elapsed >= 0.8 {
                        *me.send_fps.lock().unwrap() = win_frames as f64 / elapsed;
                        win_frames = 0;
                        win_start = Instant::now();
                    }
                }
                let _ = Duration::from_millis(1);
            })
            .ok();

        *self.decoder.lock().unwrap() = Some(DecoderPipe {
            child,
            tx: tx.clone(),
            width: w,
            height: h,
        });
        // Seed cached keyframe immediately so picture appears right away
        if let Some(kf) = self.cached_key.lock().unwrap().clone() {
            let _ = tx.try_send(kf);
        }
        Ok(())
    }

    pub fn push_h264(self: &Arc<Self>, chunk: &[u8], is_key: bool) {
        if chunk.is_empty() {
            return;
        }
        if is_key {
            if let Some(sps) = extract_sps(chunk) {
                let prev = self.last_sps.lock().unwrap().clone();
                if prev.as_deref() != Some(sps.as_slice()) {
                    *self.last_sps.lock().unwrap() = Some(sps);
                    if self.is_running() {
                        self.need_restart.store(true, Ordering::Relaxed);
                    }
                }
            }
            *self.cached_key.lock().unwrap() = Some(chunk.to_vec());
        }
        if !self.is_running() {
            return;
        }
        let need_cfg_restart = {
            let cfg = self.config.lock().unwrap();
            let d = self.decoder.lock().unwrap();
            match d.as_ref() {
                None => true,
                Some(pipe) => pipe.width != cfg.width || pipe.height != cfg.height,
            }
        };
        let mut seeded = false;
        if self.need_restart.swap(false, Ordering::Relaxed) || need_cfg_restart {
            if let Err(e) = self.respawn_decoder() {
                *self.last_error.lock().unwrap() = Some(e);
                return;
            }
            seeded = is_key;
        }
        if !seeded {
            if let Some(ref d) = *self.decoder.lock().unwrap() {
                // Non-blocking enqueue so Virtual Cam never stalls mirroring preview
                if let Err(std::sync::mpsc::TrySendError::Disconnected(_)) = d.tx.try_send(chunk.to_vec()) {
                    self.need_restart.store(true, Ordering::Relaxed);
                }
            }
        }
    }
}
