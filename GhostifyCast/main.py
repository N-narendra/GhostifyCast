"""
GhostifyCast — Android Casting Studio (Inspired by RayrenSX/iPhoneMirror).

Supports:
  1. USB Debugging (ADB / scrcpy)
  2. USB No-Debug (Android Open Accessory + Companion APK)
  3. Wi-Fi Cast (Wireless ADB & direct APK LAN streaming)
"""

from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path

BASE_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(BASE_DIR))

from backend.server import GhostifyApp  # noqa: E402


class WindowApi:
    """Exposed to the frontend as window.pywebview.api for frameless chrome."""

    def __init__(self) -> None:
        self._window = None
        self._maximized = False
        self._fullscreen = False
        self._on_top = False

    def bind(self, window) -> None:
        self._window = window

    def minimize(self) -> None:
        if self._window:
            self._window.minimize()

    def toggle_maximize(self) -> bool:
        if not self._window:
            return False
        if self._maximized:
            self._window.restore()
            self._maximized = False
        else:
            self._window.maximize()
            self._maximized = True
        return self._maximized

    def toggle_fullscreen(self) -> bool:
        if not self._window:
            return False
        self._window.toggle_fullscreen()
        self._fullscreen = not self._fullscreen
        return self._fullscreen

    def set_on_top(self, value: bool) -> bool:
        self._on_top = bool(value)
        if self._window:
            self._window.on_top = self._on_top
        return self._on_top

    def close(self) -> None:
        if self._window:
            self._window.destroy()


def main() -> None:
    parser = argparse.ArgumentParser(description="GhostifyCast Android Casting Studio")
    parser.add_argument("--headless", action="store_true", help="Run backend server without desktop window")
    parser.add_argument("--port", type=int, default=53542, help="Local HTTP port")
    args = parser.parse_args()

    app = GhostifyApp(BASE_DIR, http_port=args.port)
    url = app.start_background()
    print(f"GhostifyCast running at {url}", flush=True)

    if args.headless:
        try:
            while True:
                time.sleep(1)
        except KeyboardInterrupt:
            app.shutdown()
        return

    import webview  # type: ignore

    api = WindowApi()
    win = webview.create_window(
        title="GhostifyCast",
        url=url,
        width=1280,
        height=800,
        min_size=(980, 640),
        frameless=True,
        easy_drag=False,
        background_color="#F1F5FB",
        js_api=api,
    )
    api.bind(win)
    try:
        webview.start(debug=False)
    finally:
        app.shutdown()


if __name__ == "__main__":
    main()
