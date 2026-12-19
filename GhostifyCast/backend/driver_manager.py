"""
Windows USB & Android driver inspector.

Queries live Windows PnP USB devices via PowerShell (no admin required) and
classifies each device using Windows USB/Android driver rules (ADB, WinUSB,
libusbK, Samsung dg_ssudbus, USBCCGP).
client (ADB, WinUSB, libusbK, libusb0, USBCCGP, Samsung dg_ssudbus, AOA,
and excluded non-phone HID/camera/Bluetooth/storage classes).
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from typing import Any

# Common Android USB Vendor IDs
ANDROID_VENDORS: dict[str, str] = {
    "18D1": "Google / AOA / Pixel",
    "04E8": "Samsung",
    "2717": "Xiaomi / Redmi / POCO",
    "12D1": "Huawei / Honor",
    "22D9": "OPPO / Realme / OnePlus",
    "2D95": "vivo / iQOO",
    "2A70": "OnePlus",
    "22B8": "Motorola",
    "0BB4": "HTC",
    "0FCE": "Sony",
    "1004": "LG",
    "0B05": "ASUS",
    "17EF": "Lenovo",
    "19D2": "ZTE / Nubia",
    "2A45": "Meizu",
    "05C6": "Qualcomm",
    "0E8D": "MediaTek",
    "1D91": "Unisoc / Spreadtrum",
    "2B0E": "Nothing",
    "2970": "Fairphone",
}

# Google AOA Product IDs (VID = 18D1)
AOA_PIDS: dict[str, str] = {
    "2D00": "AOA Accessory Mode",
    "2D01": "AOA Accessory + ADB Mode",
    "2D02": "AOA Audio Mode",
    "2D03": "AOA Audio + ADB Mode",
    "2D04": "AOA Accessory + Audio Mode",
    "2D05": "AOA Accessory + Audio + ADB Mode",
}

# Non-phone interface keywords exclusion logic
EXCLUDED_SERVICES = (
    "mouse", "keyboard", "hidusb", "kbdhid", "mouhid",
    "usbvideo", "bthusb", "bthenum", "pssd", "wlan", "wireless", "usbhub", "usbhub3",
)

VID_PID_RE = re.compile(r"VID_([0-9A-Fa-f]{4})&PID_([0-9A-Fa-f]{4})(?:&MI_([0-9A-Fa-f]{2}))?")


def _run_ps(script: str, timeout: int = 12) -> str:
    kwargs: dict[str, Any] = {
        "capture_output": True,
        "text": True,
        "timeout": timeout,
        "encoding": "utf-8",
        "errors": "replace",
    }
    if sys.platform == "win32":
        kwargs["creationflags"] = 0x08000000  # CREATE_NO_WINDOW
    proc = subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
        **kwargs,
    )
    return proc.stdout.strip()


def _classify_device(dev: dict[str, Any]) -> dict[str, Any]:
    instance_id = str(dev.get("InstanceId") or "")
    name = str(dev.get("FriendlyName") or "USB Device")
    service = str(dev.get("Service") or "").lower()
    cls = str(dev.get("Class") or "")
    manufacturer = str(dev.get("Manufacturer") or "")
    status = str(dev.get("Status") or "Unknown")

    m = VID_PID_RE.search(instance_id)
    vid = m.group(1).upper() if m else ""
    pid = m.group(2).upper() if m else ""
    mi = m.group(3).upper() if (m and m.group(3)) else ""

    vendor_name = ANDROID_VENDORS.get(vid, "")
    is_excluded = any(k in service for k in EXCLUDED_SERVICES) or any(
        k in name.lower() for k in ("root hub", "host controller", "bluetooth", "webcam", "mouse", "keyboard")
    )

    is_aoa = vid == "18D1" and pid in AOA_PIDS
    is_samsung_composite = service == "dg_ssudbus"
    is_adb_iface = ("adb" in name.lower()) or (cls.lower() in ("androidusbdeviceclass", "android_phone")) or (
        service == "winusb" and "adb" in name.lower()
    )
    is_mtp = cls.lower() in ("wpd",) or "mtp" in name.lower() or "ptp" in name.lower()

    # Classify driver family
    if is_aoa:
        driver_mode = "AOA_READY"
        driver_label = AOA_PIDS[pid]
        recommendation = "Ready for USB No-Debug casting (AOA). Bind WinUSB/libusbK to this interface only if needed."
        is_android_candidate = True
    elif is_adb_iface:
        driver_mode = "ADB_READY"
        driver_label = "ADB (USB Debugging)"
        recommendation = "Ready for low-latency scrcpy casting and mouse/keyboard control."
        is_android_candidate = True
    elif is_samsung_composite:
        driver_mode = "SAMSUNG_COMPOSITE"
        driver_label = "Samsung Composite (dg_ssudbus)"
        recommendation = "Samsung USB driver detected. Do NOT replace parent driver; switch to AOA or enable USB Debugging."
        is_android_candidate = True
    elif service == "libusbk":
        driver_mode = "LIBUSBK"
        driver_label = "libusbK (AOA/USB Cast)"
        recommendation = "Compatible with direct libusb/AOA bulk streaming."
        is_android_candidate = bool(vendor_name)
    elif service == "winusb":
        driver_mode = "WINUSB"
        driver_label = "WinUSB"
        recommendation = "Compatible with WinUSB / AOA / ADB."
        is_android_candidate = bool(vendor_name)
    elif service == "libusb0":
        driver_mode = "LIBUSB0"
        driver_label = "libusb0 (legacy)"
        recommendation = "Legacy libusb0 driver; WinUSB or libusbK is recommended on Windows 10/11."
        is_android_candidate = bool(vendor_name)
    elif service == "usbccgp":
        driver_mode = "USBCCGP"
        driver_label = "USB Composite Parent (usbccgp)"
        recommendation = "Keep usbccgp intact so MTP/charging/ADB keep working. Only bind WinUSB to the AOA child interface."
        is_android_candidate = bool(vendor_name) and not is_excluded
    elif is_mtp and (vendor_name or not is_excluded):
        driver_mode = "MTP_ONLY"
        driver_label = "MTP / File Transfer"
        recommendation = "Phone is in MTP mode without ADB. Install GhostifyCast APK and use USB No-Debug (AOA) or Wi-Fi."
        is_android_candidate = bool(vendor_name) or "android" in name.lower() or "phone" in name.lower() or "galaxy" in name.lower()
    else:
        driver_mode = "OTHER"
        driver_label = service or cls or "System"
        recommendation = ""
        is_android_candidate = bool(vendor_name) and not is_excluded

    return {
        "instance_id": instance_id,
        "name": name,
        "vid": vid,
        "pid": pid,
        "mi": mi,
        "vendor": vendor_name or manufacturer or "Unknown Vendor",
        "class": cls,
        "service": service or "none",
        "status": status,
        "driver_mode": driver_mode,
        "driver_label": driver_label,
        "is_aoa": is_aoa,
        "is_android_candidate": is_android_candidate,
        "is_excluded": is_excluded,
        "recommendation": recommendation,
    }


def scan_usb_drivers() -> dict[str, Any]:
    """Return categorized Windows USB devices and driver health summary."""
    if sys.platform != "win32":
        return {"devices": [], "android_devices": [], "summary": {}, "error": "Driver scanner supports Windows only."}

    ps_script = (
        "Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | "
        "Where-Object { $_.InstanceId -like 'USB\\VID_*' } | "
        "Select-Object FriendlyName,InstanceId,Class,Service,Status,Manufacturer | "
        "ConvertTo-Json -Depth 2 -Compress"
    )
    try:
        raw = _run_ps(ps_script)
        if not raw:
            return {
                "devices": [],
                "android_devices": [],
                "summary": {"total_usb": 0, "android_candidates": 0, "aoa_ready": 0, "adb_ready": 0},
                "error": None,
            }
        data = json.loads(raw)
        if isinstance(data, dict):
            data = [data]
    except Exception as exc:
        return {"devices": [], "android_devices": [], "summary": {}, "error": str(exc)}

    classified = [_classify_device(d) for d in data]
    android_devs = [d for d in classified if d["is_android_candidate"]]
    aoa_ready = sum(1 for d in android_devs if d["driver_mode"] == "AOA_READY")
    adb_ready = sum(1 for d in android_devs if d["driver_mode"] == "ADB_READY")
    winusb_ready = sum(1 for d in android_devs if d["driver_mode"] in ("WINUSB", "LIBUSBK"))

    return {
        "devices": classified,
        "android_devices": android_devs,
        "summary": {
            "total_usb": len(classified),
            "android_candidates": len(android_devs),
            "aoa_ready": aoa_ready,
            "adb_ready": adb_ready,
            "winusb_libusbk": winusb_ready,
        },
        "supported_drivers": [
            {
                "name": "WinUSB (Recommended)",
                "service": "winusb",
                "purpose": "Standard Microsoft driver for AOA accessory & ADB interfaces. No custom kernel driver required.",
                "status": "built-in",
            },
            {
                "name": "libusbK v3.0.7.0",
                "service": "libusbk",
                "purpose": "High-throughput bulk transfer driver for AOA USB video streaming.",
                "status": "optional",
            },
            {
                "name": "Samsung Composite (dg_ssudbus)",
                "service": "dg_ssudbus",
                "purpose": "Detected on Samsung Galaxy devices. Keep parent intact; bind WinUSB only to AOA child interface.",
                "status": "detected-safe",
            },
            {
                "name": "ADB WinUSB Interface",
                "service": "adb",
                "purpose": "Used by scrcpy & Wireless ADB for lowest-latency casting plus mouse/keyboard control.",
                "status": "adb-bundle",
            },
        ],
        "error": None,
    }
