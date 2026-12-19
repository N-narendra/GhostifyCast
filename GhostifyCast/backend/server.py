"""
GhostifyCast local HTTP + WebSocket orchestration server.

Serves the Mirract-inspired GUI on 127.0.0.1 and bridges:
  - USB Debug (ADB / scrcpy)
  - USB No-Debug (AOA + companion APK)
  - Wi-Fi Cast (UDP discovery + TCP 8-byte framed stream + FFmpeg decode)
  - Windows USB/Android Driver Inspector
"""

from __future__ import annotations

import asyncio
import json
import os
import shutil
import subprocess
import sys
import threading
import time
from datetime import datetime
from pathlib import Path
from typing import Any, Optional

from aiohttp import WSMsgType, web

from .driver_manager import scan_usb_drivers
from .protocol import AUDIO_BITS_PER_SAMPLE, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE
from .scrcpy_manager import ScrcpyManager
from .usb_aoa import UsbAoaManager
from .virtual_cam import VirtualCamManager
from .wifi_server import DISCOVERY_PORT, H264DecoderPipe, STREAM_PORT, WifiStreamServer, get_local_ips

# Binary WebSocket message tags
WS_TAG_VIDEO_JPEG = b"\x01"      # Legacy JPEG fallback
WS_TAG_AUDIO_PCM = b"\x02"       # 44.1 kHz stereo s16le PCM
WS_TAG_H264_KEY = b"\x03"        # Raw H.264 Annex-B (SPS/PPS/IDR) -> WebCodecs GPU
WS_TAG_H264_DELTA = b"\x04"      # Raw H.264 Annex-B (P-frame) -> WebCodecs GPU

APP_VERSION = "1.2.6"

DEFAULT_SETTINGS: dict[str, Any] = {
    "theme": "light",
    "resolution": 1920,
    "fps": 60,
    "bitrate_mbps": 16,
    "enable_audio": True,
    "stay_awake": True,
    "turn_screen_off": False,
    "always_on_top": False,
    "scrcpy_dir": "",
    "aoa_profile": "ghostifycast",
    "mirror_mode": "adb",
    "video_codec": "h264",
    "setup_completed": False,
    "terms_accepted": False,
    "terms_accepted_at": "",
    "update_manifest_url": "",
}


class GhostifyApp:
    def __init__(self, base_dir: Path, http_port: int = 53542) -> None:
        self.base_dir = base_dir
        self.ui_dir = base_dir / "ui"
        self.captures_dir = base_dir / "captures"
        self.captures_dir.mkdir(parents=True, exist_ok=True)
        self.settings_path = base_dir / "settings.json"
        self.http_port = http_port

        self.settings = self._load_settings()
        self.scrcpy = ScrcpyManager(base_dir, on_event=self._on_backend_event)
        self.scrcpy.custom_dir = self.settings.get("scrcpy_dir", "")

        self._loop: Optional[asyncio.AbstractEventLoop] = None
        self._ws_clients: set[web.WebSocketResponse] = set()
        self._logs: list[dict[str, str]] = []
        self._state: dict[str, Any] = {
            "streaming": False,
            "mode": None,
            "device": None,
            "width": 0,
            "height": 0,
            "fps": 0.0,
            "latency_ms": 0,
            "audio_rate": AUDIO_SAMPLE_RATE,
            "audio_ch": AUDIO_CHANNELS,
            "codec": "H.264",
            "temp_c": None,
            "battery_pct": None,
            "charging": False,
            "recording": False,
            "record_file": None,
        }
        self._fps_counter = 0
        self._fps_window_start = time.monotonic()
        self._last_frame_ts = 0.0
        self._last_audio_ts = 0.0

        self.decoder = H264DecoderPipe(
            on_jpeg=self._on_decoded_jpeg,
            on_log=lambda m: self._log(m, level="error"),
        )
        self.vcam = VirtualCamManager(
            on_event=self._on_backend_event,
            get_keyframe=self.decoder.get_cached_keyframe,
        )
        self.aoa = UsbAoaManager(
            on_video=self._on_video_h264,
            on_audio=self._on_audio_pcm,
            on_event=self._on_backend_event,
        )
        self.aoa.set_profile(self.settings.get("aoa_profile", "ghostifycast"))
        self.aoa.set_stay_awake(bool(self.settings.get("stay_awake", True)))
        self._apply_windows_stay_awake(bool(self.settings.get("stay_awake", True)))

        self.wifi = WifiStreamServer(
            on_video=self._on_video_h264,
            on_audio=self._on_audio_pcm,
            on_event=self._on_backend_event,
            discovery_port=DISCOVERY_PORT,
            stream_port=STREAM_PORT,
        )
        self._sync_wifi_config()

        self._runner: Optional[web.AppRunner] = None
        self._update_runner: Optional[web.AppRunner] = None
        self._thread: Optional[threading.Thread] = None
        self._ready_evt = threading.Event()
        self.actual_port = http_port
        self._pending_update: Optional[dict[str, Any]] = None
        self._last_notified_update_ver: str = ""

    def _load_settings(self) -> dict[str, Any]:
        merged = dict(DEFAULT_SETTINGS)
        if self.settings_path.is_file():
            try:
                loaded = json.loads(self.settings_path.read_text(encoding="utf-8"))
                if isinstance(loaded, dict):
                    merged.update(loaded)
            except Exception:
                pass
        return merged

    def _save_settings(self) -> None:
        self.settings_path.write_text(json.dumps(self.settings, indent=2), encoding="utf-8")

    @staticmethod
    def _apply_windows_stay_awake(enabled: bool) -> None:
        """Prevent Windows PC display & system from sleeping while Stay Awake is enabled."""
        if sys.platform != "win32":
            return
        try:
            import ctypes
            ES_CONTINUOUS = 0x80000000
            ES_SYSTEM_REQUIRED = 0x00000001
            ES_DISPLAY_REQUIRED = 0x00000002
            flags = ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED if enabled else ES_CONTINUOUS
            ctypes.windll.kernel32.SetThreadExecutionState(flags)
        except Exception:
            pass

    def _sync_wifi_config(self) -> None:
        res = int(self.settings.get("resolution", 1280))
        self.wifi.config = {
            "width": res if res > 0 else 1080,
            "height": int(round((res if res > 0 else 1080) * 16 / 9)),
            "density_dpi": 420,
            "fps": int(self.settings.get("fps", 60)),
            "bitrate": int(self.settings.get("bitrate_mbps", 8)) * 1_000_000,
            "enable_audio": bool(self.settings.get("enable_audio", True)),
        }

    def _log(self, msg: str, level: str = "info") -> None:
        entry = {"time": datetime.now().strftime("%H:%M:%S"), "level": level, "message": msg}
        self._logs.append(entry)
        if len(self._logs) > 200:
            del self._logs[:-200]
        self._schedule_json({"type": "log", "entry": entry})

    def _schedule_json(self, payload: dict[str, Any]) -> None:
        loop = self._loop
        if loop and not loop.is_closed() and self._ws_clients:
            asyncio.run_coroutine_threadsafe(self._broadcast_text(json.dumps(payload)), loop)

    def _schedule_binary(self, payload: bytes) -> None:
        loop = self._loop
        if loop and not loop.is_closed() and self._ws_clients:
            try:
                running = asyncio.get_running_loop()
            except RuntimeError:
                running = None
            if running is loop:
                loop.create_task(self._broadcast_bytes(payload))
            else:
                asyncio.run_coroutine_threadsafe(self._broadcast_bytes(payload), loop)

    async def _broadcast_text(self, text: str) -> None:
        dead = []
        for ws in list(self._ws_clients):
            try:
                await ws.send_str(text)
            except Exception:
                dead.append(ws)
        for ws in dead:
            self._ws_clients.discard(ws)

    async def _broadcast_bytes(self, data: bytes) -> None:
        dead = []
        for ws in list(self._ws_clients):
            try:
                await ws.send_bytes(data)
            except Exception:
                dead.append(ws)
        for ws in dead:
            self._ws_clients.discard(ws)

    # ---- Stream callbacks ----
    def _on_video_h264(self, payload: bytes, is_keyframe: bool) -> None:
        now = time.monotonic()
        if self._last_frame_ts > 0:
            delta_ms = (now - self._last_frame_ts) * 1000.0
            # Track smooth EWMA inter-frame ms (ignores rare 1s idle pauses)
            if delta_ms < 250.0:
                prev = self._state.get("latency_ms") or delta_ms
                self._state["latency_ms"] = max(1, int(round(prev * 0.7 + delta_ms * 0.3)))
        self._last_frame_ts = now
        self._state["streaming"] = True

        # Detect SPS/IDR directly so WebCodecs can sync immediately
        has_sps_or_idr = is_keyframe or (b"\x00\x00\x00\x01\x67" in payload) or (b"\x00\x00\x00\x01\x65" in payload) or (
            b"\x00\x00\x01\x67" in payload
        ) or (b"\x00\x00\x01\x65" in payload) or (
            len(payload) > 4 and (payload[4] & 0x1F) in (5, 7, 8)
        )
        tag = WS_TAG_H264_KEY if has_sps_or_idr else WS_TAG_H264_DELTA

        # Cache latest SPS/PPS/IDR for instant mid-stream recording & screenshot fallback
        if has_sps_or_idr:
            self.decoder.cache_h264(payload)

        # Send raw H.264 straight to WebView2 GPU VideoDecoder (zero CPU JPEG re-encode!)
        self._schedule_binary(tag + payload)

        # Feed buffered H.264 recorder only when recording is active (zero overhead otherwise)
        if self._state.get("recording"):
            self.decoder.push_record_only(payload, is_key=has_sps_or_idr)

        # Feed OBS / Virtual Camera only when active (zero overhead otherwise)
        if self.vcam.running:
            self.vcam.push_h264(payload, is_key=has_sps_or_idr)

        # Update FPS counter from real incoming H.264 video packets
        self._fps_counter += 1
        elapsed = now - self._fps_window_start
        if elapsed >= 0.5:
            self._state["fps"] = round(self._fps_counter / elapsed, 1)
            self._fps_counter = 0
            self._fps_window_start = now
            self._schedule_json({"type": "telemetry", "state": self._state})

    def _on_decoded_jpeg(self, jpeg: bytes) -> None:
        self._fps_counter += 1
        if self.decoder.frames_decoded == 1:
            self._log(f"FFmpeg decoded FIRST JPEG ({len(jpeg)} bytes)!")
        now = time.monotonic()
        elapsed = now - self._fps_window_start
        if elapsed >= 0.5:
            self._state["fps"] = round(self._fps_counter / elapsed, 1)
            self._fps_counter = 0
            self._fps_window_start = now
            self._schedule_json({"type": "telemetry", "state": self._state})
        self._schedule_binary(WS_TAG_VIDEO_JPEG + jpeg)

    def _on_audio_pcm(self, pcm: bytes) -> None:
        if self._state.get("recording"):
            self.decoder.push_record_audio(pcm)
        if not self.settings.get("enable_audio", True):
            return
        self._last_audio_ts = time.monotonic()
        self._schedule_binary(WS_TAG_AUDIO_PCM + pcm)

    def _on_backend_event(self, evt: dict[str, Any]) -> None:
        etype = evt.get("type")
        if etype == "connected":
            self._state["streaming"] = True
            self._state["mode"] = evt.get("mode")
            self._state["device"] = evt.get("device")
            self._log(f"Connected: {(evt.get('device') or {}).get('name', 'Android')} ({evt.get('mode')})")
            self._schedule_json({"type": "state", "state": self._state})
        elif etype == "disconnected":
            if self._state.get("recording"):
                self.decoder.stop_recording()
                self._state["recording"] = False
                self._state["record_file"] = None
            self._state["streaming"] = False
            self._state["fps"] = 0.0
            self._state["latency_ms"] = 0
            self._state["device"] = None
            self._state["mode"] = None
            self._state["width"] = 0
            self._state["height"] = 0
            self._state["temp_c"] = None
            self._state["battery_pct"] = None
            self._state["charging"] = False
            self.decoder.stop()
            self._log("Device disconnected.")
            self._schedule_json({"type": "state", "state": self._state})
        elif etype == "resolution":
            self._state["width"] = evt["width"]
            self._state["height"] = evt["height"]
            self._log(f"Stream resolution: {evt['width']}x{evt['height']}")
            self._schedule_json({"type": "telemetry", "state": self._state})
        elif etype == "device_temp":
            self._state["temp_c"] = evt.get("temp_c")
            self._state["battery_pct"] = evt.get("battery")
            self._state["charging"] = bool(evt.get("charging", False))
            self._schedule_json({"type": "telemetry", "state": self._state})
        elif etype == "phone_info":
            info = evt.get("info") or {}
            if self._state.get("device"):
                self._state["device"]["name"] = info.get("name", self._state["device"].get("name"))
                self._state["device"]["model_version"] = info.get("model_version", "")
            self._schedule_json({"type": "state", "state": self._state})
        elif etype == "error":
            self._log(evt.get("message", "Unknown error"), level="error")
            self._schedule_json({"type": "toast", "level": "error", "message": evt.get("message", "Error")})
        elif etype == "status":
            self._log(evt.get("message", ""))
            self._schedule_json({"type": "toast", "level": "info", "message": evt.get("message", "")})
        elif etype == "scrcpy_started":
            self._state["streaming"] = True
            self._state["mode"] = "scrcpy"
            self._state["codec"] = self.settings.get("video_codec", "h264").upper()
            self._state["device"] = {"id": evt["serial"], "name": evt["serial"], "mode": "scrcpy"}
            self._log(f"{evt.get('version', 'scrcpy')} launched for {evt['serial']} (PID {evt.get('pid')})")
            self._schedule_json({"type": "state", "state": self._state})
        elif etype == "scrcpy_stopped":
            if self._state.get("mode") == "scrcpy":
                self._state["streaming"] = False
                self._state["mode"] = None
                self._state["device"] = None
            err = evt.get("error")
            if err:
                self._log(f"scrcpy exited ({evt.get('returncode')}): {err}", level="error")
                self._schedule_json({"type": "toast", "level": "error", "message": f"scrcpy error: {err[:160]}"})
            else:
                self._log(f"scrcpy closed for {evt.get('serial')}")
            self._schedule_json({"type": "state", "state": self._state})
        elif etype == "vcam_status":
            self._schedule_json({"type": "vcam", "vcam": evt.get("vcam")})
        elif etype == "log":
            self._log(evt.get("message", ""))

    # ---- HTTP handlers ----
    def _build_app(self) -> web.Application:
        app = web.Application(client_max_size=32 * 1024 * 1024)
        app.router.add_get("/ws", self._handle_ws)
        app.router.add_get("/api/state", self._api_state)
        app.router.add_get("/api/drivers", self._api_drivers)
        app.router.add_get("/api/adb/devices", self._api_adb_devices)
        app.router.add_post("/api/adb/pair", self._api_adb_pair)
        app.router.add_post("/api/adb/connect", self._api_adb_connect)
        app.router.add_post("/api/adb/tcpip", self._api_adb_tcpip)
        app.router.add_post("/api/adb/switch_wifi", self._api_adb_switch_wifi)
        app.router.add_post("/api/scrcpy/start", self._api_scrcpy_start)
        app.router.add_post("/api/scrcpy/stop", self._api_scrcpy_stop)
        app.router.add_post("/api/scrcpy/screenshot", self._api_scrcpy_screenshot)
        app.router.add_post("/api/aoa/switch", self._api_aoa_switch)
        app.router.add_post("/api/aoa/start", self._api_aoa_start)
        app.router.add_post("/api/aoa/stop", self._api_aoa_stop)
        app.router.add_post("/api/wifi/prompt", self._api_wifi_prompt)
        app.router.add_post("/api/stream/screenshot", self._api_screenshot)
        app.router.add_post("/api/stream/record", self._api_record)
        app.router.add_post("/api/stream/selftest", self._api_selftest)
        app.router.add_get("/api/vcam/status", self._api_vcam_status)
        app.router.add_post("/api/vcam/start", self._api_vcam_start)
        app.router.add_post("/api/vcam/stop", self._api_vcam_stop)
        app.router.add_post("/api/vcam/config", self._api_vcam_config)
        app.router.add_post("/api/vcam/resync", self._api_vcam_resync)
        app.router.add_post("/api/vcam/install", self._api_vcam_install)
        app.router.add_get("/api/setup/status", self._api_setup_status)
        app.router.add_get("/api/app/update/check", self._api_app_update_check)
        app.router.add_post("/api/app/update/open", self._api_app_update_open)
        app.router.add_get("/api/captures", self._api_captures)
        app.router.add_post("/api/settings", self._api_settings_update)
        app.router.add_post("/api/stay_awake", self._api_stay_awake)
        app.router.add_post("/api/open_folder", self._api_open_folder)
        app.router.add_get("/captures/{filename}", self._serve_capture)
        app.router.add_get("/", self._serve_index)
        app.router.add_static("/ui/", path=self.ui_dir, name="ui")
        return app

    async def _serve_index(self, _req: web.Request) -> web.FileResponse:
        return web.FileResponse(self.ui_dir / "index.html")

    async def _serve_capture(self, req: web.Request) -> web.StreamResponse:
        name = Path(req.match_info["filename"]).name
        fp = self.captures_dir / name
        if not fp.is_file():
            return web.Response(status=404, text="Not found")
        return web.FileResponse(fp)

    async def _handle_ws(self, req: web.Request) -> web.WebSocketResponse:
        # Disable per-message compression & Nagle's algorithm for minimum WS latency
        ws = web.WebSocketResponse(max_msg_size=16 * 1024 * 1024, compress=False)
        await ws.prepare(req)
        try:
            sock = req.transport.get_extra_info("socket") if req.transport else None
            if sock is not None:
                import socket as _sock
                sock.setsockopt(_sock.IPPROTO_TCP, _sock.TCP_NODELAY, 1)
        except Exception:
            pass
        self._ws_clients.add(ws)
        await ws.send_str(json.dumps({"type": "state", "state": self._state}))
        if self._pending_update:
            await ws.send_str(json.dumps({"type": "app_update_available", "update": self._pending_update}))
        try:
            async for msg in ws:
                if msg.type == WSMsgType.TEXT:
                    if msg.data == "ping":
                        await ws.send_str(json.dumps({"type": "pong", "ts": time.time()}))
        finally:
            self._ws_clients.discard(ws)
        return ws

    async def _api_state(self, _req: web.Request) -> web.Response:
        apk, apk_code, apk_name = self._find_latest_apk()
        return web.json_response({
            "version": APP_VERSION,
            "state": self._state,
            "settings": self.settings,
            "network": {
                "ips": get_local_ips(),
                "discovery_port": DISCOVERY_PORT,
                "stream_port": STREAM_PORT,
                "update_port": 53543,
                "latest_apk": apk.name if apk else None,
                "latest_apk_version": apk_name if apk else None,
                "latest_apk_code": apk_code,
                "http_port": self.actual_port,
            },
            "tools": {
                "ffmpeg_available": self.decoder.available,
                "ffmpeg_path": shutil.which("ffmpeg"),
                **self.scrcpy.status(),
            },
            "aoa": self.aoa.capabilities(),
            "vcam": self.vcam.status(),
            "audio": {
                "sample_rate": AUDIO_SAMPLE_RATE,
                "channels": AUDIO_CHANNELS,
                "bits": AUDIO_BITS_PER_SAMPLE,
            },
            "logs": self._logs[-40:],
        })

    async def _api_drivers(self, _req: web.Request) -> web.Response:
        loop = asyncio.get_running_loop()
        data = await loop.run_in_executor(None, scan_usb_drivers)
        return web.json_response(data)

    async def _api_adb_devices(self, _req: web.Request) -> web.Response:
        loop = asyncio.get_running_loop()
        data = await loop.run_in_executor(None, self.scrcpy.list_devices)
        return web.json_response(data)

    async def _api_adb_pair(self, req: web.Request) -> web.Response:
        body = await req.json()
        res = await asyncio.get_running_loop().run_in_executor(
            None, self.scrcpy.wifi_pair, body.get("host_port", ""), body.get("code", "")
        )
        self._log(f"ADB pair {body.get('host_port')}: {res['output']}")
        return web.json_response(res)

    async def _api_adb_connect(self, req: web.Request) -> web.Response:
        body = await req.json()
        res = await asyncio.get_running_loop().run_in_executor(
            None, self.scrcpy.wifi_connect, body.get("host_port", "")
        )
        self._log(f"ADB connect {body.get('host_port')}: {res['output']}")
        return web.json_response(res)

    async def _api_adb_tcpip(self, req: web.Request) -> web.Response:
        body = await req.json()
        res = await asyncio.get_running_loop().run_in_executor(
            None, self.scrcpy.enable_tcpip, body.get("serial", ""), int(body.get("port", 5555))
        )
        self._log(f"ADB tcpip {body.get('serial')}: {res['output']}")
        return web.json_response(res)

    async def _api_adb_switch_wifi(self, req: web.Request) -> web.Response:
        body = await req.json()
        res = await asyncio.get_running_loop().run_in_executor(
            None, self.scrcpy.switch_usb_to_wifi, body.get("serial", ""), int(body.get("port", 5555))
        )
        self._log(f"USB->Wi-Fi {body.get('serial')}: {res['output']}")
        return web.json_response(res)

    async def _api_scrcpy_screenshot(self, req: web.Request) -> web.Response:
        body = await req.json()
        serial = body.get("serial") or (self._state.get("device") or {}).get("id", "")
        if not serial:
            return web.json_response({"ok": False, "error": "No ADB device selected."})
        name = f"ghostify_{datetime.now().strftime('%Y%m%d_%H%M%S')}.png"
        fp = self.captures_dir / name
        res = await asyncio.get_running_loop().run_in_executor(
            None, self.scrcpy.capture_screenshot, serial, fp
        )
        if res.get("ok"):
            res["url"] = f"/captures/{name}"
            self._log(f"Screenshot saved: {name}")
        return web.json_response(res)

    async def _api_scrcpy_start(self, req: web.Request) -> web.Response:
        body = await req.json()
        serial = body.get("serial", "")
        if not serial:
            return web.json_response({"ok": False, "error": "No device serial selected."})
        rec_path = None
        if body.get("record"):
            rec_path = str(self.captures_dir / f"ghostify_{datetime.now().strftime('%Y%m%d_%H%M%S')}.mp4")
        res = self.scrcpy.start_scrcpy(
            serial=serial,
            max_size=int(self.settings.get("resolution", 1280)),
            max_fps=int(self.settings.get("fps", 60)),
            bit_rate=f"{int(self.settings.get('bitrate_mbps', 8))}M",
            audio=bool(self.settings.get("enable_audio", True)),
            stay_awake=bool(self.settings.get("stay_awake", True)),
            turn_screen_off=bool(self.settings.get("turn_screen_off", False)),
            always_on_top=bool(self.settings.get("always_on_top", False)),
            video_codec=str(self.settings.get("video_codec", "h264")),
            record_path=rec_path,
        )
        if res.get("ok"):
            self._log(f"Started scrcpy for {serial}")
        else:
            self._log(res.get("error", "scrcpy failed"), level="error")
        return web.json_response(res)

    async def _api_scrcpy_stop(self, req: web.Request) -> web.Response:
        body = await req.json()
        serial = body.get("serial", "")
        if serial:
            return web.json_response(self.scrcpy.stop_scrcpy(serial))
        self.scrcpy.stop_all()
        return web.json_response({"ok": True})

    async def _api_aoa_switch(self, req: web.Request) -> web.Response:
        body = await req.json()
        vid = int(str(body.get("vid", "0")), 16)
        pid = int(str(body.get("pid", "0")), 16)
        profile = body.get("profile") or self.settings.get("aoa_profile", "ghostifycast")
        res = await asyncio.get_running_loop().run_in_executor(
            None, self.aoa.switch_to_accessory, vid, pid, profile
        )
        self._log(res.get("message") or res.get("error") or "AOA switch attempted")
        return web.json_response(res)

    async def _api_aoa_start(self, _req: web.Request) -> web.Response:
        res = self.aoa.start_stream(
            width=self.wifi.config["width"],
            height=self.wifi.config["height"],
            density_dpi=self.wifi.config["density_dpi"],
            fps=self.wifi.config["fps"],
            bitrate=self.wifi.config["bitrate"],
            enable_audio=self.wifi.config["enable_audio"],
        )
        if not res.get("ok"):
            self._log(res.get("error", "AOA start failed"), level="error")
        return web.json_response(res)

    async def _api_aoa_stop(self, _req: web.Request) -> web.Response:
        self.aoa.stop_stream()
        return web.json_response({"ok": True})

    async def _api_wifi_prompt(self, _req: web.Request) -> web.Response:
        """Broadcast a UDP wake/prompt packet (53544) so the phone pops up the Start Mirroring dialog automatically."""
        import socket as _sock
        ips = get_local_ips()
        host_ip = ips[0] if ips else ""
        msg = json.dumps({"cmd": "START_WIFI_CAST", "host": host_ip, "port": STREAM_PORT}).encode("utf-8")
        try:
            ds = _sock.socket(_sock.AF_INET, _sock.SOCK_DGRAM)
            ds.setsockopt(_sock.SOL_SOCKET, _sock.SO_BROADCAST, 1)
            ds.sendto(msg, ("255.255.255.255", 53544))
            # Also send to subnet broadcast for routers that filter 255.255.255.255
            for ip in ips:
                parts = ip.split(".")
                if len(parts) == 4:
                    bcast = ".".join(parts[:3] + ["255"])
                    try:
                        ds.sendto(msg, (bcast, 53544))
                    except Exception:
                        pass
            ds.close()
            self._log(f"Sent Wi-Fi start prompt to phone (UDP 53544 → {host_ip}).")
            return web.json_response({"ok": True, "host": host_ip})
        except Exception as exc:
            return web.json_response({"ok": False, "error": str(exc)})

    # ---- Virtual Camera (OBS / Discord / Zoom / Teams) ----
    async def _api_vcam_status(self, _req: web.Request) -> web.Response:
        return web.json_response({"ok": True, "vcam": self.vcam.status()})

    async def _api_vcam_start(self, req: web.Request) -> web.Response:
        try:
            body = await req.json()
        except Exception:
            body = {}
        overrides = body if isinstance(body, dict) and body else None
        res = await asyncio.get_running_loop().run_in_executor(None, self.vcam.start, overrides)
        if not res.get("ok"):
            self._log(res.get("error", "Virtual Camera failed"), level="error")
        return web.json_response(res)

    async def _api_vcam_stop(self, _req: web.Request) -> web.Response:
        res = await asyncio.get_running_loop().run_in_executor(None, self.vcam.stop)
        return web.json_response(res)

    async def _api_vcam_config(self, req: web.Request) -> web.Response:
        try:
            body = await req.json()
        except Exception:
            body = {}
        if not isinstance(body, dict):
            return web.json_response({"ok": False, "error": "Invalid config"})
        res = await asyncio.get_running_loop().run_in_executor(None, self.vcam.update_config, body)
        return web.json_response(res)

    async def _api_vcam_resync(self, _req: web.Request) -> web.Response:
        res = await asyncio.get_running_loop().run_in_executor(None, self.vcam.resync_decoder)
        return web.json_response(res)

    async def _api_setup_status(self, _req: web.Request) -> web.Response:
        loop = asyncio.get_running_loop()
        aoa_caps = self.aoa.capabilities()
        vcam_st = self.vcam.status()
        scrcpy_st = self.scrcpy.status()
        drivers = await loop.run_in_executor(None, scan_usb_drivers)
        summary = drivers.get("summary", {}) if isinstance(drivers, dict) else {}
        apk, apk_code, apk_name = self._find_latest_apk()
        ips = get_local_ips()
        primary_ip = ips[0] if ips else "127.0.0.1"
        return web.json_response({
            "ok": True,
            "setup_completed": bool(self.settings.get("setup_completed", False)),
            "checks": {
                "aoa_backend": bool(aoa_caps.get("libusb_ready")),
                "aoa_note": aoa_caps.get("note", ""),
                "ffmpeg": bool(self.decoder.available),
                "vcam_python": bool(vcam_st.get("pyvirtualcam_installed")),
                "vcam_named": bool(vcam_st.get("ghostify_cam_installed")),
                "vcam_device": vcam_st.get("device", ""),
                "scrcpy": bool(scrcpy_st.get("scrcpy_available")),
                "adb": bool(scrcpy_st.get("adb_available")),
                "android_usb_count": int(summary.get("android_candidates", 0)),
                "aoa_ready_count": int(summary.get("aoa_ready", 0)),
            },
            "apk": {
                "name": apk.name if apk else None,
                "version": apk_name if apk else None,
                "code": apk_code,
                "url": f"http://{primary_ip}:53543/",
            },
        })

    @staticmethod
    def _parse_semver(ver: str) -> tuple[int, ...]:
        import re as _re
        nums = [int(x) for x in _re.findall(r"\d+", ver or "0")]
        while len(nums) < 3:
            nums.append(0)
        return tuple(nums[:3])

    async def _fetch_windows_update_info(self, url: str) -> dict[str, Any]:
        import urllib.request as _ureq
        def _fetch() -> dict[str, Any]:
            r = _ureq.Request(url, headers={"User-Agent": f"GhostifyCast/{APP_VERSION}"})
            with _ureq.urlopen(r, timeout=6) as resp:
                return json.loads(resp.read().decode("utf-8"))
        data = await asyncio.get_running_loop().run_in_executor(None, _fetch)
        remote_ver = str(data.get("version") or data.get("versionName") or data.get("tag_name") or "").lstrip("vV").strip()
        dl_url = str(data.get("downloadUrl") or data.get("html_url") or "").strip()
        notes = str(data.get("notes") or data.get("body") or "Bug fixes and improvements.").strip()
        if not remote_ver:
            return {"ok": False, "error": "Manifest is missing a 'version' field."}
        avail = self._parse_semver(remote_ver) > self._parse_semver(APP_VERSION)
        return {
            "ok": True,
            "configured": True,
            "current_version": APP_VERSION,
            "remote_version": remote_ver,
            "update_available": avail,
            "download_url": dl_url,
            "notes": notes[:400],
            "message": f"Update v{remote_ver} available!" if avail else f"Up to date (v{APP_VERSION})",
        }

    async def _api_app_update_check(self, req: web.Request) -> web.Response:
        url = (req.query.get("url") or self.settings.get("update_manifest_url") or "").strip()
        if not url:
            return web.json_response({
                "ok": True,
                "configured": False,
                "current_version": APP_VERSION,
                "update_available": False,
                "message": "You are on v" + APP_VERSION + ". Add an update manifest URL to check online updates.",
            })
        if not (url.startswith("https://") or url.startswith("http://")):
            return web.json_response({"ok": False, "error": "Update URL must start with https:// or http://"})
        try:
            res = await self._fetch_windows_update_info(url)
            if res.get("ok") and res.get("update_available"):
                self._pending_update = res
            return web.json_response(res)
        except Exception as exc:
            return web.json_response({"ok": False, "error": f"Update check failed: {exc}"})

    async def _api_app_update_open(self, req: web.Request) -> web.Response:
        try:
            body = await req.json()
        except Exception:
            body = {}
        url = str(body.get("url", "")).strip()
        if not (url.startswith("https://") or url.startswith("http://")):
            return web.json_response({"ok": False, "error": "Invalid update URL."})
        try:
            import webbrowser
            webbrowser.open(url)
            return web.json_response({"ok": True})
        except Exception as exc:
            return web.json_response({"ok": False, "error": str(exc)})

    async def _api_vcam_install(self, _req: web.Request) -> web.Response:
        bat = self.base_dir / "Install GhostifyCast Camera.bat"
        if not bat.is_file():
            return web.json_response({"ok": False, "error": "Install GhostifyCast Camera.bat not found."})
        if sys.platform != "win32":
            return web.json_response({"ok": False, "error": "Windows only."})
        try:
            import ctypes
            rc = ctypes.windll.shell32.ShellExecuteW(None, "runas", str(bat), "/silent", str(self.base_dir), 1)
            if rc <= 32:
                return web.json_response({"ok": False, "error": "Admin prompt cancelled or blocked."})
            self._log("Launched GhostifyCast Virtual Camera installer (UAC).")
            return web.json_response({"ok": True, "vcam": self.vcam.status()})
        except Exception as exc:
            return web.json_response({"ok": False, "error": str(exc)})

    async def _api_screenshot(self, req: web.Request) -> web.Response:
        # 1) Fast binary PNG upload from live WebCodecs VideoFrame / canvas
        ctype = (req.content_type or "").lower()
        if ctype.startswith("image/"):
            raw = await req.read()
            if raw and len(raw) > 64:
                ext = "jpg" if "jpeg" in ctype else "png"
                name = f"ghostify_{datetime.now().strftime('%Y%m%d_%H%M%S')}.{ext}"
                (self.captures_dir / name).write_bytes(raw)
                self._log(f"Screenshot saved: {name} ({len(raw) // 1024} KB)")
                return web.json_response({"ok": True, "file": name, "url": f"/captures/{name}"})

        # 2) Legacy JSON base64 data_url upload
        try:
            body = await req.json()
        except Exception:
            body = {}
        data_url = body.get("data_url", "")
        if data_url and "," in data_url:
            import base64
            _, b64 = data_url.split(",", 1)
            raw = base64.b64decode(b64)
            if raw:
                name = f"ghostify_{datetime.now().strftime('%Y%m%d_%H%M%S')}.png"
                (self.captures_dir / name).write_bytes(raw)
                self._log(f"Screenshot saved: {name} ({len(raw) // 1024} KB)")
                return web.json_response({"ok": True, "file": name, "url": f"/captures/{name}"})

        # 3) Server-side fallback: decode cached SPS+PPS+IDR keyframe via ffmpeg
        png = await asyncio.get_running_loop().run_in_executor(None, self.decoder.render_cached_keyframe_png)
        if png:
            name = f"ghostify_{datetime.now().strftime('%Y%m%d_%H%M%S')}.png"
            (self.captures_dir / name).write_bytes(png)
            self._log(f"Screenshot saved (keyframe fallback): {name} ({len(png) // 1024} KB)")
            return web.json_response({"ok": True, "file": name, "url": f"/captures/{name}"})

        jpg = self.decoder.last_jpeg
        if not jpg:
            return web.json_response({"ok": False, "error": "No active frame to capture."})
        name = f"ghostify_{datetime.now().strftime('%Y%m%d_%H%M%S')}.jpg"
        fp = self.captures_dir / name
        fp.write_bytes(jpg)
        self._log(f"Screenshot saved: {name}")
        return web.json_response({"ok": True, "file": name, "url": f"/captures/{name}"})

    async def _api_record(self, req: web.Request) -> web.Response:
        try:
            body = await req.json()
        except Exception:
            body = {}
        action = body.get("action", "toggle")
        if action == "stop" or (action == "toggle" and self._state["recording"]):
            self._state["recording"] = False
            self._state["record_file"] = None
            saved = await asyncio.get_running_loop().run_in_executor(None, self.decoder.stop_recording)
            self._schedule_json({"type": "state", "state": self._state})
            if not saved:
                err = self.decoder.last_record_error or "Recording failed — no video frames captured."
                self._log(f"Recording failed: {err}", level="error")
                return web.json_response({"ok": False, "recording": False, "error": err})
            name = Path(saved).name
            self._log(f"Recording saved: {name} ({Path(saved).stat().st_size // 1024} KB)")
            return web.json_response({"ok": True, "recording": False, "file": name, "url": f"/captures/{name}"})
        name = f"ghostify_{datetime.now().strftime('%Y%m%d_%H%M%S')}.mp4"
        fp = self.captures_dir / name
        ok = self.decoder.start_recording(str(fp))
        if ok:
            self._state["recording"] = True
            self._state["record_file"] = name
            self._schedule_json({"type": "state", "state": self._state})
            self._log(f"Recording started: {name}")
            return web.json_response({"ok": True, "recording": True, "file": name})
        err = self.decoder.last_record_error or "Could not start recording."
        self._log(err, level="error")
        return web.json_response({"ok": False, "recording": False, "error": err})

    async def _api_selftest(self, req: web.Request) -> web.Response:
        body = await req.json()
        if body.get("action") == "stop":
            self.wifi.stop_self_test()
            return web.json_response({"ok": True, "running": False})
        res = self.wifi.start_self_test()
        self._log("Started built-in H.264 Wi-Fi loopback test stream.")
        return web.json_response(res)

    async def _api_captures(self, _req: web.Request) -> web.Response:
        items = []
        for p in sorted(self.captures_dir.iterdir(), key=lambda x: x.stat().st_mtime, reverse=True):
            if p.suffix.lower() in (".jpg", ".jpeg", ".png", ".mp4", ".mkv"):
                st = p.stat()
                items.append({
                    "name": p.name,
                    "type": "video" if p.suffix.lower() in (".mp4", ".mkv") else "image",
                    "size": st.st_size,
                    "modified": datetime.fromtimestamp(st.st_mtime).strftime("%Y-%m-%d %H:%M"),
                    "url": f"/captures/{p.name}",
                })
        return web.json_response({"items": items, "folder": str(self.captures_dir)})

    async def _api_settings_update(self, req: web.Request) -> web.Response:
        body = await req.json()
        if isinstance(body, dict):
            self.settings.update(body)
            self._save_settings()
            self.scrcpy.custom_dir = self.settings.get("scrcpy_dir", "")
            self.aoa.set_profile(self.settings.get("aoa_profile", "ghostifycast"))
            sa = bool(self.settings.get("stay_awake", True))
            self.aoa.set_stay_awake(sa)
            self._apply_windows_stay_awake(sa)
            await self.wifi.send_stay_awake_all(sa)
            self._sync_wifi_config()
            self._log("Settings updated.")
        return web.json_response({"ok": True, "settings": self.settings})

    async def _api_stay_awake(self, req: web.Request) -> web.Response:
        try:
            body = await req.json()
        except Exception:
            body = {}
        enabled = bool(body.get("enabled", not self.settings.get("stay_awake", True)))
        self.settings["stay_awake"] = enabled
        self._save_settings()
        self.aoa.set_stay_awake(enabled)
        self._apply_windows_stay_awake(enabled)
        await self.wifi.send_stay_awake_all(enabled)
        self._log(f"Stay Awake {'ON' if enabled else 'OFF'} (PC + Phone).")
        return web.json_response({"ok": True, "stay_awake": enabled})

    async def _api_open_folder(self, req: web.Request) -> web.Response:
        body = await req.json()
        target = body.get("target", "captures")
        path = self.captures_dir if target == "captures" else (self.base_dir.parent / "android-companion")
        if not path.exists():
            path = self.base_dir
        if sys.platform == "win32":
            os.startfile(str(path))  # type: ignore[attr-defined]
        else:
            subprocess.Popen(["xdg-open", str(path)])
        return web.json_response({"ok": True, "path": str(path)})

    # ---- Read-only LAN APK Update Server (port 53543) ----
    def _find_latest_apk(self) -> tuple[Optional[Path], int, str]:
        import re as _re
        root = self.base_dir.parent
        candidates: list[tuple[tuple[int, ...], float, Path, str]] = []
        for p in root.glob("GhostifyCast-v*-debug.apk"):
            m = _re.search(r"v(\d+)\.(\d+)\.(\d+)", p.name)
            if m:
                ver = tuple(int(x) for x in m.groups())
                vname = f"{ver[0]}.{ver[1]}.{ver[2]}"
                candidates.append((ver, p.stat().st_mtime, p, vname))
        if not candidates:
            return None, 0, "0.0.0"
        candidates.sort(reverse=True)
        ver, _, best, vname = candidates[0]
        # Map versionCode from version tuple or manifest (1.1.0 -> 10, 1.0.8 -> 9, etc.)
        vcode = ver[0] * 10000 + ver[1] * 100 + ver[2]
        if vname == "1.2.7":
            vcode = 18
        elif vname == "1.2.6":
            vcode = 17
        elif vname == "1.2.5":
            vcode = 16
        elif vname == "1.2.4":
            vcode = 15
        elif vname == "1.2.3":
            vcode = 14
        elif vname == "1.2.2":
            vcode = 13
        elif vname == "1.2.1":
            vcode = 12
        elif vname == "1.2.0":
            vcode = 11
        elif vname == "1.1.0":
            vcode = 10
        elif vname == "1.0.8":
            vcode = 9
        return best, vcode, vname

    def _build_update_app(self) -> web.Application:
        uapp = web.Application()

        async def latest(_req: web.Request) -> web.Response:
            apk, vcode, vname = self._find_latest_apk()
            if not apk:
                return web.json_response({"error": "No APK found"}, status=404)
            return web.json_response({
                "versionCode": vcode,
                "versionName": vname,
                "downloadUrl": "/apk/download",
                "size": apk.stat().st_size,
                "notes": (
                    "Silent background auto-update checks with automatic popup when a new version is ready."
                    if vname == "1.2.7"
                    else "Latest GhostifyCast build served directly from your PC."
                ),
            })

        async def download(_req: web.Request) -> web.StreamResponse:
            apk, _, _ = self._find_latest_apk()
            if not apk:
                return web.Response(status=404, text="No APK found")
            return web.FileResponse(
                apk,
                headers={
                    "Content-Type": "application/vnd.android.package-archive",
                    "Content-Disposition": f'attachment; filename="{apk.name}"',
                },
            )

        async def landing(_req: web.Request) -> web.Response:
            apk, _, vname = self._find_latest_apk()
            if not apk:
                return web.Response(status=404, text="No APK found")
            return web.Response(
                text=f"<html><body style='font-family:sans-serif;text-align:center;padding:48px;background:#eef3fb;color:#0f172a'>"
                     f"<h2>GhostifyCast v{vname}</h2>"
                     f"<p><a href='/apk/download' style='display:inline-block;padding:14px 28px;background:#2563eb;color:#fff;border-radius:99px;text-decoration:none;font-weight:bold'>Download APK ({apk.stat().st_size // 1024} KB)</a></p>"
                     f"</body></html>",
                content_type="text/html",
            )

        uapp.router.add_get("/", landing)
        uapp.router.add_get("/apk/latest", latest)
        uapp.router.add_get("/apk/download", download)
        return uapp

    # ---- Lifecycle ----
    async def _serve_async(self) -> None:
        self._loop = asyncio.get_running_loop()
        await self.wifi.start()
        app = self._build_app()
        self._runner = web.AppRunner(app)
        await self._runner.setup()
        for port in (self.http_port, 0):
            try:
                site = web.TCPSite(self._runner, "127.0.0.1", port)
                await site.start()
                sockets = site._server.sockets if site._server else []  # type: ignore
                if sockets:
                    self.actual_port = sockets[0].getsockname()[1]
                break
            except OSError:
                continue

        # Start read-only LAN APK update endpoint on 0.0.0.0:53543
        try:
            self._update_runner = web.AppRunner(self._build_update_app())
            await self._update_runner.setup()
            usite = web.TCPSite(self._update_runner, "0.0.0.0", 53543)
            await usite.start()
            self._log("APK online/LAN update server ready on port 53543")
        except OSError as exc:
            self._log(f"APK update port 53543 skipped: {exc}")

        self._log(f"GhostifyCast backend ready on http://127.0.0.1:{self.actual_port}")
        self._log(f"Wi-Fi APK receiver listening on TCP {STREAM_PORT} (UDP discovery {DISCOVERY_PORT})")
        self._ready_evt.set()
        temp_tick = 0
        async def _auto_update_loop() -> None:
            # Silent background check 8s after launch, then every 6 hours
            await asyncio.sleep(8)
            while True:
                try:
                    url = (self.settings.get("update_manifest_url") or "").strip()
                    if url and (url.startswith("https://") or url.startswith("http://")):
                        res = await self._fetch_windows_update_info(url)
                        if res.get("ok") and res.get("update_available"):
                            rver = str(res.get("remote_version", ""))
                            self._pending_update = res
                            if rver and rver != self._last_notified_update_ver:
                                self._last_notified_update_ver = rver
                                self._log(f"Update available: v{rver}")
                                self._schedule_json({"type": "app_update_available", "update": res})
                except asyncio.CancelledError:
                    raise
                except Exception:
                    pass
                await asyncio.sleep(6 * 3600)

        upd_task = asyncio.create_task(_auto_update_loop())
        try:
            while True:
                await asyncio.sleep(1)
                temp_tick += 1
                # Poll ADB battery temperature every 5s when casting via scrcpy (no companion APK needed)
                if temp_tick % 5 == 0 and self._state.get("mode") == "scrcpy":
                    serial = (self._state.get("device") or {}).get("id", "")
                    if serial:
                        tinfo = await asyncio.get_running_loop().run_in_executor(None, self._read_adb_temp, serial)
                        if tinfo:
                            self._state["temp_c"] = tinfo["temp_c"]
                            self._state["battery_pct"] = tinfo["battery"]
                            self._state["charging"] = tinfo["charging"]
                            self._schedule_json({"type": "telemetry", "state": self._state})
        except asyncio.CancelledError:
            pass
        finally:
            upd_task.cancel()
            self.vcam.stop()
            self.aoa.stop_stream()
            self.scrcpy.stop_all()
            self.decoder.stop()
            await self.wifi.stop()
            if self._update_runner:
                await self._update_runner.cleanup()
            if self._runner:
                await self._runner.cleanup()

    def _read_adb_temp(self, serial: str) -> Optional[dict[str, Any]]:
        adb = self.scrcpy.status().get("adb_path")
        if not adb:
            return None
        try:
            import re as _re
            res = subprocess.run(
                [adb, "-s", serial, "shell", "dumpsys", "battery"],
                capture_output=True, text=True, timeout=3,
                creationflags=0x08000000 if sys.platform == "win32" else 0,
            )
            if res.returncode != 0:
                return None
            out = res.stdout
            tm = _re.search(r"temperature:\s*(\d+)", out)
            if not tm:
                return None
            lm = _re.search(r"level:\s*(\d+)", out)
            cm = _re.search(r"status:\s*(\d+)", out)
            return {
                "temp_c": round(int(tm.group(1)) / 10.0, 1),
                "battery": int(lm.group(1)) if lm else None,
                "charging": bool(cm and cm.group(1) in ("2", "5")),
            }
        except Exception:
            return None

    def start_background(self) -> str:
        def runner() -> None:
            try:
                asyncio.run(self._serve_async())
            except KeyboardInterrupt:
                pass

        self._thread = threading.Thread(target=runner, daemon=True, name="GhostifyServer")
        self._thread.start()
        self._ready_evt.wait(timeout=10)
        return f"http://127.0.0.1:{self.actual_port}/"

    def shutdown(self) -> None:
        self._apply_windows_stay_awake(False)
        self.vcam.stop()
        self.aoa.stop_stream()
        self.scrcpy.stop_all()
        self.decoder.stop()
        self.wifi.stop_self_test()
