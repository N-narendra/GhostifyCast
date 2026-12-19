"""
ADB / scrcpy v5.1 manager for GhostifyCast USB Debugging & Wireless ADB modes.

Powers rock-solid, battle-tested Android casting, audio forwarding, mouse/keyboard
control, screenshots, recordings, and one-click USB -> Wi-Fi wireless switching
using official genymobile/scrcpy binaries bundled in GhostifyCast/tools/scrcpy/.
"""

from __future__ import annotations

import re
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path
from typing import Any, Callable, Optional

NO_WINDOW = 0x08000000 if sys.platform == "win32" else 0


class ScrcpyManager:
    def __init__(self, base_dir: Path, on_event: Optional[Callable[[dict[str, Any]], None]] = None) -> None:
        self.base_dir = base_dir
        self.custom_dir: str = ""
        self._on_event = on_event
        self._procs: dict[str, subprocess.Popen[bytes]] = {}
        self._version_cache: Optional[str] = None

    def _find_exe(self, name: str) -> Optional[str]:
        candidates: list[Path] = []
        if self.custom_dir:
            candidates.append(Path(self.custom_dir) / name)
        candidates.append(self.base_dir / "tools" / "scrcpy" / name)
        candidates.append(self.base_dir / "tools" / name)
        for p in candidates:
            if p.is_file():
                return str(p)
        return shutil.which(name)

    @property
    def adb_path(self) -> Optional[str]:
        return self._find_exe("adb.exe" if sys.platform == "win32" else "adb")

    @property
    def scrcpy_path(self) -> Optional[str]:
        return self._find_exe("scrcpy.exe" if sys.platform == "win32" else "scrcpy")

    def scrcpy_version(self) -> Optional[str]:
        if self._version_cache:
            return self._version_cache
        sc = self.scrcpy_path
        if not sc:
            return None
        try:
            proc = subprocess.run(
                [sc, "--version"],
                capture_output=True,
                text=True,
                timeout=5,
                encoding="utf-8",
                errors="replace",
                creationflags=NO_WINDOW,
            )
            first = (proc.stdout or "").splitlines()[0].strip() if proc.stdout else ""
            if first:
                self._version_cache = first.split("<")[0].strip()
                return self._version_cache
        except Exception:
            pass
        return None

    def status(self) -> dict[str, Any]:
        active = [s for s, p in list(self._procs.items()) if p.poll() is None]
        return {
            "adb_path": self.adb_path,
            "scrcpy_path": self.scrcpy_path,
            "scrcpy_version": self.scrcpy_version(),
            "adb_available": self.adb_path is not None,
            "scrcpy_available": self.scrcpy_path is not None,
            "active_sessions": active,
        }

    def _run_adb(self, args: list[str], timeout: int = 10) -> tuple[int, str, str]:
        adb = self.adb_path
        if not adb:
            return -1, "", "adb.exe not found."
        try:
            proc = subprocess.run(
                [adb, *args],
                capture_output=True,
                text=True,
                timeout=timeout,
                encoding="utf-8",
                errors="replace",
                creationflags=NO_WINDOW,
            )
            return proc.returncode, proc.stdout.strip(), proc.stderr.strip()
        except Exception as exc:
            return -1, "", str(exc)

    def list_devices(self) -> dict[str, Any]:
        adb = self.adb_path
        if not adb:
            return {"devices": [], "error": "adb.exe not found", "adb_available": False}
        rc, out, err = self._run_adb(["devices", "-l"])
        if rc != 0:
            return {"devices": [], "error": err or "Failed to run adb devices", "adb_available": True}
        devices: list[dict[str, Any]] = []
        active = set(s for s, p in list(self._procs.items()) if p.poll() is None)
        for line in out.splitlines()[1:]:
            line = line.strip()
            if not line:
                continue
            parts = line.split()
            if len(parts) < 2:
                continue
            serial, state = parts[0], parts[1]
            meta: dict[str, str] = {}
            for tok in parts[2:]:
                if ":" in tok:
                    k, v = tok.split(":", 1)
                    meta[k] = v
            transport = "wifi" if re.match(r"^\d+\.\d+\.\d+\.\d+:\d+$", serial) or "_adb-tls" in serial else "usb"
            devices.append({
                "id": serial,
                "serial": serial,
                "state": state,
                "model": meta.get("model", serial).replace("_", " "),
                "product": meta.get("product", ""),
                "device": meta.get("device", ""),
                "transport": transport,
                "mode": "adb_wifi" if transport == "wifi" else "adb_usb",
                "ready": state == "device",
                "casting": serial in active,
            })
        return {"devices": devices, "error": None, "adb_available": True}

    def get_device_ip(self, serial: str) -> Optional[str]:
        """Query Android device's Wi-Fi IPv4 address over ADB."""
        for cmd in (
            ["-s", serial, "shell", "ip", "route"],
            ["-s", serial, "shell", "ip", "-f", "inet", "addr", "show", "wlan0"],
        ):
            rc, out, _ = self._run_adb(cmd, timeout=6)
            if rc == 0 and out:
                m = re.search(r"src\s+(\d+\.\d+\.\d+\.\d+)", out) or re.search(r"inet\s+(\d+\.\d+\.\d+\.\d+)/", out)
                if m:
                    ip = m.group(1)
                    if not ip.startswith("127."):
                        return ip
        return None

    def switch_usb_to_wifi(self, serial: str, port: int = 5555) -> dict[str, Any]:
        """One-click USB -> Wireless ADB: detect phone IP, enable tcpip, and connect."""
        ip = self.get_device_ip(serial)
        rc, out, err = self._run_adb(["-s", serial, "tcpip", str(port)], timeout=10)
        if rc != 0:
            return {"ok": False, "output": err or out or "Failed to enable TCP/IP mode."}
        if not ip:
            return {
                "ok": False,
                "ip": None,
                "output": f"TCP/IP {port} enabled! Could not auto-read Wi-Fi IP — connect phone to Wi-Fi and enter IP:{port} manually.",
            }
        time.sleep(1.2)
        conn = self.wifi_connect(f"{ip}:{port}")
        return {
            "ok": conn["ok"],
            "ip": ip,
            "target": f"{ip}:{port}",
            "output": f"Phone IP {ip} -> {conn['output']}",
        }

    def wifi_pair(self, host_port: str, pairing_code: str) -> dict[str, Any]:
        rc, out, err = self._run_adb(["pair", host_port.strip(), pairing_code.strip()], timeout=15)
        ok = rc == 0 and "successfully" in (out + err).lower()
        return {"ok": ok, "output": out or err}

    def wifi_connect(self, host_port: str) -> dict[str, Any]:
        target = host_port.strip()
        if ":" not in target:
            target = f"{target}:5555"
        rc, out, err = self._run_adb(["connect", target], timeout=12)
        text = (out + " " + err).strip()
        ok = rc == 0 and ("connected to" in text.lower() or "already connected" in text.lower())
        return {"ok": ok, "output": text, "target": target}

    def enable_tcpip(self, serial: str, port: int = 5555) -> dict[str, Any]:
        rc, out, err = self._run_adb(["-s", serial, "tcpip", str(port)], timeout=10)
        return {"ok": rc == 0, "output": out or err}

    def capture_screenshot(self, serial: str, output_path: Path) -> dict[str, Any]:
        """Capture a crisp lossless PNG directly from Android via adb screencap."""
        adb = self.adb_path
        if not adb:
            return {"ok": False, "error": "adb.exe not found."}
        try:
            proc = subprocess.run(
                [adb, "-s", serial, "exec-out", "screencap", "-p"],
                capture_output=True,
                timeout=10,
                creationflags=NO_WINDOW,
            )
            if proc.returncode != 0 or not proc.stdout.startswith(b"\x89PNG"):
                return {"ok": False, "error": "screencap failed (is device unlocked & authorized?)."}
            output_path.write_bytes(proc.stdout)
            return {"ok": True, "file": output_path.name, "bytes": len(proc.stdout)}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    def start_scrcpy(
        self,
        serial: str,
        max_size: int = 1280,
        max_fps: int = 60,
        bit_rate: str = "8M",
        audio: bool = True,
        stay_awake: bool = True,
        turn_screen_off: bool = False,
        always_on_top: bool = False,
        video_codec: str = "h264",
        record_path: Optional[str] = None,
    ) -> dict[str, Any]:
        scrcpy = self.scrcpy_path
        if not scrcpy:
            return {
                "ok": False,
                "error": "scrcpy.exe not found. Run scripts/download_scrcpy.ps1 or set path in Settings.",
            }

        self.stop_scrcpy(serial)
        cmd = [
            scrcpy,
            "-s", serial,
            "--window-title", f"GhostifyCast · {serial}",
            "--video-codec", video_codec,
            "--video-bit-rate", bit_rate,
            "--max-fps", str(max_fps),
        ]
        if max_size and max_size > 0:
            cmd += ["--max-size", str(max_size)]
        if not audio:
            cmd += ["--no-audio"]
        if stay_awake:
            cmd += ["--stay-awake"]
        if turn_screen_off:
            cmd += ["--turn-screen-off"]
        if always_on_top:
            cmd += ["--always-on-top"]
        if record_path:
            cmd += ["--record", record_path]

        try:
            proc = subprocess.Popen(
                cmd,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                creationflags=NO_WINDOW,
            )
            self._procs[serial] = proc
            if self._on_event:
                self._on_event({
                    "type": "scrcpy_started",
                    "serial": serial,
                    "pid": proc.pid,
                    "version": self.scrcpy_version() or "scrcpy",
                })

            def watch() -> None:
                _, err_bytes = proc.communicate()
                self._procs.pop(serial, None)
                err_txt = (err_bytes or b"").decode("utf-8", errors="replace").strip()
                if self._on_event:
                    self._on_event({
                        "type": "scrcpy_stopped",
                        "serial": serial,
                        "returncode": proc.returncode,
                        "error": err_txt[-400:] if proc.returncode not in (0, None, 15, -15, 1) and err_txt else "",
                    })

            threading.Thread(target=watch, daemon=True, name=f"scrcpy-watch-{serial}").start()
            return {"ok": True, "pid": proc.pid, "command": " ".join(cmd)}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    def stop_scrcpy(self, serial: str) -> dict[str, Any]:
        proc = self._procs.pop(serial, None)
        if proc and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
            return {"ok": True, "stopped": True}
        return {"ok": True, "stopped": False}

    def stop_all(self) -> None:
        for serial in list(self._procs.keys()):
            self.stop_scrcpy(serial)
