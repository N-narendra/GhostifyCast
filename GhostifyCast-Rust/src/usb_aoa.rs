//! Native Rust USB No-Debug AOA (Android Open Accessory) manager via rusb/libusb.
//! Uses dedicated reader & writer OS threads with zero GIL contention.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rusb::{Context, Device, DeviceHandle, Direction, TransferType, UsbContext};

use crate::protocol::{
    build_sink_available, build_sink_heartbeat, build_sink_not_available, build_stay_awake,
    parse_device_temp, parse_phone_info, parse_resolution_change, FrameParser, MSG_AUDIO_PCM,
    MSG_DEVICE_TEMP, MSG_PHONE_INFO, MSG_RESOLUTION_CHANGE, MSG_SOURCE_HEARTBEAT,
    MSG_SOURCE_READY, MSG_VIDEO_FRAME, MSG_VIDEO_KEYFRAME, SERVICE_CONTROL_AUDIO, SERVICE_DISPLAY,
};

const AOA_VID: u16 = 0x18D1;
const AOA_PIDS: &[u16] = &[0x2D00, 0x2D01, 0x2D02, 0x2D03, 0x2D04, 0x2D05];
const AOA_GET_PROTOCOL: u8 = 51;
const AOA_SEND_STRING: u8 = 52;
const AOA_START: u8 = 53;

const ANDROID_VIDS: &[u16] = &[
    0x18D1, // Google / Pixel / AOA
    0x04E8, // Samsung (Phones & Galaxy Tablets)
    0x2A70, // OnePlus
    0x22D9, // OPPO / OnePlus / Realme
    0x2717, // Xiaomi / Redmi / POCO
    0x12D1, // Huawei / Honor
    0x2A45, // Meizu
    0x0BB4, // HTC
    0x0FCE, // Sony
    0x22B8, // Motorola
    0x1004, // LG
    0x0E8D, // MediaTek
    0x19D2, // ZTE
    0x2D95, // vivo
    0x2B0E, // Nothing / Smartisan
    0x2970, // OnePlus (legacy)
    0x17EF, // Lenovo Tablets
    0x1949, // Amazon Fire Tablets
    0x0489, // Nokia / Foxconn
    0x2E04, // HMD / Nokia
    0x05C6, // Qualcomm
    0x1BBB, // TCL / Alcatel
    0x109B, // Hisense
    0x1F3A, // Allwinner
    0x2207, // Rockchip
    0x1782, // Unisoc / Spreadtrum
    0x2B4C, // OnePlus / Realme alt
];

pub fn vendor_name(vid: u16) -> &'static str {
    match vid {
        0x18D1 => "Google / Android AOA",
        0x04E8 => "Samsung",
        0x2A70 => "OnePlus",
        0x22D9 => "OPPO / OnePlus / Realme",
        0x2717 => "Xiaomi / Redmi / POCO",
        0x12D1 => "Huawei / Honor",
        0x22B8 => "Motorola",
        0x1004 => "LG",
        0x0FCE => "Sony",
        0x0BB4 => "HTC",
        0x2D95 => "vivo",
        0x17EF => "Lenovo",
        0x1949 => "Amazon Fire",
        0x0E8D => "MediaTek",
        0x05C6 => "Qualcomm",
        0x19D2 => "ZTE",
        0x2B0E => "Nothing",
        0x2970 => "OnePlus",
        0x0489 | 0x2E04 => "Nokia / HMD",
        0x1BBB => "TCL / Alcatel",
        0x109B => "Hisense",
        0x2A45 => "Meizu",
        0x1F3A => "Allwinner",
        0x2207 => "Rockchip",
        0x1782 => "Unisoc",
        _ => "USB Device",
    }
}

#[derive(Clone, serde::Serialize)]
pub struct UsbScanEntry {
    pub vid: String,
    pub pid: String,
    pub id: String,
    pub vendor: String,
    pub is_aoa: bool,
    pub is_android: bool,
    pub can_open: bool,
    pub status: String,
}

pub fn list_usb_devices() -> Vec<UsbScanEntry> {
    let mut out = Vec::new();
    let Ok(ctx) = Context::new() else {
        return out;
    };
    let Ok(devs) = ctx.devices() else {
        return out;
    };
    for d in devs.iter() {
        let Ok(desc) = d.device_descriptor() else {
            continue;
        };
        let vid = desc.vendor_id();
        let pid = desc.product_id();
        let is_aoa = vid == AOA_VID && AOA_PIDS.contains(&pid);
        let is_android = is_aoa || ANDROID_VIDS.contains(&vid);
        let (can_open, status) = if is_android {
            match d.open() {
                Ok(_) => (
                    true,
                    if is_aoa {
                        "AOA Ready".to_string()
                    } else {
                        "WinUSB OK · Ready to switch to AOA".to_string()
                    },
                ),
                Err(rusb::Error::NotSupported) => (
                    false,
                    "Needs WinUSB/libusbK driver (use Zadig)".to_string(),
                ),
                Err(rusb::Error::Access) => (
                    false,
                    "Access denied — driver locked or needs WinUSB".to_string(),
                ),
                Err(e) => (false, format!("Open error: {e}")),
            }
        } else {
            (false, "Other USB".to_string())
        };
        out.push(UsbScanEntry {
            vid: format!("{vid:04X}"),
            pid: format!("{pid:04X}"),
            id: format!("{vid:04X}:{pid:04X}"),
            vendor: vendor_name(vid).to_string(),
            is_aoa,
            is_android,
            can_open,
            status,
        });
    }
    out
}

#[derive(Clone)]
pub enum AoaEvent {
    Connected(String),
    Disconnected,
    Resolution(i32, i32),
    PhoneInfo(String, String),
    DeviceTemp(f32, Option<i32>, bool),
    Video(bytes::Bytes, bool),
    Audio(bytes::Bytes),
    Status(String),
    Error(String),
    Log(String),
}

pub struct UsbAoaManager {
    running: Arc<AtomicBool>,
    stay_awake: Arc<AtomicBool>,
    stay_awake_dirty: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Default for UsbAoaManager {
    fn default() -> Self {
        Self::new()
    }
}

impl UsbAoaManager {
    pub fn new() -> Self {
        Self {
            running: Arc::new(AtomicBool::new(false)),
            stay_awake: Arc::new(AtomicBool::new(true)),
            stay_awake_dirty: Arc::new(AtomicBool::new(false)),
            handle: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn set_stay_awake(&self, enabled: bool) {
        self.stay_awake.store(enabled, Ordering::Relaxed);
        self.stay_awake_dirty.store(true, Ordering::Relaxed);
    }

    pub fn capabilities_note() -> (bool, String) {
        let Ok(ctx) = Context::new() else {
            return (false, "libusb context failed".to_string());
        };
        let Ok(devs) = ctx.devices() else {
            return (false, "Could not enumerate USB devices".to_string());
        };
        let mut aoa_hit = false;
        let mut android_hit = false;
        for d in devs.iter() {
            if let Ok(desc) = d.device_descriptor() {
                if desc.vendor_id() == AOA_VID && AOA_PIDS.contains(&desc.product_id()) {
                    aoa_hit = true;
                } else if ANDROID_VIDS.contains(&desc.vendor_id()) {
                    android_hit = true;
                }
            }
        }
        let note = if aoa_hit {
            "Native libusb ready · AOA accessory detected (18D1:2D00)"
        } else if android_hit {
            "Native libusb ready · Android USB device detected (auto-switch)"
        } else {
            "Native libusb ready"
        };
        (true, note.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start<F>(
        &mut self,
        width: i32,
        height: i32,
        dpi: i32,
        fps: i32,
        bitrate: i32,
        enable_audio: bool,
        generic_profile: bool,
        on_event: F,
    ) where
        F: Fn(AoaEvent) + Send + Sync + 'static,
    {
        self.stop();
        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let stay_awake = self.stay_awake.clone();
        let stay_awake_dirty = self.stay_awake_dirty.clone();
        let cb = Arc::new(on_event);

        self.handle = Some(thread::spawn(move || {
            let ctx = match Context::new() {
                Ok(c) => c,
                Err(e) => {
                    cb(AoaEvent::Error(format!("libusb init failed: {e}")));
                    running.store(false, Ordering::SeqCst);
                    return;
                }
            };

            let mut dev = find_aoa_device(&ctx);
            let mut last_driver_hint: Option<String> = None;
            if dev.is_none() {
                let mut switched = false;
                if let Ok(list) = ctx.devices() {
                    let mut android_seen = 0u32;
                    for cand in list.iter() {
                        if !running.load(Ordering::Relaxed) {
                            return;
                        }
                        if let Ok(desc) = cand.device_descriptor() {
                            let (vid, pid) = (desc.vendor_id(), desc.product_id());
                            if ANDROID_VIDS.contains(&vid) && !(vid == AOA_VID && AOA_PIDS.contains(&pid)) {
                                android_seen += 1;
                                let vname = vendor_name(vid);
                                cb(AoaEvent::Log(format!("USB scan candidate: {vname} ({vid:04X}:{pid:04X})")));
                                match cand.open() {
                                    Ok(h) => {
                                        cb(AoaEvent::Status(format!("Switching {vname} ({vid:04X}:{pid:04X}) to AOA…")));
                                        match send_aoa_handshake(&h, generic_profile) {
                                            Ok(()) => {
                                                cb(AoaEvent::Log(format!("AOA handshake sent to {vname} ({vid:04X}:{pid:04X})")));
                                                switched = true;
                                                break;
                                            }
                                            Err(rusb::Error::NotFound) => {
                                                let msg = format!(
                                                    "{vname} ({vid:04X}:{pid:04X}) uses Windows' MTP driver instead of WinUSB — click Setup USB Driver (Zadig) → select {vname} ({vid:04X}:{pid:04X}) → WinUSB → Replace Driver."
                                                );
                                                cb(AoaEvent::Log(msg.clone()));
                                                last_driver_hint = Some(msg);
                                            }
                                            Err(e) => {
                                                let msg = format!("AOA handshake failed on {vname} ({vid:04X}:{pid:04X}): {e}");
                                                cb(AoaEvent::Log(msg.clone()));
                                                last_driver_hint = Some(msg);
                                            }
                                        }
                                    }
                                    Err(rusb::Error::NotFound) => {
                                        let msg = format!(
                                            "{vname} ({vid:04X}:{pid:04X}) uses an OEM/MTP driver instead of WinUSB — open USB Drivers tab → Setup USB Driver (Zadig) → select {vname} (or Composite Device) → WinUSB → Replace Driver."
                                        );
                                        cb(AoaEvent::Log(msg.clone()));
                                        last_driver_hint = Some(msg);
                                    }
                                    Err(rusb::Error::NotSupported) => {
                                        let msg = format!(
                                            "{vname} ({vid:04X}:{pid:04X}) detected — install WinUSB/libusbK driver (Zadig) or switch USB mode to File Transfer (MTP)."
                                        );
                                        cb(AoaEvent::Log(msg.clone()));
                                        last_driver_hint = Some(msg);
                                    }
                                    Err(rusb::Error::Access) => {
                                        let msg = format!(
                                            "{vname} ({vid:04X}:{pid:04X}) access denied — close Samsung Smart Switch/Kies or bind WinUSB driver."
                                        );
                                        cb(AoaEvent::Log(msg.clone()));
                                        last_driver_hint = Some(msg);
                                    }
                                    Err(e) => {
                                        let msg = format!("Cannot open {vname} ({vid:04X}:{pid:04X}): {e}");
                                        cb(AoaEvent::Log(msg.clone()));
                                        last_driver_hint = Some(msg);
                                    }
                                }
                            }
                        }
                    }
                    if android_seen == 0 {
                        cb(AoaEvent::Log("USB scan: 0 known Android VIDs exposed to libusb (check cable, MTP mode, or WinUSB driver).".to_string()));
                    }
                }
                if switched {
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while running.load(Ordering::Relaxed) && Instant::now() < deadline {
                        thread::sleep(Duration::from_millis(400));
                        dev = find_aoa_device(&ctx);
                        if dev.is_some() {
                            break;
                        }
                    }
                    if dev.is_none() {
                        cb(AoaEvent::Log("AOA handshake was sent, but device did not re-enumerate as 18D1:2D00 within 10s (try binding WinUSB to the AOA interface too).".to_string()));
                    }
                }
            }

            let Some(aoa_dev) = dev else {
                let msg = last_driver_hint.unwrap_or_else(|| {
                    "No Android AOA device found. Connect phone via USB, set File Transfer (MTP), or check USB Drivers tab.".to_string()
                });
                cb(AoaEvent::Error(msg.clone()));
                cb(AoaEvent::Status(msg));
                running.store(false, Ordering::SeqCst);
                return;
            };

            let desc = match aoa_dev.device_descriptor() {
                Ok(d) => d,
                Err(e) => {
                    cb(AoaEvent::Error(format!("Device descriptor error: {e}")));
                    running.store(false, Ordering::SeqCst);
                    return;
                }
            };
            let handle = match aoa_dev.open() {
                Ok(h) => h,
                Err(e) => {
                    cb(AoaEvent::Error(format!("Cannot open AOA USB device: {e}")));
                    running.store(false, Ordering::SeqCst);
                    return;
                }
            };
            let Some((iface, ep_in, ep_out)) = find_bulk_endpoints(&aoa_dev) else {
                cb(AoaEvent::Error("No AOA bulk endpoints found.".to_string()));
                running.store(false, Ordering::SeqCst);
                return;
            };
            if let Err(e) = handle.claim_interface(iface) {
                cb(AoaEvent::Error(format!("Cannot claim AOA interface: {e}")));
                running.store(false, Ordering::SeqCst);
                return;
            }

            let dev_name = format!("Android AOA ({:04X}:{:04X})", desc.vendor_id(), desc.product_id());
            cb(AoaEvent::Connected(dev_name));

            let sink_ready = Arc::new(AtomicBool::new(false));
            let sink_ready_w = sink_ready.clone();
            let running_w = running.clone();
            let handle_arc = Arc::new(handle);
            let handle_w = handle_arc.clone();
            let cb_w = cb.clone();
            let sink_msg = build_sink_available(width, height, dpi, fps, bitrate, enable_audio);
            let hb_msg = build_sink_heartbeat();

            let writer = thread::spawn(move || {
                let mut announced = false;
                while running_w.load(Ordering::Relaxed) {
                    if !announced || sink_ready_w.swap(false, Ordering::AcqRel) {
                        let _ = handle_w.write_bulk(ep_out, &sink_msg, Duration::from_millis(800));
                        let sa = build_stay_awake(stay_awake.load(Ordering::Relaxed));
                        let _ = handle_w.write_bulk(ep_out, &sa, Duration::from_millis(800));
                        stay_awake_dirty.store(false, Ordering::Relaxed);
                        if !announced {
                            announced = true;
                            cb_w(AoaEvent::Log("Sent MSG_SINK_AVAILABLE (Rust AOA).".to_string()));
                        }
                    } else if stay_awake_dirty.swap(false, Ordering::AcqRel) {
                        let sa = build_stay_awake(stay_awake.load(Ordering::Relaxed));
                        let _ = handle_w.write_bulk(ep_out, &sa, Duration::from_millis(800));
                    } else {
                        let _ = handle_w.write_bulk(ep_out, &hb_msg, Duration::from_millis(800));
                    }
                    thread::sleep(Duration::from_secs(1));
                }
                let _ = handle_w.write_bulk(ep_out, &build_sink_not_available(), Duration::from_millis(400));
            });

            let mut buf = vec![0u8; 131_072];
            let mut parser = FrameParser::new();
            let mut frames = Vec::with_capacity(16);

            while running.load(Ordering::Relaxed) {
                match handle_arc.read_bulk(ep_in, &mut buf, Duration::from_millis(150)) {
                    Ok(n) if n > 0 => {
                        frames.clear();
                        if parser.feed(&buf[..n], &mut frames).is_ok() {
                            for f in frames.drain(..) {
                                match (f.service_id, f.message_id) {
                                    (SERVICE_DISPLAY, MSG_SOURCE_READY) => {
                                        sink_ready.store(true, Ordering::Release);
                                    }
                                    (SERVICE_DISPLAY, MSG_VIDEO_FRAME) => {
                                        cb(AoaEvent::Video(f.payload, false));
                                    }
                                    (SERVICE_DISPLAY, MSG_VIDEO_KEYFRAME) => {
                                        cb(AoaEvent::Video(f.payload, true));
                                    }
                                    (SERVICE_DISPLAY, MSG_RESOLUTION_CHANGE) => {
                                        if let Some((w, h)) = parse_resolution_change(&f.payload) {
                                            cb(AoaEvent::Resolution(w, h));
                                        }
                                    }
                                    (SERVICE_DISPLAY, MSG_PHONE_INFO) => {
                                        let (name, mv) = parse_phone_info(&f.payload);
                                        cb(AoaEvent::PhoneInfo(name, mv));
                                    }
                                    (SERVICE_CONTROL_AUDIO, MSG_AUDIO_PCM) => {
                                        cb(AoaEvent::Audio(f.payload));
                                    }
                                    (SERVICE_CONTROL_AUDIO, MSG_DEVICE_TEMP) => {
                                        if let Some(t) = parse_device_temp(&f.payload) {
                                            cb(AoaEvent::DeviceTemp(t.temp_c, t.battery, t.charging));
                                        }
                                    }
                                    (SERVICE_CONTROL_AUDIO, MSG_SOURCE_HEARTBEAT) => {}
                                    _ => {}
                                }
                            }
                        }
                    }
                    Ok(_) | Err(rusb::Error::Timeout) => continue,
                    Err(e) => {
                        cb(AoaEvent::Error(format!("AOA read ended: {e}")));
                        break;
                    }
                }
            }

            running.store(false, Ordering::SeqCst);
            let _ = writer.join();
            let _ = handle_arc.release_interface(iface);
            cb(AoaEvent::Disconnected);
        }));
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn find_aoa_device(ctx: &Context) -> Option<Device<Context>> {
    let devs = ctx.devices().ok()?;
    for d in devs.iter() {
        if let Ok(desc) = d.device_descriptor() {
            if desc.vendor_id() == AOA_VID && AOA_PIDS.contains(&desc.product_id()) {
                return Some(d);
            }
        }
    }
    None
}

fn find_bulk_endpoints(dev: &Device<Context>) -> Option<(u8, u8, u8)> {
    let cfg = dev.active_config_descriptor().ok()?;
    for iface in cfg.interfaces() {
        for desc in iface.descriptors() {
            let mut ep_in = None;
            let mut ep_out = None;
            for ep in desc.endpoint_descriptors() {
                if ep.transfer_type() == TransferType::Bulk {
                    match ep.direction() {
                        Direction::In => ep_in = Some(ep.address()),
                        Direction::Out => ep_out = Some(ep.address()),
                    }
                }
            }
            if let (Some(i), Some(o)) = (ep_in, ep_out) {
                return Some((desc.interface_number(), i, o));
            }
        }
    }
    None
}

fn send_aoa_handshake(handle: &DeviceHandle<Context>, generic: bool) -> rusb::Result<()> {
    let mut proto = [0u8; 2];
    handle.read_control(0xC0, AOA_GET_PROTOCOL, 0, 0, &mut proto, Duration::from_secs(2))?;
    let ver = u16::from_le_bytes(proto);
    if ver < 1 {
        return Err(rusb::Error::NotSupported);
    }
    let model = if generic {
        "Android USB Display"
    } else {
        "GhostifyCast Android Display"
    };
    let strings = [
        (0u16, "GhostifyCast"),
        (1, model),
        (2, "GhostifyCast Low-Latency USB Display"),
        (3, "1.0"),
        (4, "https://github.com/genymobile/scrcpy"),
        (5, "GHOSTIFYCAST-0001"),
    ];
    for (idx, val) in strings {
        let mut payload = val.as_bytes().to_vec();
        payload.push(0);
        handle.write_control(0x40, AOA_SEND_STRING, 0, idx, &payload, Duration::from_secs(2))?;
    }
    handle.write_control(0x40, AOA_START, 0, 0, &[], Duration::from_secs(2))?;
    Ok(())
}
