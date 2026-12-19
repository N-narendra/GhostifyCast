//! Buffered zero-deadlock H.264 + PCM recorder & cached keyframe PNG fallback.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use crate::protocol::split_annexb_nals;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

struct RecSession {
    video_file: BufWriter<File>,
    audio_file: BufWriter<File>,
    video_tmp: PathBuf,
    audio_tmp: PathBuf,
    output_path: PathBuf,
    started_with_key: bool,
    frame_count: u64,
    audio_bytes: u64,
    start_ts: Instant,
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
    pub last_error: Mutex<Option<String>>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(CachedKey::default()),
            session: Mutex::new(None),
            last_error: Mutex::new(None),
        }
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
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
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
        .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().ok()?;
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
        let v_tmp = output_path.with_extension("tmp.h264");
        let a_tmp = output_path.with_extension("tmp.pcm");
        let vf = File::create(&v_tmp).map_err(|e| e.to_string())?;
        let af = File::create(&a_tmp).map_err(|e| e.to_string())?;
        let mut sess = RecSession {
            video_file: BufWriter::with_capacity(256 * 1024, vf),
            audio_file: BufWriter::with_capacity(128 * 1024, af),
            video_tmp: v_tmp,
            audio_tmp: a_tmp,
            output_path,
            started_with_key: false,
            frame_count: 0,
            audio_bytes: 0,
            start_ts: Instant::now(),
        };
        let c = self.cache.lock().unwrap();
        if let (Some(sps), Some(pps), Some(idr)) = (&c.sps, &c.pps, &c.idr) {
            let _ = sess.video_file.write_all(sps);
            let _ = sess.video_file.write_all(pps);
            let _ = sess.video_file.write_all(idr);
            sess.started_with_key = true;
            sess.frame_count = 1;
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
            let c = self.cache.lock().unwrap();
            if let (Some(sps), Some(pps), Some(idr)) = (&c.sps, &c.pps, &c.idr) {
                let _ = sess.video_file.write_all(sps);
                let _ = sess.video_file.write_all(pps);
                let _ = sess.video_file.write_all(idr);
                sess.started_with_key = true;
                sess.frame_count += 1;
            }
            return;
        }
        let _ = sess.video_file.write_all(chunk);
        sess.frame_count += 1;
    }

    pub fn push_audio(&self, pcm: &[u8]) {
        let mut guard = self.session.lock().unwrap();
        if let Some(sess) = guard.as_mut() {
            let _ = sess.audio_file.write_all(pcm);
            sess.audio_bytes += pcm.len() as u64;
        }
    }

    pub fn stop(&self) -> Result<Option<PathBuf>, String> {
        let sess_opt = self.session.lock().unwrap().take();
        let Some(mut sess) = sess_opt else {
            return Ok(None);
        };
        let _ = sess.video_file.flush();
        let _ = sess.audio_file.flush();
        drop(sess.video_file);
        drop(sess.audio_file);

        let elapsed = sess.start_ts.elapsed().as_secs_f64().max(0.1);
        let cleanup = |v: &Path, a: &Path| {
            let _ = fs::remove_file(v);
            let _ = fs::remove_file(a);
        };

        if sess.frame_count == 0 {
            cleanup(&sess.video_tmp, &sess.audio_tmp);
            let err = "No video keyframe captured yet.".to_string();
            *self.last_error.lock().unwrap() = Some(err.clone());
            return Err(err);
        }

        let fps = (sess.frame_count as f64 / elapsed).clamp(15.0, 60.0);
        let fps_str = format!("{fps:.2}");
        let mut cmd = Command::new("ffmpeg");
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
            &sess.video_tmp.to_string_lossy(),
        ]);
        if sess.audio_bytes > 0 {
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
            ]);
        } else {
            cmd.args(["-c:v", "copy"]);
        }
        cmd.args([
            "-movflags",
            "+faststart",
            &sess.output_path.to_string_lossy(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let out = cmd.output().map_err(|e| {
            cleanup(&sess.video_tmp, &sess.audio_tmp);
            e.to_string()
        })?;
        cleanup(&sess.video_tmp, &sess.audio_tmp);
        if !out.status.success() || !sess.output_path.exists() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let msg = if err.is_empty() {
                "ffmpeg remux failed".to_string()
            } else {
                err
            };
            *self.last_error.lock().unwrap() = Some(msg.clone());
            return Err(msg);
        }
        Ok(Some(sess.output_path))
    }
}
