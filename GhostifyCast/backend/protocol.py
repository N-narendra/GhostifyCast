"""
GhostifyCast wire protocol implementation.

Uses an 8-byte big-endian framed binary stream for the GhostifyCast companion
APK over both USB AOA and LAN Wi-Fi.

Frame layout:
    uint16_be service_id      (0..65535; 1 = control/audio, 2 = display/video)
    uint16_be message_id      (0..65535)
    uint32_be payload_length  (0..MAX_PAYLOAD_SIZE)
    bytes     payload         (payload_length bytes)
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from typing import Optional

HEADER_STRUCT = struct.Struct(">HHI")
HEADER_SIZE = HEADER_STRUCT.size  # 8 bytes
MAX_PAYLOAD_SIZE = 0x4FFFF8  # 5,242,872 bytes (matches 5 MB pool minus 8-byte header)

# Service IDs
SERVICE_CONTROL_AUDIO = 1
SERVICE_DISPLAY = 2

# Service 1 (Control / Audio) — Phone -> PC
MSG_AUDIO_PCM = 4        # 44100 Hz, 2 ch, 16-bit signed LE PCM
MSG_SOURCE_HEARTBEAT = 10  # Sent every 1000 ms
MSG_DEVICE_TEMP = 13     # UTF-8 JSON {"temp_c":34.5,"battery":82,"charging":true}

# Service 1 (Control / Audio) — PC -> Phone
MSG_SET_STAY_AWAKE = 14  # 1 byte: 1 = keep phone screen awake, 0 = allow sleep

# Service 2 (Display) — PC -> Phone
MSG_SINK_AVAILABLE = 1      # width, height, density_dpi [, fps, bitrate, enable_mic] (i32be)
MSG_SINK_NOT_AVAILABLE = 2
MSG_SINK_TEST = 3
MSG_SINK_HEARTBEAT = 4      # Phone disconnects after ~4 missed seconds

# Service 2 (Display) — Phone -> PC
MSG_SOURCE_READY = 1        # Empty payload
MSG_VIDEO_FRAME = 2         # H.264 Annex-B non-IDR / P-frame
MSG_VIDEO_KEYFRAME = 3      # H.264 Annex-B SPS/PPS config or IDR keyframe
MSG_RESOLUTION_CHANGE = 11  # width (i32be), height (i32be)
MSG_PHONE_INFO = 12         # UTF-8 "<DeviceName>,<Model><AndroidVersion>"

# Audio defaults (matching APK AudioPlaybackCapture / AudioRecord)
AUDIO_SAMPLE_RATE = 44100
AUDIO_CHANNELS = 2
AUDIO_BITS_PER_SAMPLE = 16

# AOA identification profiles
AOA_PROFILES = {
    "ghostifycast": {
        "manufacturer": "GhostifyCast",
        "model": "GhostifyCast Android Display",
        "description": "GhostifyCast Low-Latency USB Display",
        "version": "1.0",
        "uri": "https://github.com/genymobile/scrcpy",
        "serial": "GHOSTIFYCAST-0001",
    },
    "generic_aoa": {
        "manufacturer": "GhostifyCast",
        "model": "Android USB Display",
        "description": "Generic Android Open Accessory Display",
        "version": "1.0",
        "uri": "",
        "serial": "ANDROID-AOA-0001",
    },
}


@dataclass(slots=True)
class Frame:
    service_id: int
    message_id: int
    payload: bytes = b""

    def encode(self) -> bytes:
        length = len(self.payload)
        if not (0 <= self.service_id <= 0xFFFF):
            raise ValueError(f"service_id out of range: {self.service_id}")
        if not (0 <= self.message_id <= 0xFFFF):
            raise ValueError(f"message_id out of range: {self.message_id}")
        if length > MAX_PAYLOAD_SIZE:
            raise ValueError(f"payload too large: {length} > {MAX_PAYLOAD_SIZE}")
        return HEADER_STRUCT.pack(self.service_id, self.message_id, length) + self.payload


class FrameParser:
    """Incremental parser for the 8-byte big-endian framed byte stream."""

    def __init__(self) -> None:
        self._buf = bytearray()

    def feed(self, data: bytes) -> list[Frame]:
        self._buf.extend(data)
        frames: list[Frame] = []
        while len(self._buf) >= HEADER_SIZE:
            service_id, message_id, length = HEADER_STRUCT.unpack_from(self._buf, 0)
            if length > MAX_PAYLOAD_SIZE:
                raise ValueError(f"Invalid frame payload length: {length}")
            total = HEADER_SIZE + length
            if len(self._buf) < total:
                break
            payload = bytes(self._buf[HEADER_SIZE:total])
            del self._buf[:total]
            frames.append(Frame(service_id, message_id, payload))
        return frames

    def reset(self) -> None:
        self._buf.clear()


def build_sink_available(
    width: int = 1080,
    height: int = 2340,
    density_dpi: int = 420,
    fps: int = 60,
    bitrate: int = 8_000_000,
    enable_audio: bool = True,
) -> Frame:
    payload = struct.pack(
        ">iiiiii",
        int(width),
        int(height),
        int(density_dpi),
        int(fps),
        int(bitrate),
        1 if enable_audio else 0,
    )
    return Frame(SERVICE_DISPLAY, MSG_SINK_AVAILABLE, payload)


def build_sink_not_available() -> Frame:
    return Frame(SERVICE_DISPLAY, MSG_SINK_NOT_AVAILABLE, b"")


def build_sink_heartbeat() -> Frame:
    return Frame(SERVICE_DISPLAY, MSG_SINK_HEARTBEAT, b"")


def build_stay_awake(enabled: bool) -> Frame:
    return Frame(SERVICE_CONTROL_AUDIO, MSG_SET_STAY_AWAKE, b"\x01" if enabled else b"\x00")


def parse_resolution_change(payload: bytes) -> Optional[tuple[int, int]]:
    if len(payload) < 8:
        return None
    w, h = struct.unpack_from(">ii", payload, 0)
    if w <= 0 or h <= 0 or w > 8192 or h > 8192:
        return None
    return (w, h)


def parse_phone_info(payload: bytes) -> dict[str, str]:
    text = payload.decode("utf-8", errors="replace").strip()
    if "," in text:
        name, rest = text.split(",", 1)
        return {"raw": text, "name": name.strip() or "Android Device", "model_version": rest.strip()}
    return {"raw": text, "name": text or "Android Device", "model_version": ""}


def parse_device_temp(payload: bytes) -> Optional[dict[str, object]]:
    import json as _json
    try:
        obj = _json.loads(payload.decode("utf-8", errors="replace"))
        temp_c = obj.get("temp_c")
        if temp_c is None:
            return None
        return {
            "temp_c": round(float(temp_c), 1),
            "battery": int(obj["battery"]) if obj.get("battery") is not None else None,
            "charging": bool(obj.get("charging", False)),
        }
    except Exception:
        return None
