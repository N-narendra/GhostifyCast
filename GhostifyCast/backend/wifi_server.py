"""
GhostifyCast Wi-Fi receiver & FFmpeg video pipeline.

Runs:
  1. UDP discovery responder on port 53540 so the GhostifyCast Android APK
     automatically discovers this PC on the local LAN (no USB debugging!).
  2. TCP stream server on port 53541 accepting the 8-byte big-endian framed
     H.264 Annex-B + 44.1 kHz stereo PCM protocol.
  3. FFmpeg H.264 -> MJPEG live frame decoder pipe + optional MP4 recorder.
  4. Built-in loopback test stream generator (using ffmpeg lavfi testsrc + sine)
     to verify the full casting, preview, screenshot, audio, and recording path.
"""

from __future__ import annotations

import asyncio
import json
import os
import queue
import shutil
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path
from typing import Any, Callable, Optional

from .protocol import (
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

DISCOVERY_PORT = 53540
STREAM_PORT = 53541
NO_WINDOW = 0x08000000 if sys.platform == "win32" else 0


def get_local_ips() -> list[str]:
    ips: set[str] = set()
    try:
        hostname = socket.gethostname()
        for info in socket.getaddrinfo(hostname, None, socket.AF_INET):
            ip = info[4][0]
            if not ip.startswith("127."):
                ips.add(ip)
    except Exception:
        pass
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.connect(("8.8.8.8", 80))
        ips.add(s.getsockname()[0])
        s.close()
    except Exception:
        pass
    return sorted(ips) or ["127.0.0.1"]


class H264DecoderPipe:
    """Decodes H.264 Annex-B bytes into JPEG frames via ffmpeg using non-blocking stdin/stderr threads."""

    def __init__(
        self,
        on_jpeg: Callable[[bytes], None],
        on_log: Optional[Callable[[str], None]] = None,
        ffmpeg_path: Optional[str] = None,
    ) -> None:
        self._on_jpeg = on_jpeg
        self._on_log = on_log
        self._ffmpeg = ffmpeg_path or shutil.which("ffmpeg")
        self._proc: Optional[subprocess.Popen[bytes]] = None
        self._reader_thread: Optional[threading.Thread] = None
        self._writer_thread: Optional[threading.Thread] = None
        self._stderr_thread: Optional[threading.Thread] = None
        self._in_queue: queue.Queue[Optional[bytes]] = queue.Queue(maxsize=200)
        self._lock = threading.Lock()
        self._running = False
        self.frames_decoded = 0
        self.bytes_in = 0
        self.last_jpeg: Optional[bytes] = None
        self._record_proc: Optional[subprocess.Popen[bytes]] = None
        self.record_path: Optional[str] = None
        self._rec_lock = threading.Lock()
        self._rec_video_file: Optional[Any] = None
        self._rec_audio_file: Optional[Any] = None
        self._rec_video_tmp: Optional[Path] = None
        self._rec_audio_tmp: Optional[Path] = None
        self._rec_started_with_key = False
        self._rec_frame_count = 0
        self._rec_start_ts = 0.0
        self._rec_audio_bytes = 0
        self.last_record_error: Optional[str] = None
        self._cached_sps: Optional[bytes] = None
        self._cached_pps: Optional[bytes] = None
        self._cached_idr: Optional[bytes] = None
        self._debug_file: Optional[Any] = None
        self._debug_bytes = 0
        self.debug_dump_path: Optional[Path] = None

    @property
    def available(self) -> bool:
        return self._ffmpeg is not None

    def start(self) -> bool:
        if not self._ffmpeg:
            return False
        with self._lock:
            if self._running:
                return True
            while not self._in_queue.empty():
                try:
                    self._in_queue.get_nowait()
                except queue.Empty:
                    break
            self.frames_decoded = 0
            self.bytes_in = 0
            self._debug_bytes = 0
            if self.debug_dump_path:
                try:
                    self._debug_file = open(self.debug_dump_path, "wb")
                except Exception:
                    self._debug_file = None
            cmd = [
                self._ffmpeg,
                "-loglevel", "error",
                "-f", "h264",
                "-i", "pipe:0",
                "-an",
                "-f", "image2pipe",
                "-vcodec", "mjpeg",
                "-q:v", "5",
                "-flush_packets", "1",
                "pipe:1",
            ]
            self._proc = subprocess.Popen(
                cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                bufsize=0,
                creationflags=NO_WINDOW,
            )
            self._running = True
            self._writer_thread = threading.Thread(
                target=self._write_h264_loop, daemon=True, name="GhostifyFFmpegWriter"
            )
            self._reader_thread = threading.Thread(
                target=self._read_jpegs, daemon=True, name="GhostifyFFmpegReader"
            )
            self._stderr_thread = threading.Thread(
                target=self._read_stderr, daemon=True, name="GhostifyFFmpegStderr"
            )
            self._writer_thread.start()
            self._reader_thread.start()
            self._stderr_thread.start()
            return True

    def _read_stderr(self) -> None:
        proc = self._proc
        logged = 0
        while self._running and proc and proc.stderr:
            try:
                line = proc.stderr.readline()
                if not line:
                    break
                text = line.decode("utf-8", errors="replace").strip()
                if text and self._on_log and logged < 15:
                    logged += 1
                    self._on_log(f"ffmpeg: {text}")
            except Exception:
                break

    def _write_h264_loop(self) -> None:
        while self._running:
            try:
                chunk = self._in_queue.get(timeout=0.5)
            except queue.Empty:
                continue
            if chunk is None:
                break
            self.bytes_in += len(chunk)
            if self._debug_file and self._debug_bytes < 2_000_000:
                try:
                    self._debug_file.write(chunk)
                    self._debug_bytes += len(chunk)
                except Exception:
                    pass
            proc = self._proc
            if proc and proc.stdin and proc.poll() is None:
                try:
                    proc.stdin.write(chunk)
                    proc.stdin.flush()
                except Exception as exc:
                    if self._on_log:
                        self._on_log(f"ffmpeg stdin write stopped: {exc}")
                    break
            rec = self._record_proc
            if rec and rec.stdin and rec.poll() is None:
                try:
                    rec.stdin.write(chunk)
                except Exception:
                    pass

    @staticmethod
    def _split_annexb_nals(data: bytes) -> list[bytes]:
        """Split Annex-B byte stream into individual NAL units (without start codes)."""
        nals: list[bytes] = []
        n = len(data)
        i = 0
        starts: list[tuple[int, int]] = []
        while i < n - 3:
            pos = data.find(b"\x00\x00\x01", i)
            if pos == -1:
                break
            sc_start = pos - 1 if (pos > 0 and data[pos - 1] == 0) else pos
            starts.append((sc_start, pos + 3))
            i = pos + 3
        for idx, (_, payload_start) in enumerate(starts):
            end = starts[idx + 1][0] if idx + 1 < len(starts) else n
            if end > payload_start:
                nals.append(data[payload_start:end])
        return nals

    def cache_h264(self, chunk: bytes) -> None:
        """Cache latest SPS, PPS, and IDR keyframe for instant recording & screenshot fallback."""
        if not chunk:
            return
        for nal in self._split_annexb_nals(chunk):
            ntype = nal[0] & 0x1F
            annexb = b"\x00\x00\x00\x01" + nal
            if ntype == 7:
                self._cached_sps = annexb
            elif ntype == 8:
                self._cached_pps = annexb
            elif ntype == 5:
                self._cached_idr = annexb

    def get_cached_keyframe(self) -> Optional[bytes]:
        """Return latest SPS+PPS+IDR Annex-B bytes for instant virtual camera sync."""
        sps, pps, idr = self._cached_sps, self._cached_pps, self._cached_idr
        if sps and pps and idr:
            return sps + pps + idr
        return None

    def render_cached_keyframe_png(self) -> Optional[bytes]:
        """Decode the cached SPS+PPS+IDR keyframe to PNG via ffmpeg as a screenshot fallback."""
        if not self._ffmpeg:
            return None
        sps, pps, idr = self._cached_sps, self._cached_pps, self._cached_idr
        if not (sps and pps and idr):
            return None
        try:
            proc = subprocess.run(
                [
                    self._ffmpeg, "-y", "-loglevel", "error",
                    "-f", "h264", "-i", "pipe:0",
                    "-frames:v", "1",
                    "-f", "image2pipe", "-vcodec", "png",
                    "pipe:1",
                ],
                input=sps + pps + idr,
                capture_output=True,
                timeout=5,
                creationflags=NO_WINDOW,
            )
            if proc.returncode == 0 and proc.stdout.startswith(b"\x89PNG"):
                return proc.stdout
        except Exception:
            pass
        return None

    def start_recording(self, output_path: str) -> bool:
        if not self._ffmpeg:
            self.last_record_error = "FFmpeg is not installed."
            return False
        self.stop_recording()
        out_p = Path(output_path)
        v_tmp = out_p.with_suffix(".tmp.h264")
        a_tmp = out_p.with_suffix(".tmp.pcm")
        try:
            vf = open(v_tmp, "wb", buffering=256 * 1024)
            af = open(a_tmp, "wb", buffering=128 * 1024)
        except Exception as exc:
            self.last_record_error = str(exc)
            return False
        with self._rec_lock:
            self.record_path = str(out_p)
            self._rec_video_tmp = v_tmp
            self._rec_audio_tmp = a_tmp
            self._rec_video_file = vf
            self._rec_audio_file = af
            self._rec_frame_count = 0
            self._rec_audio_bytes = 0
            self._rec_start_ts = time.monotonic()
            self.last_record_error = None
            # Immediately seed SPS+PPS+IDR so even a short mid-stream recording is 100% playable
            if self._cached_sps and self._cached_pps and self._cached_idr:
                vf.write(self._cached_sps)
                vf.write(self._cached_pps)
                vf.write(self._cached_idr)
                self._rec_started_with_key = True
                self._rec_frame_count = 1
            else:
                self._rec_started_with_key = False
        return True

    def stop_recording(self) -> Optional[str]:
        with self._rec_lock:
            vf = self._rec_video_file
            af = self._rec_audio_file
            v_tmp = self._rec_video_tmp
            a_tmp = self._rec_audio_tmp
            out_path = self.record_path
            frames = self._rec_frame_count
            audio_bytes = self._rec_audio_bytes
            elapsed = max(0.1, time.monotonic() - self._rec_start_ts) if self._rec_start_ts else 0.1
            self._rec_video_file = None
            self._rec_audio_file = None
            self._rec_video_tmp = None
            self._rec_audio_tmp = None
            self.record_path = None
            self._rec_started_with_key = False

        # Close legacy pipe if ever set
        proc = self._record_proc
        self._record_proc = None
        if proc and proc.poll() is None:
            try:
                if proc.stdin:
                    proc.stdin.close()
                proc.wait(timeout=5)
            except Exception:
                proc.kill()

        for fh in (vf, af):
            if fh:
                try:
                    fh.flush()
                    fh.close()
                except Exception:
                    pass

        if not out_path or not v_tmp or not v_tmp.exists():
            return None

        try:
            v_size = v_tmp.stat().st_size
            if v_size == 0 or frames == 0:
                self.last_record_error = "No video keyframe captured yet. Try recording for at least 1–2 seconds while streaming."
                return None

            # Use real measured frame rate clamped safely so playback speed stays natural
            fps = max(15.0, min(60.0, frames / elapsed))
            cmd = [
                self._ffmpeg or "ffmpeg",
                "-y", "-loglevel", "error",
                "-fflags", "+genpts",
                "-r", f"{fps:.2f}",
                "-f", "h264",
                "-i", str(v_tmp),
            ]
            has_audio = bool(a_tmp and a_tmp.exists() and audio_bytes > 0 and a_tmp.stat().st_size > 0)
            if has_audio and a_tmp:
                cmd += [
                    "-f", "s16le", "-ar", "44100", "-ac", "2",
                    "-i", str(a_tmp),
                    "-c:v", "copy",
                    "-c:a", "aac", "-b:a", "128k",
                ]
            else:
                cmd += ["-c:v", "copy"]
            cmd += ["-movflags", "+faststart", out_path]

            res = subprocess.run(cmd, capture_output=True, text=True, timeout=60, creationflags=NO_WINDOW)
            if res.returncode != 0 or not Path(out_path).exists() or Path(out_path).stat().st_size == 0:
                err = (res.stderr or "").strip() or f"ffmpeg exited with code {res.returncode}"
                self.last_record_error = err
                if self._on_log:
                    self._on_log(f"Recording remux failed: {err}")
                try:
                    if Path(out_path).exists():
                        Path(out_path).unlink()
                except Exception:
                    pass
                return None
            return out_path
        except Exception as exc:
            self.last_record_error = str(exc)
            if self._on_log:
                self._on_log(f"Recording error: {exc}")
            return None
        finally:
            for tp in (v_tmp, a_tmp):
                if tp and tp.exists():
                    try:
                        tp.unlink()
                    except Exception:
                        pass

    def push_record_only(self, chunk: bytes, is_key: bool = False) -> None:
        """Write raw H.264 directly to buffered temp file (zero pipe deadlock, zero CPU)."""
        if not chunk:
            return
        with self._rec_lock:
            vf = self._rec_video_file
            if not vf:
                return
            if not self._rec_started_with_key:
                if is_key and self._cached_sps and self._cached_pps and self._cached_idr:
                    try:
                        vf.write(self._cached_sps)
                        vf.write(self._cached_pps)
                        vf.write(self._cached_idr)
                        self._rec_started_with_key = True
                        self._rec_frame_count += 1
                    except Exception:
                        pass
                return
            try:
                vf.write(chunk)
                self._rec_frame_count += 1
            except Exception:
                pass

    def push_record_audio(self, pcm: bytes) -> None:
        """Append 44.1 kHz stereo s16le PCM to the recording temp audio file."""
        if not pcm:
            return
        with self._rec_lock:
            af = self._rec_audio_file
            if not af:
                return
            try:
                af.write(pcm)
                self._rec_audio_bytes += len(pcm)
            except Exception:
                pass

    def push_h264(self, chunk: bytes) -> None:
        if not chunk:
            return
        if not self._running:
            self.start()
        try:
            self._in_queue.put_nowait(chunk)
        except queue.Full:
            # Drop oldest queued slice to stay real-time & never stall USB/Wi-Fi RX
            try:
                self._in_queue.get_nowait()
                self._in_queue.put_nowait(chunk)
            except Exception:
                pass

    def _read_jpegs(self) -> None:
        buf = bytearray()
        SOI = b"\xff\xd8"
        EOI = b"\xff\xd9"
        proc = self._proc
        while self._running and proc and proc.stdout:
            try:
                data = proc.stdout.read(4096)
                if not data:
                    break
                buf.extend(data)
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
                    jpg = bytes(buf[start : end + 2])
                    del buf[: end + 2]
                    self.last_jpeg = jpg
                    self.frames_decoded += 1
                    self._on_jpeg(jpg)
            except Exception:
                break

    def stop(self) -> None:
        self._running = False
        try:
            self._in_queue.put_nowait(None)
        except Exception:
            pass
        if self._debug_file:
            try:
                self._debug_file.close()
            except Exception:
                pass
            self._debug_file = None
        self.stop_recording()
        with self._lock:
            proc = self._proc
            self._proc = None
        if proc and proc.poll() is None:
            try:
                if proc.stdin:
                    proc.stdin.close()
                proc.terminate()
                proc.wait(timeout=2)
            except Exception:
                proc.kill()


class _DiscoveryProtocol(asyncio.DatagramProtocol):
    def __init__(self, pc_name: str, tcp_port: int) -> None:
        self.pc_name = pc_name
        self.tcp_port = tcp_port
        self.transport: Optional[asyncio.DatagramTransport] = None

    def connection_made(self, transport: asyncio.BaseTransport) -> None:
        self.transport = transport  # type: ignore

    def datagram_received(self, data: bytes, addr: tuple[str, int]) -> None:
        if b"GHOSTIFYCAST_DISCOVER" in data and self.transport:
            reply = json.dumps({
                "service": "ghostifycast",
                "name": self.pc_name,
                "port": self.tcp_port,
                "update_port": 53543,
                "ips": get_local_ips(),
                "version": "1.1.0",
            }).encode("utf-8")
            self.transport.sendto(reply, addr)


class WifiStreamServer:
    """Async TCP + UDP discovery server for GhostifyCast companion APK over Wi-Fi."""

    def __init__(
        self,
        on_video: Callable[[bytes, bool], None],
        on_audio: Callable[[bytes], None],
        on_event: Callable[[dict[str, Any]], None],
        discovery_port: int = DISCOVERY_PORT,
        stream_port: int = STREAM_PORT,
    ) -> None:
        self._on_video = on_video
        self._on_audio = on_audio
        self._on_event = on_event
        self.discovery_port = discovery_port
        self.stream_port = stream_port
        self.pc_name = socket.gethostname()
        self.config: dict[str, Any] = {
            "width": 1080,
            "height": 2340,
            "density_dpi": 420,
            "fps": 60,
            "bitrate": 8_000_000,
            "enable_audio": True,
            "stay_awake": True,
        }
        self._server: Optional[asyncio.AbstractServer] = None
        self._udp_transport: Optional[asyncio.DatagramTransport] = None
        self._clients: dict[str, asyncio.StreamWriter] = {}
        self._test_proc: Optional[subprocess.Popen[bytes]] = None
        self._test_thread: Optional[threading.Thread] = None
        self._test_running = False

    async def start(self) -> None:
        loop = asyncio.get_running_loop()
        try:
            self._server = await asyncio.start_server(
                self._handle_client,
                host="0.0.0.0",
                port=self.stream_port,
                reuse_address=True,
            )
        except OSError as exc:
            self._on_event({"type": "log", "message": f"Wi-Fi TCP {self.stream_port} unavailable: {exc}"})
        try:
            self._udp_transport, _ = await loop.create_datagram_endpoint(
                lambda: _DiscoveryProtocol(self.pc_name, self.stream_port),
                local_addr=("0.0.0.0", self.discovery_port),
                allow_broadcast=True,
            )
        except Exception as exc:
            self._on_event({"type": "log", "message": f"UDP discovery skipped: {exc}"})

    async def stop(self) -> None:
        self.stop_self_test()
        for writer in list(self._clients.values()):
            try:
                writer.write(build_sink_not_available().encode())
                writer.close()
            except Exception:
                pass
        self._clients.clear()
        if self._udp_transport:
            self._udp_transport.close()
            self._udp_transport = None
        if self._server:
            self._server.close()
            await self._server.wait_closed()
            self._server = None

    async def send_stay_awake_all(self, enabled: bool) -> None:
        self.config["stay_awake"] = bool(enabled)
        pkt = build_stay_awake(bool(enabled)).encode()
        for writer in list(self._clients.values()):
            try:
                if not writer.is_closing():
                    writer.write(pkt)
                    await writer.drain()
            except Exception:
                pass

    async def _handle_client(self, reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        try:
            sock = writer.get_extra_info("socket")
            if sock is not None:
                sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 1024 * 1024)
        except Exception:
            pass
        addr = writer.get_extra_info("peername")
        client_id = f"wifi-{addr[0]}:{addr[1]}" if addr else "wifi-client"
        self._clients[client_id] = writer
        parser = FrameParser()

        device_info = {
            "id": client_id,
            "name": f"Android ({addr[0]})" if addr else "Android Wi-Fi",
            "ip": addr[0] if addr else "",
            "mode": "wifi_apk",
        }
        self._on_event({"type": "connected", "mode": "wifi_apk", "device": device_info})

        # Immediately announce sink availability
        writer.write(
            build_sink_available(
                self.config["width"],
                self.config["height"],
                self.config["density_dpi"],
                self.config["fps"],
                self.config["bitrate"],
                self.config["enable_audio"],
            ).encode()
        )
        writer.write(build_stay_awake(bool(self.config.get("stay_awake", True))).encode())
        await writer.drain()

        async def heartbeat() -> None:
            while client_id in self._clients and not writer.is_closing():
                await asyncio.sleep(1.0)
                try:
                    writer.write(build_sink_heartbeat().encode())
                    await writer.drain()
                except Exception:
                    break

        hb_task = asyncio.create_task(heartbeat())
        try:
            while True:
                chunk = await reader.read(32768)
                if not chunk:
                    break
                for frame in parser.feed(chunk):
                    if frame.service_id == SERVICE_DISPLAY:
                        if frame.message_id == MSG_SOURCE_READY:
                            writer.write(
                                build_sink_available(
                                    self.config["width"],
                                    self.config["height"],
                                    self.config["density_dpi"],
                                    self.config["fps"],
                                    self.config["bitrate"],
                                    self.config["enable_audio"],
                                ).encode()
                            )
                            await writer.drain()
                        elif frame.message_id in (MSG_VIDEO_FRAME, MSG_VIDEO_KEYFRAME):
                            self._on_video(frame.payload, frame.message_id == MSG_VIDEO_KEYFRAME)
                        elif frame.message_id == MSG_RESOLUTION_CHANGE:
                            res = parse_resolution_change(frame.payload)
                            if res:
                                self._on_event({"type": "resolution", "width": res[0], "height": res[1]})
                        elif frame.message_id == MSG_PHONE_INFO:
                            info = parse_phone_info(frame.payload)
                            device_info["name"] = info["name"]
                            device_info["model_version"] = info["model_version"]
                            self._on_event({"type": "phone_info", "info": info, "device": device_info})
                    elif frame.service_id == SERVICE_CONTROL_AUDIO:
                        if frame.message_id == MSG_AUDIO_PCM:
                            self._on_audio(frame.payload)
                        elif frame.message_id == MSG_SOURCE_HEARTBEAT:
                            pass
                        elif frame.message_id == MSG_DEVICE_TEMP:
                            tinfo = parse_device_temp(frame.payload)
                            if tinfo:
                                self._on_event({"type": "device_temp", **tinfo})
        except Exception as exc:
            self._on_event({"type": "log", "message": f"Wi-Fi client error: {exc}"})
        finally:
            hb_task.cancel()
            self._clients.pop(client_id, None)
            try:
                writer.close()
                await writer.wait_closed()
            except Exception:
                pass
            self._on_event({"type": "disconnected", "mode": "wifi_apk", "device_id": client_id})

    def start_self_test(self) -> dict[str, Any]:
        """Connect a simulated Android APK over TCP 127.0.0.1:53541 using ffmpeg testsrc."""
        ffmpeg = shutil.which("ffmpeg")
        if not ffmpeg:
            return {"ok": False, "error": "ffmpeg not found on PATH."}
        if self._test_running:
            return {"ok": True, "already_running": True}
        self._test_running = True
        self._test_thread = threading.Thread(
            target=self._run_test_sender, args=(ffmpeg,), daemon=True, name="GhostifySelfTest"
        )
        self._test_thread.start()
        return {"ok": True}

    def stop_self_test(self) -> None:
        self._test_running = False
        if self._test_proc and self._test_proc.poll() is None:
            self._test_proc.terminate()
            try:
                self._test_proc.wait(timeout=2)
            except Exception:
                self._test_proc.kill()
        self._test_proc = None

    def _run_test_sender(self, ffmpeg: str) -> None:
        import struct
        sock: Optional[socket.socket] = None
        try:
            sock = socket.create_connection(("127.0.0.1", self.stream_port), timeout=3)
            # Send phone info + resolution announcement
            sock.sendall(Frame(SERVICE_DISPLAY, MSG_SOURCE_READY, b"").encode())
            sock.sendall(Frame(SERVICE_DISPLAY, MSG_PHONE_INFO, b"GhostifyCast Virtual Phone,TestDevice 14").encode())
            sock.sendall(Frame(SERVICE_DISPLAY, MSG_RESOLUTION_CHANGE, struct.pack(">ii", 540, 960)).encode())

            cmd = [
                ffmpeg,
                "-loglevel", "error",
                "-re",
                "-f", "lavfi", "-i", "testsrc2=size=540x960:rate=30",
                "-vcodec", "libx264",
                "-preset", "ultrafast",
                "-tune", "zerolatency",
                "-pix_fmt", "yuv420p",
                "-g", "30",
                "-f", "h264",
                "pipe:1",
            ]
            self._test_proc = subprocess.Popen(
                cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, creationflags=NO_WINDOW
            )
            while self._test_running and self._test_proc.stdout:
                data = self._test_proc.stdout.read(32768)
                if not data:
                    break
                is_key = b"\x00\x00\x00\x01\x67" in data or b"\x00\x00\x00\x01\x65" in data
                msg_id = MSG_VIDEO_KEYFRAME if is_key else MSG_VIDEO_FRAME
                sock.sendall(Frame(SERVICE_DISPLAY, msg_id, data).encode())
        except Exception as exc:
            self._on_event({"type": "log", "message": f"Self-test ended: {exc}"})
        finally:
            self._test_running = False
            if sock:
                try:
                    sock.close()
                except Exception:
                    pass
