"""
Android Open Accessory (AOA 1.0 / 2.0) host manager for USB No-Debug casting.

Key stability design (prevents f_accessory / libusbK bidirectional deadlocks):
  - Dedicated Reader thread ONLY drains ep_in (65536-byte bulk reads) in a tight loop.
  - Dedicated Writer thread ONLY sends MSG_SINK_AVAILABLE + 1s heartbeats on ep_out.
  - Frame callbacks never block on FFmpeg or ep_out.
"""

from __future__ import annotations

import threading
import time
from typing import Any, Callable, Optional

from .protocol import (
    AOA_PROFILES,
    Frame,
    FrameParser,
    MSG_AUDIO_PCM,
    MSG_DEVICE_TEMP,
    MSG_PHONE_INFO,
    MSG_RESOLUTION_CHANGE,
    MSG_SOURCE_HEARTBEAT,
    MSG_SOURCE_READY,
    MSG_VIDEO_FRAME,
    MSG_VIDEO_KEYFRAME,
    SERVICE_CONTROL_AUDIO,
    SERVICE_DISPLAY,
    build_sink_available,
    build_sink_heartbeat,
    build_sink_not_available,
    build_stay_awake,
    parse_device_temp,
    parse_phone_info,
    parse_resolution_change,
)

AOA_VID = 0x18D1
AOA_PIDS = {0x2D00, 0x2D01, 0x2D02, 0x2D03, 0x2D04, 0x2D05}

ANDROID_VENDOR_IDS = {
    0x18D1,  # Google / Pixel / AOA
    0x22D9,  # OPPO / Realme / OnePlus
    0x04E8,  # Samsung
    0x2717,  # Xiaomi / Redmi / POCO
    0x12D1,  # Huawei / Honor
    0x2D95,  # vivo / iQOO
    0x2A70,  # OnePlus
    0x22B8,  # Motorola
    0x0BB4,  # HTC
    0x0FCE,  # Sony
    0x1004,  # LG
    0x0B05,  # ASUS
    0x17EF,  # Lenovo
    0x19D2,  # ZTE / Nubia
    0x2A45,  # Meizu
    0x05C6,  # Qualcomm
    0x0E8D,  # MediaTek
    0x1D91,  # Unisoc
    0x2B0E,  # Nothing
    0x2970,  # Fairphone
}

AOA_GET_PROTOCOL = 51
AOA_SEND_STRING = 52
AOA_START = 53


def _try_import_usb():
    try:
        import usb.core  # type: ignore
        import usb.util  # type: ignore

        backend = None
        try:
            import libusb_package  # type: ignore

            backend = libusb_package.get_libusb1_backend()
        except Exception:
            backend = None
        return usb.core, usb.util, backend
    except Exception:
        return None, None, None


class UsbAoaManager:
    """Manages automatic AOA switch + non-blocking dual-thread USB bulk streaming."""

    def __init__(
        self,
        on_video: Callable[[bytes, bool], None],
        on_audio: Callable[[bytes], None],
        on_event: Callable[[dict[str, Any]], None],
    ) -> None:
        self._on_video = on_video
        self._on_audio = on_audio
        self._on_event = on_event
        self._running = False
        self._thread: Optional[threading.Thread] = None
        self._profile_name = "ghostifycast"
        self._stay_awake = True
        self._stay_awake_dirty = threading.Event()
        self.connected_device: Optional[dict[str, Any]] = None
        self._video_count = 0
        self._audio_count = 0

    def set_stay_awake(self, enabled: bool) -> None:
        self._stay_awake = bool(enabled)
        self._stay_awake_dirty.set()

    def capabilities(self) -> dict[str, Any]:
        usb_core, _, backend = _try_import_usb()
        backend_ok = False
        backend_note = "pyusb not installed (pip install pyusb libusb-package)"
        if usb_core is not None:
            try:
                all_devs = list(usb_core.find(find_all=True, backend=backend))
                backend_ok = True
                aoa_hit = any(d.idVendor == AOA_VID and d.idProduct in AOA_PIDS for d in all_devs)
                android_hit = any(d.idVendor in ANDROID_VENDOR_IDS for d in all_devs)
                if aoa_hit:
                    backend_note = "libusb ready · AOA accessory detected (18D1:2D00–2D05)"
                elif android_hit:
                    backend_note = "libusb ready · Android USB device detected (auto-switch enabled)"
                else:
                    backend_note = "libusb backend ready"
            except Exception as exc:
                backend_note = f"libusb DLL missing or blocked: {exc}"
        return {
            "pyusb_installed": usb_core is not None,
            "libusb_ready": backend_ok,
            "note": backend_note,
            "active": self._running,
            "profile": self._profile_name,
            "profiles": AOA_PROFILES,
        }

    def set_profile(self, profile_name: str) -> None:
        if profile_name in AOA_PROFILES:
            self._profile_name = profile_name

    def _send_aoa_handshake(self, dev: Any, profile: dict[str, str]) -> int:
        buf = dev.ctrl_transfer(0xC0, AOA_GET_PROTOCOL, 0, 0, 2, timeout=2000)
        aoa_ver = int(buf[0]) | (int(buf[1]) << 8)
        if aoa_ver < 1:
            raise RuntimeError(f"Device reported unsupported AOA protocol version {aoa_ver}.")
        strings = [
            profile["manufacturer"],
            profile["model"],
            profile["description"],
            profile["version"],
            profile["uri"],
            profile["serial"],
        ]
        for idx, value in enumerate(strings):
            if value:
                payload = value.encode("utf-8") + b"\x00"
                dev.ctrl_transfer(0x40, AOA_SEND_STRING, 0, idx, payload, timeout=2000)
        dev.ctrl_transfer(0x40, AOA_START, 0, 0, None, timeout=2000)
        return aoa_ver

    def _find_aoa_device(self, usb_core: Any, backend: Any) -> Any:
        for pid in sorted(AOA_PIDS):
            dev = usb_core.find(idVendor=AOA_VID, idProduct=pid, backend=backend)
            if dev is not None:
                return dev
        return None

    def switch_to_accessory(self, vid: int, pid: int, profile_name: Optional[str] = None) -> dict[str, Any]:
        usb_core, _, backend = _try_import_usb()
        if usb_core is None:
            return {
                "ok": False,
                "error": "pyusb + libusb backend not installed. Run: pip install pyusb libusb-package",
            }
        profile = AOA_PROFILES.get(profile_name or self._profile_name, AOA_PROFILES["ghostifycast"])
        try:
            dev = usb_core.find(idVendor=vid, idProduct=pid, backend=backend)
            if dev is None:
                return {"ok": False, "error": f"USB device {vid:04X}:{pid:04X} not accessible via libusb/WinUSB."}
            if vid == AOA_VID and pid in AOA_PIDS:
                return {"ok": True, "already_aoa": True, "vid": f"{vid:04X}", "pid": f"{pid:04X}"}
            aoa_ver = self._send_aoa_handshake(dev, profile)
            return {
                "ok": True,
                "aoa_version": aoa_ver,
                "profile": profile["manufacturer"],
                "message": f"AOA v{aoa_ver} start sent to {vid:04X}:{pid:04X}. Waiting for 18D1:2D00 re-enumeration…",
            }
        except Exception as exc:
            return {"ok": False, "error": f"AOA handshake failed on {vid:04X}:{pid:04X}: {exc}"}

    def start_stream(
        self,
        width: int = 1080,
        height: int = 2340,
        density_dpi: int = 420,
        fps: int = 60,
        bitrate: int = 8_000_000,
        enable_audio: bool = True,
    ) -> dict[str, Any]:
        usb_core, usb_util, backend = _try_import_usb()
        if usb_core is None:
            return {
                "ok": False,
                "error": "pyusb + libusb backend not installed. Install with: pip install pyusb libusb-package",
            }
        if self._running:
            return {"ok": True, "already_running": True}

        self._running = True
        self._video_count = 0
        self._audio_count = 0
        self._thread = threading.Thread(
            target=self._io_loop,
            args=(usb_core, usb_util, backend, width, height, density_dpi, fps, bitrate, enable_audio),
            daemon=True,
            name="GhostifyAOA",
        )
        self._thread.start()
        return {"ok": True}

    def stop_stream(self) -> None:
        self._running = False
        if self._thread and self._thread.is_alive():
            self._thread.join(timeout=2)
        self._thread = None
        self.connected_device = None

    def _io_loop(
        self,
        usb_core: Any,
        usb_util: Any,
        backend: Any,
        width: int,
        height: int,
        density_dpi: int,
        fps: int,
        bitrate: int,
        enable_audio: bool,
    ) -> None:
        parser = FrameParser()
        dev = None
        ep_in = None
        ep_out = None
        writer_stop = threading.Event()
        sink_ready_evt = threading.Event()
        profile = AOA_PROFILES.get(self._profile_name, AOA_PROFILES["ghostifycast"])

        try:
            dev = self._find_aoa_device(usb_core, backend)

            if dev is None:
                switched = False
                last_err = ""
                for candidate in usb_core.find(find_all=True, backend=backend):
                    if not self._running:
                        return
                    if candidate.idVendor in ANDROID_VENDOR_IDS and not (
                        candidate.idVendor == AOA_VID and candidate.idProduct in AOA_PIDS
                    ):
                        vid, pid = candidate.idVendor, candidate.idProduct
                        try:
                            self._on_event({
                                "type": "status",
                                "mode": "aoa",
                                "state": "switching",
                                "message": f"Switching Android USB {vid:04X}:{pid:04X} to AOA ({profile['manufacturer']})…",
                            })
                            aoa_ver = self._send_aoa_handshake(candidate, profile)
                            switched = True
                            self._on_event({
                                "type": "log",
                                "message": f"AOA v{aoa_ver} handshake sent to {vid:04X}:{pid:04X}. Waiting for re-enumeration…",
                            })
                            try:
                                usb_util.dispose_resources(candidate)
                            except Exception:
                                pass
                            break
                        except Exception as exc:
                            last_err = f"{vid:04X}:{pid:04X}: {exc}"

                if switched:
                    deadline = time.monotonic() + 10.0
                    while self._running and time.monotonic() < deadline:
                        time.sleep(0.4)
                        dev = self._find_aoa_device(usb_core, backend)
                        if dev is not None:
                            break
                    if dev is None:
                        still_original = any(
                            d.idVendor in ANDROID_VENDOR_IDS and not (d.idVendor == AOA_VID and d.idProduct in AOA_PIDS)
                            for d in usb_core.find(find_all=True, backend=backend)
                        )
                        msg = (
                            "Phone accepted AOA v2 but stayed in MTP mode. "
                            "Unlock your phone, unplug & replug the USB cable, then retry once."
                            if still_original
                            else "Phone switched to AOA (18D1:2D00), but Windows did not expose it to libusb/WinUSB."
                        )
                        self._on_event({"type": "error", "mode": "aoa", "message": msg})
                        return
                elif last_err:
                    self._on_event({
                        "type": "error",
                        "mode": "aoa",
                        "message": f"Could not switch phone to AOA ({last_err}). Check WinUSB driver on your phone.",
                    })
                    return
                else:
                    self._on_event({
                        "type": "status",
                        "mode": "aoa",
                        "state": "waiting",
                        "message": "No Android USB phone found. Plug in your phone via USB data cable and retry.",
                    })
                    return

            try:
                dev.set_configuration()
            except Exception:
                pass
            cfg = dev.get_active_configuration()
            intf = cfg[(0, 0)]
            try:
                usb_util.claim_interface(dev, intf.bInterfaceNumber)
            except Exception:
                pass

            ep_in = usb_util.find_descriptor(
                intf,
                custom_match=lambda e: usb_util.endpoint_direction(e.bEndpointAddress) == usb_util.ENDPOINT_IN
                and usb_util.endpoint_type(e.bmAttributes) == usb_util.ENDPOINT_TYPE_BULK,
            )
            ep_out = usb_util.find_descriptor(
                intf,
                custom_match=lambda e: usb_util.endpoint_direction(e.bEndpointAddress) == usb_util.ENDPOINT_OUT
                and usb_util.endpoint_type(e.bmAttributes) == usb_util.ENDPOINT_TYPE_BULK,
            )
            if ep_in is None or ep_out is None:
                raise RuntimeError("Could not locate USB bulk IN/OUT endpoints on AOA interface.")

            self.connected_device = {
                "id": f"aoa-{dev.idVendor:04X}:{dev.idProduct:04X}",
                "name": f"Android AOA ({dev.idVendor:04X}:{dev.idProduct:04X})",
                "mode": "aoa_usb",
                "vid": f"{dev.idVendor:04X}",
                "pid": f"{dev.idProduct:04X}",
            }
            self._on_event({"type": "connected", "mode": "aoa", "device": self.connected_device})

            sink_msg = build_sink_available(width, height, density_dpi, fps, bitrate, enable_audio).encode()
            hb_msg = build_sink_heartbeat().encode()

            # Dedicated Writer thread — NEVER blocks the ep_in reader loop!
            def writer_loop() -> None:
                announced = False
                while self._running and not writer_stop.is_set():
                    try:
                        if not announced or sink_ready_evt.is_set():
                            sink_ready_evt.clear()
                            ep_out.write(sink_msg, timeout=800)
                            ep_out.write(build_stay_awake(self._stay_awake).encode(), timeout=800)
                            self._stay_awake_dirty.clear()
                            if not announced:
                                announced = True
                                self._on_event({"type": "log", "message": "Sent MSG_SINK_AVAILABLE to phone APK."})
                        elif self._stay_awake_dirty.is_set():
                            self._stay_awake_dirty.clear()
                            ep_out.write(build_stay_awake(self._stay_awake).encode(), timeout=800)
                        else:
                            ep_out.write(hb_msg, timeout=800)
                    except Exception:
                        pass
                    writer_stop.wait(1.0)

            w_thread = threading.Thread(target=writer_loop, daemon=True, name="GhostifyAOAWriter")
            w_thread.start()

            self._on_event({
                "type": "status",
                "mode": "aoa",
                "state": "waiting_apk",
                "message": "AOA ready! On your phone, tap Allow + Share entire screen → Start now.",
            })

            # Dedicated Reader loop — drains ep_in continuously with zero blocking
            bytes_total = 0
            last_stat = time.monotonic()
            while self._running:
                try:
                    data = bytes(ep_in.read(131072, timeout=150))
                except Exception as read_exc:
                    err_no = getattr(read_exc, "errno", None)
                    msg = str(read_exc).lower()
                    if err_no in (10060, 110, None) or "timed out" in msg:
                        continue
                    raise
                if not data:
                    continue
                bytes_total += len(data)
                now = time.monotonic()
                if now - last_stat >= 3.0:
                    mbps = (bytes_total * 8) / ((now - last_stat) * 1_000_000)
                    self._on_event({
                        "type": "log",
                        "message": f"AOA RX: {mbps:.2f} Mbps | video_pkts={self._video_count} | audio_pkts={self._audio_count}",
                    })
                    bytes_total = 0
                    last_stat = now

                for frame in parser.feed(data):
                    if frame.service_id == SERVICE_DISPLAY:
                        if frame.message_id == MSG_SOURCE_READY:
                            sink_ready_evt.set()
                        elif frame.message_id in (MSG_VIDEO_FRAME, MSG_VIDEO_KEYFRAME):
                            self._video_count += 1
                            if self._video_count == 1:
                                self._on_event({
                                    "type": "log",
                                    "message": f"First H.264 video packet ({len(frame.payload)} B) key={frame.message_id == MSG_VIDEO_KEYFRAME}",
                                })
                            self._on_video(frame.payload, frame.message_id == MSG_VIDEO_KEYFRAME)
                        elif frame.message_id == MSG_RESOLUTION_CHANGE:
                            res = parse_resolution_change(frame.payload)
                            if res:
                                self._on_event({"type": "resolution", "width": res[0], "height": res[1]})
                        elif frame.message_id == MSG_PHONE_INFO:
                            info = parse_phone_info(frame.payload)
                            self._on_event({"type": "phone_info", "info": info})
                    elif frame.service_id == SERVICE_CONTROL_AUDIO:
                        if frame.message_id == MSG_AUDIO_PCM:
                            self._audio_count += 1
                            if self._audio_count == 1:
                                self._on_event({
                                    "type": "log",
                                    "message": f"First 44.1 kHz stereo audio packet ({len(frame.payload)} B)",
                                })
                            self._on_audio(frame.payload)
                        elif frame.message_id == MSG_SOURCE_HEARTBEAT:
                            pass
                        elif frame.message_id == MSG_DEVICE_TEMP:
                            tinfo = parse_device_temp(frame.payload)
                            if tinfo:
                                self._on_event({"type": "device_temp", **tinfo})
        except Exception as exc:
            self._on_event({"type": "error", "mode": "aoa", "message": f"AOA stream error: {exc}"})
        finally:
            writer_stop.set()
            if ep_out is not None:
                try:
                    ep_out.write(build_sink_not_available().encode(), timeout=400)
                except Exception:
                    pass
            if dev is not None:
                try:
                    usb_util.dispose_resources(dev)
                except Exception:
                    pass
            self._running = False
            self.connected_device = None
            self._on_event({"type": "disconnected", "mode": "aoa"})
