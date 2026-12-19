"""
GhostifyCast Virtual Camera Manager.

Streams live phone video (from USB No-Debug AOA or Wi-Fi Cast H.264) directly to
OBS Virtual Camera (or Unity Capture) via pyvirtualcam so OBS Studio, Discord,
Zoom, Teams, Google Meet, and other apps can select it as a webcam source.

Features:
  - Resolution presets (720p/1080p landscape & portrait)
  - 30 / 60 FPS pacing
  - Fit modes: fit (letterbox), fill (crop), stretch
  - Live transforms: Mirror H, Flip V, Rotation (0/90/180/270)
  - Live adjustments: Brightness, Contrast
  - Freeze / Pause frame toggle
  - Branded standby frame when no phone stream is active
  - Zero overhead when stopped
"""

from __future__ import annotations

import queue
import shutil
import subprocess
import sys
import threading
import time
from typing import Any, Callable, Optional

import cv2
import numpy as np

NO_WINDOW = 0x08000000 if sys.platform == "win32" else 0

try:
    import pyvirtualcam
    HAS_PYVIRTUALCAM = True
except Exception:
    pyvirtualcam = None  # type: ignore
    HAS_PYVIRTUALCAM = False

try:
    from PIL import Image, ImageDraw, ImageFont
    HAS_PIL = True
except Exception:
    HAS_PIL = False


DEFAULT_VCAM_CONFIG: dict[str, Any] = {
    "width": 1280,
    "height": 720,
    "fps": 30,
    "backend": "auto",        # "auto" | "obs" | "unitycapture"
    "fit": "fit",             # "fit" | "fill" | "stretch"
    "aspect": "auto",         # "auto" | "16:9" | "16:10" | "20:9" | "9:16" | "9:20" | "4:3"
    "bg_mode": "black",       # "black" | "blur" | "green" | "navy"
    "zoom": 100,              # 50 .. 200 (%)
    "crop_top": 0,            # 0 .. 40 (%)
    "crop_bottom": 0,         # 0 .. 40 (%)
    "crop_left": 0,           # 0 .. 40 (%)
    "crop_right": 0,          # 0 .. 40 (%)
    "mirror_h": False,
    "flip_v": False,
    "rotation": 0,            # 0 | 90 | 180 | 270
    "paused": False,
    "brightness": 0,          # -100 .. 100
    "contrast": 1.0,          # 0.5 .. 2.0
}

ASPECT_MAP: dict[str, float] = {
    "16:9": 16.0 / 9.0,
    "16:10": 16.0 / 10.0,
    "20:9": 20.0 / 9.0,
    "9:16": 9.0 / 16.0,
    "9:20": 9.0 / 20.0,
    "4:3": 4.0 / 3.0,
}


def _extract_sps(data: bytes) -> Optional[bytes]:
    """Return raw SPS NAL unit bytes from an Annex-B chunk, if present."""
    n = len(data)
    i = 0
    while i < n - 4:
        pos = data.find(b"\x00\x00\x01", i)
        if pos == -1:
            break
        start = pos + 3
        if start < n and (data[start] & 0x1F) == 7:
            nxt = data.find(b"\x00\x00\x01", start + 1)
            end = nxt if nxt != -1 else n
            if nxt != -1 and nxt > 0 and data[nxt - 1] == 0:
                end = nxt - 1
            return data[start:end]
        i = start
    return None


def list_registered_cameras() -> list[str]:
    """List DirectShow video capture device FriendlyNames on Windows."""
    if sys.platform != "win32":
        return []
    names: list[str] = []
    try:
        import winreg
        base = r"SOFTWARE\Classes\CLSID\{860BB310-5D01-11d0-BD3B-00A0C911CE86}\Instance"
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, base) as key:
            idx = 0
            while True:
                try:
                    sub_name = winreg.EnumKey(key, idx)
                    idx += 1
                    with winreg.OpenKey(key, sub_name) as sub:
                        try:
                            val, _ = winreg.QueryValueEx(sub, "FriendlyName")
                            if val:
                                names.append(str(val))
                        except OSError:
                            pass
                except OSError:
                    break
    except Exception:
        pass
    return sorted(set(names))


def _make_standby_frame(width: int, height: int) -> np.ndarray:
    """Create a crisp branded RGB standby card when no phone stream is active."""
    frame = np.zeros((height, width, 3), dtype=np.uint8)
    # Subtle vertical midnight-blue gradient
    y = np.linspace(0, 1, height, dtype=np.float32)[:, None]
    frame[:, :, 0] = (11 + y * 10).astype(np.uint8)
    frame[:, :, 1] = (16 + y * 18).astype(np.uint8)
    frame[:, :, 2] = (30 + y * 34).astype(np.uint8)

    if HAS_PIL:
        img = Image.fromarray(frame, mode="RGB")
        draw = ImageDraw.Draw(img)
        cx, cy = width // 2, height // 2
        r = max(24, min(width, height) // 16)
        # Blue accent ring
        draw.ellipse((cx - r, cy - r - 28, cx + r, cy + r - 28), outline=(37, 99, 235), width=max(3, r // 10))
        draw.ellipse((cx - r // 3, cy - r // 3 - 28, cx + r // 3, cy + r // 3 - 28), fill=(59, 130, 246))

        try:
            title_font = ImageFont.truetype("segoeui.ttf", max(20, min(width, height) // 18))
            sub_font = ImageFont.truetype("segoeui.ttf", max(13, min(width, height) // 34))
        except Exception:
            title_font = ImageFont.load_default()
            sub_font = ImageFont.load_default()

        title = "GhostifyCast Virtual Cam"
        sub = "Waiting for Android stream (USB No-Debug or Wi-Fi)"
        tb = draw.textbbox((0, 0), title, font=title_font)
        sb = draw.textbbox((0, 0), sub, font=sub_font)
        draw.text((cx - (tb[2] - tb[0]) // 2, cy + r - 10), title, fill=(241, 245, 251), font=title_font)
        draw.text((cx - (sb[2] - sb[0]) // 2, cy + r + (tb[3] - tb[1]) + 4), sub, fill=(148, 163, 184), font=sub_font)
        return np.asarray(img, dtype=np.uint8)

    return frame


def _crop_frame(src: np.ndarray, top_pct: int, bottom_pct: int, left_pct: int, right_pct: int) -> np.ndarray:
    h, w = src.shape[:2]
    y0 = int(h * max(0, min(40, top_pct)) / 100.0)
    y1 = h - int(h * max(0, min(40, bottom_pct)) / 100.0)
    x0 = int(w * max(0, min(40, left_pct)) / 100.0)
    x1 = w - int(w * max(0, min(40, right_pct)) / 100.0)
    if y1 - y0 >= 16 and x1 - x0 >= 16:
        return src[y0:y1, x0:x1]
    return src


def _apply_aspect_override(src: np.ndarray, aspect: str) -> np.ndarray:
    target = ASPECT_MAP.get(aspect)
    if not target:
        return src
    h, w = src.shape[:2]
    # Keep height fixed and rescale width to the requested aspect ratio (unsquishes landscape-in-portrait streams)
    new_w = max(16, int(round(h * target)))
    if abs(new_w - w) <= 2:
        return src
    return cv2.resize(src, (new_w, h), interpolation=cv2.INTER_LINEAR)


def _make_background(src_rgb: np.ndarray, out_w: int, out_h: int, bg_mode: str) -> np.ndarray:
    if bg_mode == "green":
        bg = np.zeros((out_h, out_w, 3), dtype=np.uint8)
        bg[:, :, 1] = 255
        return bg
    if bg_mode == "navy":
        bg = np.zeros((out_h, out_w, 3), dtype=np.uint8)
        bg[:, :, 0] = 11
        bg[:, :, 1] = 18
        bg[:, :, 2] = 36
        return bg
    if bg_mode == "blur":
        sh, sw = src_rgb.shape[:2]
        scale = max(out_w / float(sw), out_h / float(sh))
        nw = max(1, int(round(sw * scale)))
        nh = max(1, int(round(sh * scale)))
        # Downscale first for ultra-fast smooth Gaussian blur (<1 ms)
        tiny_w = max(16, out_w // 8)
        tiny_h = max(16, out_h // 8)
        small = cv2.resize(src_rgb, (tiny_w, tiny_h), interpolation=cv2.INTER_LINEAR)
        blurred = cv2.GaussianBlur(small, (11, 11), 0)
        bg = cv2.resize(blurred, (out_w, out_h), interpolation=cv2.INTER_LINEAR)
        return (bg * 0.55).astype(np.uint8)
    return np.zeros((out_h, out_w, 3), dtype=np.uint8)


def _fit_frame(src_rgb: np.ndarray, out_w: int, out_h: int, fit_mode: str, zoom_pct: int = 100, bg_mode: str = "black") -> np.ndarray:
    sh, sw = src_rgb.shape[:2]
    zoom = max(0.5, min(2.0, zoom_pct / 100.0))
    if sw == out_w and sh == out_h and abs(zoom - 1.0) < 0.01:
        return src_rgb
    if fit_mode == "stretch" and abs(zoom - 1.0) < 0.01:
        return cv2.resize(src_rgb, (out_w, out_h), interpolation=cv2.INTER_LINEAR)

    if fit_mode == "stretch":
        base_sx = out_w / float(sw) * zoom
        base_sy = out_h / float(sh) * zoom
    else:
        scale_w = out_w / float(sw)
        scale_h = out_h / float(sh)
        base = max(scale_w, scale_h) if fit_mode == "fill" else min(scale_w, scale_h)
        base_sx = base_sy = base * zoom

    nw = max(1, int(round(sw * base_sx)))
    nh = max(1, int(round(sh * base_sy)))
    resized = cv2.resize(src_rgb, (nw, nh), interpolation=cv2.INTER_LINEAR)

    # Start with chosen background if any side is smaller than output
    if nw < out_w or nh < out_h:
        canvas = _make_background(src_rgb, out_w, out_h, bg_mode)
    else:
        canvas = np.zeros((out_h, out_w, 3), dtype=np.uint8)

    # Center-crop/blit safely for both zoomed-in and zoomed-out cases
    src_x0 = max(0, (nw - out_w) // 2)
    src_y0 = max(0, (nh - out_h) // 2)
    dst_x0 = max(0, (out_w - nw) // 2)
    dst_y0 = max(0, (out_h - nh) // 2)
    copy_w = min(nw - src_x0, out_w - dst_x0)
    copy_h = min(nh - src_y0, out_h - dst_y0)
    canvas[dst_y0 : dst_y0 + copy_h, dst_x0 : dst_x0 + copy_w] = resized[src_y0 : src_y0 + copy_h, src_x0 : src_x0 + copy_w]
    return canvas


class VirtualCamManager:
    """Streams live H.264 frames to OBS Virtual Camera / Unity Capture with live controls."""

    def __init__(
        self,
        on_event: Optional[Callable[[dict[str, Any]], None]] = None,
        get_keyframe: Optional[Callable[[], Optional[bytes]]] = None,
        ffmpeg_path: Optional[str] = None,
    ) -> None:
        self._on_event = on_event
        self._get_keyframe = get_keyframe
        self._ffmpeg = ffmpeg_path or shutil.which("ffmpeg")
        self._lock = threading.Lock()
        self.config: dict[str, Any] = dict(DEFAULT_VCAM_CONFIG)

        self._running = False
        self._cam: Any = None
        self._device_name = ""
        self._backend_used = ""
        self._last_error: Optional[str] = None

        self._thread: Optional[threading.Thread] = None
        self._h264_proc: Optional[subprocess.Popen[bytes]] = None
        self._reader_thread: Optional[threading.Thread] = None
        self._writer_thread: Optional[threading.Thread] = None
        self._in_queue: queue.Queue[Optional[bytes]] = queue.Queue(maxsize=300)
        self._seeded_keyframe = False
        self._need_keyframe = False
        self._last_sps: Optional[bytes] = None

        self._latest_lock = threading.Lock()
        self._latest_src_rgb: Optional[np.ndarray] = None
        self._frozen_rgb: Optional[np.ndarray] = None
        self._last_src_ts = 0.0
        self._src_w = 0
        self._src_h = 0

        self._frames_sent = 0
        self._send_fps = 0.0
        self._fps_counter = 0
        self._fps_win_start = 0.0

    @property
    def running(self) -> bool:
        return self._running

    def _emit(self, evt: dict[str, Any]) -> None:
        if self._on_event:
            try:
                self._on_event(evt)
            except Exception:
                pass

    def status(self) -> dict[str, Any]:
        cams = list_registered_cameras()
        ghostify_cam = next((c for c in cams if "ghostify" in c.lower()), None)
        return {
            "available": HAS_PYVIRTUALCAM and (self._ffmpeg is not None),
            "pyvirtualcam_installed": HAS_PYVIRTUALCAM,
            "ffmpeg_available": self._ffmpeg is not None,
            "ghostify_cam_installed": ghostify_cam is not None,
            "ghostify_cam_name": ghostify_cam or "GhostifyCast Virtual Camera",
            "available_cameras": cams,
            "running": self._running,
            "device": self._device_name or ghostify_cam or ("OBS Virtual Camera" if "OBS Virtual Camera" in cams else "Not installed"),
            "backend": self._backend_used,
            "send_fps": self._send_fps,
            "frames_sent": self._frames_sent,
            "source_size": f"{self._src_w}x{self._src_h}" if self._src_w else "—",
            "has_signal": (time.monotonic() - self._last_src_ts) < 3.0 if self._last_src_ts else False,
            "error": self._last_error,
            "config": dict(self.config),
        }

    def update_config(self, patch: dict[str, Any]) -> dict[str, Any]:
        restart_needed = False
        with self._lock:
            old_w, old_h, old_fps, old_be = (
                self.config["width"],
                self.config["height"],
                self.config["fps"],
                self.config["backend"],
            )
            if "width" in patch:
                self.config["width"] = max(320, min(1920, int(patch["width"])))
            if "height" in patch:
                self.config["height"] = max(240, min(1920, int(patch["height"])))
            if "fps" in patch:
                self.config["fps"] = 60 if int(patch["fps"]) >= 45 else 30
            if "backend" in patch and patch["backend"] in ("auto", "obs", "unitycapture"):
                self.config["backend"] = patch["backend"]
            if "fit" in patch and patch["fit"] in ("fit", "fill", "stretch"):
                self.config["fit"] = patch["fit"]
            if "aspect" in patch and (patch["aspect"] == "auto" or patch["aspect"] in ASPECT_MAP):
                self.config["aspect"] = patch["aspect"]
            if "bg_mode" in patch and patch["bg_mode"] in ("black", "blur", "green", "navy"):
                self.config["bg_mode"] = patch["bg_mode"]
            if "zoom" in patch:
                self.config["zoom"] = max(50, min(200, int(patch["zoom"])))
            for ck in ("crop_top", "crop_bottom", "crop_left", "crop_right"):
                if ck in patch:
                    self.config[ck] = max(0, min(40, int(patch[ck])))
            if "mirror_h" in patch:
                self.config["mirror_h"] = bool(patch["mirror_h"])
            if "flip_v" in patch:
                self.config["flip_v"] = bool(patch["flip_v"])
            if "rotation" in patch:
                rot = int(patch["rotation"]) % 360
                self.config["rotation"] = rot if rot in (0, 90, 180, 270) else 0
            if "paused" in patch:
                paused = bool(patch["paused"])
                self.config["paused"] = paused
                if paused:
                    with self._latest_lock:
                        self._frozen_rgb = self._latest_src_rgb.copy() if self._latest_src_rgb is not None else None
                else:
                    with self._latest_lock:
                        self._frozen_rgb = None
            if "brightness" in patch:
                self.config["brightness"] = max(-100, min(100, int(patch["brightness"])))
            if "contrast" in patch:
                self.config["contrast"] = max(0.5, min(2.0, float(patch["contrast"])))

            if self._running and (
                self.config["width"] != old_w
                or self.config["height"] != old_h
                or self.config["fps"] != old_fps
                or self.config["backend"] != old_be
            ):
                restart_needed = True

        if restart_needed:
            self.stop()
            return self.start()

        self._emit({"type": "vcam_status", "vcam": self.status()})
        return {"ok": True, "vcam": self.status()}

    def start(self, overrides: Optional[dict[str, Any]] = None) -> dict[str, Any]:
        if overrides:
            # Apply without triggering recursive restart
            with self._lock:
                for k, v in overrides.items():
                    if k in self.config:
                        self.config[k] = v

        if not HAS_PYVIRTUALCAM:
            self._last_error = "pyvirtualcam is not installed. Run: pip install pyvirtualcam"
            return {"ok": False, "error": self._last_error, "vcam": self.status()}
        if not self._ffmpeg:
            self._last_error = "FFmpeg is required for virtual camera H.264 decoding."
            return {"ok": False, "error": self._last_error, "vcam": self.status()}

        with self._lock:
            if self._running:
                return {"ok": True, "vcam": self.status()}
            w = int(self.config["width"])
            h = int(self.config["height"])
            fps = int(self.config["fps"])
            be = self.config["backend"]

        # Prefer GhostifyCast Virtual Camera (unitycapture) first so it's easy to identify in OBS/Discord/Zoom
        cam = None
        used_backend = ""
        last_exc: Optional[Exception] = None
        backends = [None] if be == "auto" else [be]
        if be == "auto":
            backends = ["unitycapture", "obs", None]
        for candidate in backends:
            try:
                kwargs: dict[str, Any] = {"width": w, "height": h, "fps": fps, "fmt": pyvirtualcam.PixelFormat.RGB}
                if candidate:
                    kwargs["backend"] = candidate
                cam = pyvirtualcam.Camera(**kwargs)
                used_backend = candidate or "auto"
                break
            except Exception as exc:
                last_exc = exc
                cam = None

        if cam is None:
            self._last_error = f"Could not open virtual camera ({last_exc}). Install/enable OBS Studio Virtual Camera."
            return {"ok": False, "error": self._last_error, "vcam": self.status()}

        self._cam = cam
        self._device_name = getattr(cam, "device", "Virtual Camera")
        self._backend_used = used_backend
        self._last_error = None
        self._running = True
        self._frames_sent = 0
        self._fps_counter = 0
        self._fps_win_start = time.monotonic()
        self._send_fps = 0.0
        self._seeded_keyframe = False
        while not self._in_queue.empty():
            try:
                self._in_queue.get_nowait()
            except queue.Empty:
                break

        self._thread = threading.Thread(target=self._send_loop, args=(w, h, fps), daemon=True, name="VcamSender")
        self._thread.start()

        # Immediately seed cached keyframe if phone is already streaming
        if self._get_keyframe:
            kf = self._get_keyframe()
            if kf:
                self.push_h264(kf, is_key=True)

        self._emit({"type": "vcam_status", "vcam": self.status()})
        self._emit({"type": "log", "message": f"Virtual Camera started: {self._device_name} ({w}x{h} @ {fps} FPS)"})
        return {"ok": True, "vcam": self.status()}

    def stop(self) -> dict[str, Any]:
        if not self._running and self._cam is None:
            return {"ok": True, "vcam": self.status()}
        self._running = False
        try:
            self._in_queue.put_nowait(None)
        except Exception:
            pass
        self._stop_decoder()
        t = self._thread
        self._thread = None
        if t and t.is_alive() and t is not threading.current_thread():
            t.join(timeout=2.0)
        cam = self._cam
        self._cam = None
        if cam is not None:
            try:
                cam.close()
            except Exception:
                pass
        self._device_name = ""
        self._send_fps = 0.0
        self._emit({"type": "vcam_status", "vcam": self.status()})
        self._emit({"type": "log", "message": "Virtual Camera stopped."})
        return {"ok": True, "vcam": self.status()}

    def resync_decoder(self) -> dict[str, Any]:
        """Force-restart the H.264 BMP decoder pipe to immediately fix stale rotation/aspect ratio."""
        self._stop_decoder()
        self._seeded_keyframe = False
        self._need_keyframe = False
        self._last_sps = None
        if self._running and self._get_keyframe:
            kf = self._get_keyframe()
            if kf:
                self.push_h264(kf, is_key=True)
        self._emit({"type": "vcam_status", "vcam": self.status()})
        return {"ok": True, "vcam": self.status()}

    def push_h264(self, chunk: bytes, is_key: bool = False) -> None:
        """Feed live H.264 bytes only while Virtual Camera is running.
        Auto-restarts FFmpeg decoder when SPS changes (prevents portrait-to-landscape squish!)."""
        if not self._running or not chunk:
            return
        if is_key:
            sps = _extract_sps(chunk)
            if sps is not None:
                if self._last_sps is not None and sps != self._last_sps:
                    # Phone rotated or changed resolution! Restart BMP pipe with a fresh queue so no thread steals chunks.
                    self._stop_decoder()
                self._last_sps = sps
        if self._need_keyframe:
            if not is_key:
                return
            self._need_keyframe = False
        if not self._seeded_keyframe:
            if not is_key:
                # Wait for SPS+PPS+IDR so FFmpeg decodes immediately with zero corruption
                if self._get_keyframe:
                    kf = self._get_keyframe()
                    if kf:
                        self._seeded_keyframe = True
                        self._last_sps = _extract_sps(kf)
                        self._start_decoder_if_needed()
                        self._enqueue(kf, is_key=True)
                        self._enqueue(chunk, is_key=False)
                return
            self._seeded_keyframe = True
        self._start_decoder_if_needed()
        self._enqueue(chunk, is_key=is_key)

    def _enqueue(self, chunk: bytes, is_key: bool = False) -> None:
        q = self._in_queue
        try:
            q.put_nowait(chunk)
        except queue.Full:
            # NEVER drop a single delta P-frame mid-GOP (causes purple/green macroblock smearing!).
            # Flush stale frames and resync cleanly on the next IDR keyframe instead.
            while not q.empty():
                try:
                    q.get_nowait()
                except queue.Empty:
                    break
            if is_key:
                try:
                    q.put_nowait(chunk)
                except Exception:
                    pass
                self._need_keyframe = False
            else:
                self._need_keyframe = True

    def _start_decoder_if_needed(self) -> None:
        with self._lock:
            if not self._running:
                return
            if self._h264_proc and self._h264_proc.poll() is None:
                return
            # High-quality MJPEG pipe is ~50x smaller than raw BMP (eliminates pipe stalls & P-frame drops!)
            # while still handling dynamic portrait <-> landscape rotation cleanly.
            cmd = [
                self._ffmpeg or "ffmpeg",
                "-loglevel", "error",
                "-flags", "low_delay",
                "-threads", "auto",
                "-f", "h264",
                "-i", "pipe:0",
                "-f", "image2pipe",
                "-vcodec", "mjpeg",
                "-q:v", "2",
                "pipe:1",
            ]
            try:
                proc = subprocess.Popen(
                    cmd,
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                    bufsize=0,
                    creationflags=NO_WINDOW,
                )
            except Exception as exc:
                self._last_error = f"FFmpeg decode error: {exc}"
                return
            proc_q: queue.Queue[Optional[bytes]] = queue.Queue(maxsize=300)
            self._in_queue = proc_q
            self._h264_proc = proc
            self._writer_thread = threading.Thread(target=self._writer_loop, args=(proc, proc_q), daemon=True, name="VcamDecIn")
            self._reader_thread = threading.Thread(target=self._reader_loop, args=(proc,), daemon=True, name="VcamDecOut")
            self._writer_thread.start()
            self._reader_thread.start()

    def _stop_decoder(self) -> None:
        with self._lock:
            proc = self._h264_proc
            old_q = self._in_queue
            self._h264_proc = None
            self._in_queue = queue.Queue(maxsize=300)
        try:
            old_q.put_nowait(None)
        except Exception:
            pass
        if proc and proc.poll() is None:
            try:
                if proc.stdin:
                    proc.stdin.close()
                proc.terminate()
                proc.wait(timeout=1.5)
            except Exception:
                try:
                    proc.kill()
                except Exception:
                    pass

    def _writer_loop(self, proc: subprocess.Popen[bytes], proc_q: queue.Queue[Optional[bytes]]) -> None:
        while self._running and proc.poll() is None:
            try:
                chunk = proc_q.get(timeout=0.3)
            except queue.Empty:
                continue
            if chunk is None:
                break
            try:
                if proc.stdin:
                    proc.stdin.write(chunk)
                    proc.stdin.flush()
            except Exception:
                break

    def _reader_loop(self, proc: subprocess.Popen[bytes]) -> None:
        """Read crisp MJPEG frames from FFmpeg pipe (~50x faster than raw BMP, dynamic rotation safe)."""
        buf = bytearray()
        SOI = b"\xff\xd8"
        EOI = b"\xff\xd9"
        stdout = proc.stdout
        if not stdout:
            return
        while self._running and proc.poll() is None:
            try:
                data = stdout.read(32768)
                if not data:
                    break
                buf.extend(data)
                # Keep only the latest complete JPEG if multiple arrived at once (ultra-low latency!)
                latest_jpg: Optional[bytes] = None
                while True:
                    start = buf.find(SOI)
                    if start == -1:
                        buf.clear()
                        break
                    end = buf.find(EOI, start + 2)
                    if end == -1:
                        if start > 0:
                            del buf[:start]
                        break
                    latest_jpg = bytes(buf[start : end + 2])
                    del buf[: end + 2]
                if latest_jpg:
                    arr = np.frombuffer(latest_jpg, dtype=np.uint8)
                    bgr = cv2.imdecode(arr, cv2.IMREAD_COLOR)
                    if bgr is not None:
                        rgb = cv2.cvtColor(bgr, cv2.COLOR_BGR2RGB)
                        with self._latest_lock:
                            self._latest_src_rgb = rgb
                            self._src_h, self._src_w = rgb.shape[:2]
                            self._last_src_ts = time.monotonic()
            except Exception:
                break

    def _apply_controls(self, rgb: np.ndarray, cfg: dict[str, Any], out_w: int, out_h: int) -> np.ndarray:
        frame = _crop_frame(
            rgb,
            int(cfg.get("crop_top", 0)),
            int(cfg.get("crop_bottom", 0)),
            int(cfg.get("crop_left", 0)),
            int(cfg.get("crop_right", 0)),
        )
        frame = _apply_aspect_override(frame, str(cfg.get("aspect", "auto")))

        rot = cfg["rotation"]
        if rot == 90:
            frame = cv2.rotate(frame, cv2.ROTATE_90_CLOCKWISE)
        elif rot == 180:
            frame = cv2.rotate(frame, cv2.ROTATE_180)
        elif rot == 270:
            frame = cv2.rotate(frame, cv2.ROTATE_90_COUNTERCLOCKWISE)

        if cfg["mirror_h"] and cfg["flip_v"]:
            frame = cv2.flip(frame, -1)
        elif cfg["mirror_h"]:
            frame = cv2.flip(frame, 1)
        elif cfg["flip_v"]:
            frame = cv2.flip(frame, 0)

        frame = _fit_frame(
            frame,
            out_w,
            out_h,
            cfg["fit"],
            zoom_pct=int(cfg.get("zoom", 100)),
            bg_mode=str(cfg.get("bg_mode", "black")),
        )

        b = cfg["brightness"]
        c = cfg["contrast"]
        if b != 0 or abs(c - 1.0) > 0.01:
            frame = cv2.convertScaleAbs(frame, alpha=float(c), beta=float(b))
        return np.ascontiguousarray(frame)

    def _send_loop(self, out_w: int, out_h: int, fps: int) -> None:
        standby = _make_standby_frame(out_w, out_h)
        while self._running and self._cam is not None:
            with self._lock:
                cfg = dict(self.config)
            with self._latest_lock:
                if cfg["paused"] and self._frozen_rgb is not None:
                    src = self._frozen_rgb
                elif self._latest_src_rgb is not None and (time.monotonic() - self._last_src_ts) < 5.0:
                    src = self._latest_src_rgb
                else:
                    src = None

            if src is not None:
                out_frame = self._apply_controls(src, cfg, out_w, out_h)
            else:
                out_frame = standby

            try:
                self._cam.send(out_frame)
                self._cam.sleep_until_next_frame()
            except Exception as exc:
                self._last_error = str(exc)
                self._running = False
                break

            self._frames_sent += 1
            self._fps_counter += 1
            now = time.monotonic()
            if now - self._fps_win_start >= 1.0:
                self._send_fps = round(self._fps_counter / (now - self._fps_win_start), 1)
                self._fps_counter = 0
                self._fps_win_start = now
                self._emit({"type": "vcam_status", "vcam": self.status()})
