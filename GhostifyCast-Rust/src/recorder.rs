//! Rotation-safe, A/V-synced buffered H.264 + PCM MP4 recorder & cached keyframe PNG fallback.
//!
//! - Tracks active H.264 SPS bytes and splits into clean segments whenever the phone
//!   rotates portrait <-> landscape mid-recording (eliminates blank/corrupt MP4s).
//! - Gatekeeps audio recording to start ONLY after the first video keyframe is written,
//!   ensuring video & audio both start at t = 0.000s with zero drift/delay.
//! - Uses fast `-c:v copy` when no rotation occurred, and auto-normalizes/concats
//!   segments with `scale + pad` using GPU hardware acceleration
//!   (NVIDIA NVENC / AMD AMF / Intel Quick Sync) with automatic `libx264` fallback.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::protocol::split_annexb_nals;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwEncoder {
    Nvenc,
    Amf,
    Qsv,
    Software,
}

impl HwEncoder {
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            HwEncoder::Nvenc => "h264_nvenc",
            HwEncoder::Amf => "h264_amf",
            HwEncoder::Qsv => "h264_qsv",
            HwEncoder::Software => "libx264",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HwEncoder::Nvenc => "NVIDIA NVENC",
            HwEncoder::Amf => "AMD AMF",
            HwEncoder::Qsv => "Intel Quick Sync",
            HwEncoder::Software => "CPU (libx264)",
        }
    }

    fn args(self) -> &'static [&'static str] {
        match self {
            HwEncoder::Nvenc => &[
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p1",
                "-tune",
                "ll",
                "-rc",
                "vbr",
                "-cq",
                "21",
                "-b:v",
                "0",
                "-pix_fmt",
                "yuv420p",
            ],
            HwEncoder::Amf => &[
                "-c:v",
                "h264_amf",
                "-quality",
                "speed",
                "-rc",
                "cqp",
                "-qp_i",
                "21",
                "-qp_p",
                "21",
                "-pix_fmt",
                "yuv420p",
            ],
            HwEncoder::Qsv => &[
                "-c:v",
                "h264_qsv",
                "-preset",
                "veryfast",
                "-global_quality",
                "21",
                "-pix_fmt",
                "yuv420p",
            ],
            HwEncoder::Software => &[
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "21",
                "-pix_fmt",
                "yuv420p",
            ],
        }
    }
}

static DETECTED_HW_ENC: OnceLock<HwEncoder> = OnceLock::new();

fn probe_encoder(enc: HwEncoder) -> bool {
    let mut cmd = hidden_ffmpeg();
    cmd.args([
        "-y",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=black:s=256x256:d=0.04:r=25",
        "-frames:v",
        "1",
    ]);
    cmd.args(enc.args());
    cmd.args(["-f", "null", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

/// Detects the best working GPU H.264 encoder for FFmpeg (cached once per process).
pub fn detect_hw_encoder(gpu_hint: &str) -> HwEncoder {
    *DETECTED_HW_ENC.get_or_init(|| {
        let hint = gpu_hint.to_lowercase();
        let candidates = if hint.contains("nvidia") {
            [HwEncoder::Nvenc, HwEncoder::Qsv, HwEncoder::Amf]
        } else if hint.contains("amd") || hint.contains("radeon") {
            [HwEncoder::Amf, HwEncoder::Qsv, HwEncoder::Nvenc]
        } else if hint.contains("intel") {
            [HwEncoder::Qsv, HwEncoder::Nvenc, HwEncoder::Amf]
        } else {
            [HwEncoder::Nvenc, HwEncoder::Amf, HwEncoder::Qsv]
        };
        for enc in candidates {
            if probe_encoder(enc) {
                return enc;
            }
        }
        HwEncoder::Software
    })
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Finds `ffmpeg` or `ffprobe` in bundled app dirs, `%LOCALAPPDATA%`, `C:\ffmpeg\bin`, or `PATH`.
pub fn find_ffmpeg_tool(name: &str) -> PathBuf {
    let exe_name = if cfg!(windows) && !name.ends_with(".exe") {
        format!("{name}.exe")
    } else {
        name.to_string()
    };

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            candidates.push(dir.join("tools").join("ffmpeg").join(&exe_name));
            candidates.push(dir.join("tools").join("ffmpeg").join("bin").join(&exe_name));
            candidates.push(dir.join(&exe_name));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(local).join("GhostifyCast").join("tools").join("ffmpeg");
        candidates.push(base.join(&exe_name));
        candidates.push(base.join("bin").join(&exe_name));
    }
    #[cfg(windows)]
    {
        candidates.push(PathBuf::from(r"C:\ffmpeg\bin").join(&exe_name));
        candidates.push(PathBuf::from(r"C:\ffmpeg").join(&exe_name));
    }
    for c in candidates {
        if c.is_file() {
            return c;
        }
    }
    PathBuf::from(name)
}

pub fn ffmpeg_status() -> (bool, String) {
    let p = find_ffmpeg_tool("ffmpeg");
    let mut cmd = Command::new(&p);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.arg("-version").stdout(Stdio::piped()).stderr(Stdio::null()).output() {
        Ok(o) if o.status.success() => (true, p.to_string_lossy().to_string()),
        _ => (false, String::new()),
    }
}

fn hidden_ffmpeg() -> Command {
    let mut cmd = Command::new(find_ffmpeg_tool("ffmpeg"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

struct Segment {
    path: PathBuf,
    writer: BufWriter<File>,
    frame_count: u64,
    start_ts: Instant,
    end_ts: Instant,
}

struct RecSession {
    segments: Vec<Segment>,
    audio_file: BufWriter<File>,
    audio_tmp: PathBuf,
    output_path: PathBuf,
    started_with_key: bool,
    active_sps: Option<Vec<u8>>,
    audio_bytes: u64,
    seg_counter: u32,
}

#[derive(Default)]
struct CachedKey {
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    idr: Option<Vec<u8>>,
}

pub struct Recorder {
    cache: Mutex<CachedKey>,
    session: Mutex<Option<RecSession>>,
    gpu_hint: Mutex<String>,
    pub last_encoder: Mutex<String>,
    pub last_error: Mutex<Option<String>>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

fn extract_sps_nal(chunk: &[u8]) -> Option<Vec<u8>> {
    for nal in split_annexb_nals(chunk) {
        if (nal[0] & 0x1F) == 7 {
            let mut v = Vec::with_capacity(4 + nal.len());
            v.extend_from_slice(&[0, 0, 0, 1]);
            v.extend_from_slice(nal);
            return Some(v);
        }
    }
    None
}

fn open_new_segment(
    out_path: &Path,
    idx: u32,
    sps: Option<&[u8]>,
    pps: Option<&[u8]>,
    idr: Option<&[u8]>,
) -> std::io::Result<Segment> {
    let seg_dir = std::env::temp_dir().join("ghostifycast_rec");
    let _ = fs::create_dir_all(&seg_dir);
    let stem = out_path.file_stem().and_then(|s| s.to_str()).unwrap_or("rec");
    let seg_path = seg_dir.join(format!("{stem}_seg{idx}.tmp.h264"));
    let f = File::create(&seg_path)?;
    let mut writer = BufWriter::with_capacity(256 * 1024, f);
    if let Some(s) = sps {
        writer.write_all(s)?;
    }
    if let Some(p) = pps {
        writer.write_all(p)?;
    }
    let mut frames = 0u64;
    if let Some(k) = idr {
        writer.write_all(k)?;
        frames = 1;
    }
    let now = Instant::now();
    Ok(Segment {
        path: seg_path,
        writer,
        frame_count: frames,
        start_ts: now,
        end_ts: now,
    })
}

fn probe_video_size(path: &Path) -> Option<(u32, u32)> {
    let mut cmd = Command::new(find_ffmpeg_tool("ffprobe"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
        ])
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let (w_s, h_s) = text.split_once('x')?;
    let w = w_s.parse::<u32>().ok()?;
    let h = h_s.parse::<u32>().ok()?;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(CachedKey::default()),
            session: Mutex::new(None),
            gpu_hint: Mutex::new(String::new()),
            last_encoder: Mutex::new(String::new()),
            last_error: Mutex::new(None),
        }
    }

    pub fn set_gpu_hint(&self, hint: impl Into<String>) {
        *self.gpu_hint.lock().unwrap() = hint.into();
    }

    pub fn active_encoder(&self) -> HwEncoder {
        let hint = self.gpu_hint.lock().unwrap().clone();
        detect_hw_encoder(&hint)
    }

    pub fn clear_cache(&self) {
        let mut c = self.cache.lock().unwrap();
        c.sps = None;
        c.pps = None;
        c.idr = None;
    }

    pub fn cache_h264(&self, chunk: &[u8]) {
        if chunk.is_empty() {
            return;
        }
        let mut c = self.cache.lock().unwrap();
        for nal in split_annexb_nals(chunk) {
            let mut annexb = Vec::with_capacity(4 + nal.len());
            annexb.extend_from_slice(&[0, 0, 0, 1]);
            annexb.extend_from_slice(nal);
            match nal[0] & 0x1F {
                7 => c.sps = Some(annexb),
                8 => c.pps = Some(annexb),
                5 => c.idr = Some(annexb),
                _ => {}
            }
        }
    }

    pub fn render_cached_png(&self) -> Option<Vec<u8>> {
        let key_bytes = {
            let c = self.cache.lock().unwrap();
            let (sps, pps, idr) = (c.sps.as_ref()?, c.pps.as_ref()?, c.idr.as_ref()?);
            let mut v = Vec::with_capacity(sps.len() + pps.len() + idr.len());
            v.extend_from_slice(sps);
            v.extend_from_slice(pps);
            v.extend_from_slice(idr);
            v
        };
        let mut child = hidden_ffmpeg()
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "h264",
                "-i",
                "pipe:0",
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-vcodec",
                "png",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&key_bytes);
        }
        let out = child.wait_with_output().ok()?;
        if out.status.success() && out.stdout.starts_with(b"\x89PNG") {
            Some(out.stdout)
        } else {
            None
        }
    }

    pub fn start(&self, output_path: PathBuf) -> Result<(), String> {
        let _ = self.stop();
        let seg_dir = std::env::temp_dir().join("ghostifycast_rec");
        let _ = fs::create_dir_all(&seg_dir);
        let stem = output_path.file_stem().and_then(|s| s.to_str()).unwrap_or("rec");
        let a_tmp = seg_dir.join(format!("{stem}.tmp.pcm"));
        let af = File::create(&a_tmp).map_err(|e| e.to_string())?;
        let mut sess = RecSession {
            segments: Vec::new(),
            audio_file: BufWriter::with_capacity(128 * 1024, af),
            audio_tmp: a_tmp,
            output_path: output_path.clone(),
            started_with_key: false,
            active_sps: None,
            audio_bytes: 0,
            seg_counter: 0,
        };
        let c = self.cache.lock().unwrap();
        if let (Some(sps), Some(pps), Some(idr)) = (&c.sps, &c.pps, &c.idr) {
            if let Ok(seg) = open_new_segment(&output_path, 0, Some(sps), Some(pps), Some(idr)) {
                sess.segments.push(seg);
                sess.seg_counter = 1;
                sess.started_with_key = true;
                sess.active_sps = Some(sps.clone());
            }
        }
        *self.last_error.lock().unwrap() = None;
        *self.session.lock().unwrap() = Some(sess);
        Ok(())
    }

    pub fn push_video(&self, chunk: &[u8], is_key: bool) {
        let mut guard = self.session.lock().unwrap();
        let Some(sess) = guard.as_mut() else { return };
        if !sess.started_with_key {
            if !is_key {
                return;
            }
            // Start cleanly on the LIVE keyframe chunk (never a stale pre-reconnect frame!)
            let live_sps = extract_sps_nal(chunk);
            if let Ok(mut seg) = open_new_segment(&sess.output_path, sess.seg_counter, None, None, None) {
                let _ = seg.writer.write_all(chunk);
                seg.frame_count = 1;
                seg.end_ts = Instant::now();
                sess.segments.push(seg);
                sess.seg_counter += 1;
                sess.started_with_key = true;
                sess.active_sps = live_sps;
            }
            return;
        }

        // Detect mid-recording rotation / resolution change (new SPS) -> start a fresh clean segment!
        if is_key {
            if let Some(new_sps) = extract_sps_nal(chunk) {
                let changed = sess.active_sps.as_deref() != Some(new_sps.as_slice());
                if changed {
                    if let Some(last) = sess.segments.last_mut() {
                        last.end_ts = Instant::now();
                        let _ = last.writer.flush();
                    }
                    let idx = sess.seg_counter;
                    // Do NOT prepend duplicate new_sps — `chunk` already contains SPS + PPS + IDR!
                    if let Ok(mut seg) = open_new_segment(&sess.output_path, idx, None, None, None) {
                        let _ = seg.writer.write_all(chunk);
                        seg.frame_count = 1;
                        seg.end_ts = Instant::now();
                        sess.segments.push(seg);
                        sess.seg_counter += 1;
                        sess.active_sps = Some(new_sps);
                    }
                    return;
                }
            }
        }

        if let Some(seg) = sess.segments.last_mut() {
            let _ = seg.writer.write_all(chunk);
            seg.frame_count += 1;
            seg.end_ts = Instant::now();
        }
    }

    pub fn push_audio(&self, pcm: &[u8]) {
        let mut guard = self.session.lock().unwrap();
        if let Some(sess) = guard.as_mut() {
            // Gate audio until video starts so A/V both begin at t = 0.000s (no drift/delay!)
            if !sess.started_with_key {
                return;
            }
            let _ = sess.audio_file.write_all(pcm);
            sess.audio_bytes += pcm.len() as u64;
        }
    }

    pub fn stop(&self) -> Result<Option<PathBuf>, String> {
        let sess_opt = self.session.lock().unwrap().take();
        let Some(mut sess) = sess_opt else {
            return Ok(None);
        };
        let _ = sess.audio_file.flush();
        drop(sess.audio_file);

        let mut seg_infos: Vec<(PathBuf, u64, f64)> = Vec::new();
        for mut seg in sess.segments.drain(..) {
            let _ = seg.writer.flush();
            drop(seg.writer);
            let dur = seg.end_ts.duration_since(seg.start_ts).as_secs_f64().max(0.05);
            if seg.frame_count > 0 && fs::metadata(&seg.path).map(|m| m.len()).unwrap_or(0) > 0 {
                seg_infos.push((seg.path, seg.frame_count, dur));
            } else {
                let _ = fs::remove_file(&seg.path);
            }
        }

        let cleanup_all = |segs: &[(PathBuf, u64, f64)], a_tmp: &Path, extras: &[PathBuf]| {
            for (p, _, _) in segs {
                let _ = fs::remove_file(p);
            }
            let _ = fs::remove_file(a_tmp);
            for p in extras {
                let _ = fs::remove_file(p);
            }
        };

        if seg_infos.is_empty() {
            cleanup_all(&seg_infos, &sess.audio_tmp, &[]);
            let err = "No video keyframe captured yet.".to_string();
            *self.last_error.lock().unwrap() = Some(err.clone());
            return Err(err);
        }

        let mut extras: Vec<PathBuf> = Vec::new();
        let has_audio = sess.audio_bytes > 0 && sess.audio_tmp.exists();

        if seg_infos.len() == 1 {
            // Fast path: single orientation, zero re-encoding needed!
            let (ref v_path, frames, dur) = seg_infos[0];
            let fps = (frames as f64 / dur).clamp(15.0, 60.0);
            let fps_str = format!("{fps:.3}");
            let mut cmd = hidden_ffmpeg();
            cmd.args([
                "-y",
                "-loglevel",
                "error",
                "-fflags",
                "+genpts",
                "-r",
                &fps_str,
                "-f",
                "h264",
                "-i",
                &v_path.to_string_lossy(),
            ]);
            if has_audio {
                cmd.args([
                    "-f",
                    "s16le",
                    "-ar",
                    "44100",
                    "-ac",
                    "2",
                    "-i",
                    &sess.audio_tmp.to_string_lossy(),
                    "-c:v",
                    "copy",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "128k",
                    "-af",
                    "aresample=async=1",
                ]);
            } else {
                cmd.args(["-c:v", "copy"]);
            }
            cmd.args(["-movflags", "+faststart", &sess.output_path.to_string_lossy()])
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let out = cmd.output().map_err(|e| {
                cleanup_all(&seg_infos, &sess.audio_tmp, &extras);
                e.to_string()
            })?;
            cleanup_all(&seg_infos, &sess.audio_tmp, &extras);
            if !out.status.success() || !sess.output_path.exists() {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let msg = if err.is_empty() { "ffmpeg remux failed".to_string() } else { err };
                *self.last_error.lock().unwrap() = Some(msg.clone());
                return Err(msg);
            }
            *self.last_encoder.lock().unwrap() = "Stream Copy".to_string();
            return Ok(Some(sess.output_path));
        }

        // Rotation path: normalize every segment to the first segment's dimensions so NOTHING goes blank!
        // Uses detected GPU hardware encoder (NVENC / AMF / QSV) with automatic libx264 fallback.
        let hw_enc = self.active_encoder();
        let mut used_enc = hw_enc;
        let (target_w, target_h) = probe_video_size(&seg_infos[0].0).unwrap_or((1920, 1080));
        let target_w = (target_w / 2) * 2;
        let target_h = (target_h / 2) * 2;
        let mut norm_mp4s: Vec<PathBuf> = Vec::new();
        let seg_dir = std::env::temp_dir().join("ghostifycast_rec");
        let _ = fs::create_dir_all(&seg_dir);
        let stem = sess.output_path.file_stem().and_then(|s| s.to_str()).unwrap_or("rec");
        for (idx, (seg_path, frames, dur)) in seg_infos.iter().enumerate() {
            let norm_path = seg_dir.join(format!("{stem}_norm{idx}.tmp.mp4"));
            extras.push(norm_path.clone());
            let fps = (*frames as f64 / *dur).clamp(15.0, 60.0);
            let fps_str = format!("{fps:.3}");
            let vf = format!(
                "scale={target_w}:{target_h}:force_original_aspect_ratio=decrease,\
                 pad={target_w}:{target_h}:(ow-iw)/2:(oh-ih)/2:black,setsar=1"
            );
            let run_norm = |enc: HwEncoder| {
                let mut cmd = hidden_ffmpeg();
                cmd.args([
                    "-y",
                    "-loglevel",
                    "error",
                    "-fflags",
                    "+genpts",
                    "-r",
                    &fps_str,
                    "-f",
                    "h264",
                    "-i",
                    &seg_path.to_string_lossy(),
                    "-vf",
                    &vf,
                    "-r",
                    "30",
                    "-video_track_timescale",
                    "30000",
                ]);
                cmd.args(enc.args());
                cmd.arg(&norm_path.to_string_lossy().to_string())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
            };

            let mut ok = matches!(run_norm(used_enc), Ok(o) if o.status.success() && norm_path.exists());
            if !ok && used_enc != HwEncoder::Software {
                used_enc = HwEncoder::Software;
                ok = matches!(run_norm(HwEncoder::Software), Ok(o) if o.status.success() && norm_path.exists());
            }
            if ok {
                norm_mp4s.push(norm_path);
            }
        }
        *self.last_encoder.lock().unwrap() = used_enc.label().to_string();

        if norm_mp4s.is_empty() {
            cleanup_all(&seg_infos, &sess.audio_tmp, &extras);
            let err = "Could not normalize rotated video segments.".to_string();
            *self.last_error.lock().unwrap() = Some(err.clone());
            return Err(err);
        }

        let list_path = seg_dir.join(format!("{stem}_concat.tmp.txt"));
        extras.push(list_path.clone());
        let mut list_txt = String::new();
        for p in &norm_mp4s {
            let escaped = p.to_string_lossy().replace('\'', "'\\''");
            list_txt.push_str(&format!("file '{escaped}'\n"));
        }
        let _ = fs::write(&list_path, list_txt);

        let mut cmd = hidden_ffmpeg();
        cmd.args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            &list_path.to_string_lossy(),
        ]);
        if has_audio {
            cmd.args([
                "-f",
                "s16le",
                "-ar",
                "44100",
                "-ac",
                "2",
                "-i",
                &sess.audio_tmp.to_string_lossy(),
                "-c:v",
                "copy",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-af",
                "aresample=async=1",
            ]);
        } else {
            cmd.args(["-c:v", "copy"]);
        }
        cmd.args(["-movflags", "+faststart", &sess.output_path.to_string_lossy()])
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let out = cmd.output().map_err(|e| {
            cleanup_all(&seg_infos, &sess.audio_tmp, &extras);
            e.to_string()
        })?;
        cleanup_all(&seg_infos, &sess.audio_tmp, &extras);
        if !out.status.success() || !sess.output_path.exists() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let msg = if err.is_empty() { "ffmpeg concat failed".to_string() } else { err };
            *self.last_error.lock().unwrap() = Some(msg.clone());
            return Err(msg);
        }
        Ok(Some(sess.output_path))
    }
}
