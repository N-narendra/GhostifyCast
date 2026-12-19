//! Native Rust async Wi-Fi stream server (TCP 53541 + UDP discovery 53540 + prompt broadcast 53544).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::{mpsc, Mutex};

use crate::protocol::{
    build_sink_available, build_sink_heartbeat, build_stay_awake, parse_device_temp,
    parse_phone_info, parse_resolution_change, FrameParser, DISCOVERY_PORT, MSG_AUDIO_PCM,
    MSG_DEVICE_TEMP, MSG_PHONE_INFO, MSG_RESOLUTION_CHANGE, MSG_SOURCE_HEARTBEAT,
    MSG_SOURCE_READY, MSG_VIDEO_FRAME, MSG_VIDEO_KEYFRAME, PROMPT_PORT, SERVICE_CONTROL_AUDIO,
    SERVICE_DISPLAY, STREAM_PORT, UPDATE_PORT,
};
use crate::usb_aoa::AoaEvent;

pub fn get_local_ips() -> Vec<String> {
    let mut ips = Vec::new();
    if let Ok(ip) = local_ip_address::local_ip() {
        let s = ip.to_string();
        if !s.starts_with("127.") {
            ips.push(s);
        }
    }
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_, ip) in ifaces {
            if ip.is_ipv4() {
                let s = ip.to_string();
                if !s.starts_with("127.") && !s.starts_with("169.254.") && !ips.contains(&s) {
                    ips.push(s);
                }
            }
        }
    }
    if ips.is_empty() {
        ips.push("127.0.0.1".to_string());
    }
    ips
}

pub fn broadcast_wifi_prompt() -> Result<String, String> {
    let ips = get_local_ips();
    let host_ip = ips.first().cloned().unwrap_or_default();
    let payload = serde_json::json!({
        "cmd": "START_WIFI_CAST",
        "host": host_ip,
        "port": STREAM_PORT,
    })
    .to_string();
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_broadcast(true).map_err(|e| e.to_string())?;
    let _ = sock.send_to(payload.as_bytes(), ("255.255.255.255", PROMPT_PORT));
    for ip in &ips {
        let parts: Vec<&str> = ip.split('.').collect();
        if parts.len() == 4 {
            let bcast = format!("{}.{}.{}.255", parts[0], parts[1], parts[2]);
            let _ = sock.send_to(payload.as_bytes(), (bcast.as_str(), PROMPT_PORT));
        }
    }
    Ok(host_ip)
}

#[derive(Clone)]
pub struct WifiConfig {
    pub width: i32,
    pub height: i32,
    pub dpi: i32,
    pub fps: i32,
    pub bitrate: i32,
    pub enable_audio: bool,
    pub stay_awake: bool,
}

#[derive(Default)]
pub struct WifiHub {
    clients: Mutex<HashMap<String, mpsc::Sender<Vec<u8>>>>,
}

impl WifiHub {
    pub async fn send_stay_awake_all(&self, enabled: bool) {
        let pkt = build_stay_awake(enabled);
        let guard = self.clients.lock().await;
        for tx in guard.values() {
            let _ = tx.try_send(pkt.clone());
        }
    }

    pub async fn disconnect_all(&self) {
        // SERVICE_DISPLAY (0x0001), MSG_SINK_NOT_AVAILABLE (0x0002), len 0
        let pkt = crate::protocol::build_sink_not_available();
        let mut guard = self.clients.lock().await;
        for tx in guard.values() {
            let _ = tx.try_send(pkt.clone());
        }
        guard.clear();
    }
}

pub async fn run_udp_discovery() {
    let Ok(sock) = UdpSocket::bind(format!("0.0.0.0:{DISCOVERY_PORT}")).await else {
        return;
    };
    let pc_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "GhostifyCast-PC".to_string());
    let mut buf = [0u8; 1024];
    loop {
        if let Ok((n, addr)) = sock.recv_from(&mut buf).await {
            if buf[..n].windows(21).any(|w| w == b"GHOSTIFYCAST_DISCOVER") {
                let reply = serde_json::json!({
                    "service": "ghostifycast",
                    "name": pc_name,
                    "port": STREAM_PORT,
                    "update_port": UPDATE_PORT,
                    "ips": get_local_ips(),
                    "version": env!("CARGO_PKG_VERSION"),
                })
                .to_string();
                let _ = sock.send_to(reply.as_bytes(), addr).await;
            }
        }
    }
}

pub async fn run_tcp_server<F>(
    hub: Arc<WifiHub>,
    config: Arc<Mutex<WifiConfig>>,
    on_event: Arc<F>,
) where
    F: Fn(AoaEvent) + Send + Sync + 'static,
{
    let Ok(listener) = TcpListener::bind(format!("0.0.0.0:{STREAM_PORT}")).await else {
        on_event(AoaEvent::Error(format!("Wi-Fi TCP port {STREAM_PORT} already in use.")));
        return;
    };
    loop {
        let Ok((stream, addr)) = listener.accept().await else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        let hub_c = hub.clone();
        let cfg_c = config.clone();
        let cb = on_event.clone();
        tokio::spawn(async move {
            handle_client(stream, addr, hub_c, cfg_c, cb).await;
        });
    }
}

async fn handle_client<F>(
    stream: tokio::net::TcpStream,
    addr: SocketAddr,
    hub: Arc<WifiHub>,
    config: Arc<Mutex<WifiConfig>>,
    cb: Arc<F>,
) where
    F: Fn(AoaEvent) + Send + Sync + 'static,
{
    let client_id = format!("wifi-{addr}");
    let (mut reader, mut writer) = stream.into_split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(64);
    hub.clients.lock().await.insert(client_id.clone(), tx.clone());

    cb(AoaEvent::Connected(format!("Android ({})", addr.ip())));

    // Send initial config + stay awake
    {
        let c = cfg_snapshot(&config).await;
        let _ = tx.try_send(build_sink_available(
            c.width,
            c.height,
            c.dpi,
            c.fps,
            c.bitrate,
            c.enable_audio,
        ));
        let _ = tx.try_send(build_stay_awake(c.stay_awake));
    }

    let writer_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if writer.write_all(&msg).await.is_err() {
                break;
            }
        }
    });

    let tx_hb = tx.clone();
    let hb_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            if tx_hb.send(build_sink_heartbeat()).await.is_err() {
                break;
            }
        }
    });

    let mut parser = FrameParser::new();
    let mut frames = Vec::with_capacity(16);
    let mut buf = vec![0u8; 32 * 1024];

    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                frames.clear();
                if parser.feed(&buf[..n], &mut frames).is_err() {
                    break;
                }
                for f in frames.drain(..) {
                    match (f.service_id, f.message_id) {
                        (SERVICE_DISPLAY, MSG_SOURCE_READY) => {
                            let c = cfg_snapshot(&config).await;
                            let _ = tx.try_send(build_sink_available(
                                c.width,
                                c.height,
                                c.dpi,
                                c.fps,
                                c.bitrate,
                                c.enable_audio,
                            ));
                        }
                        (SERVICE_DISPLAY, MSG_VIDEO_FRAME) => cb(AoaEvent::Video(f.payload, false)),
                        (SERVICE_DISPLAY, MSG_VIDEO_KEYFRAME) => cb(AoaEvent::Video(f.payload, true)),
                        (SERVICE_DISPLAY, MSG_RESOLUTION_CHANGE) => {
                            if let Some((w, h)) = parse_resolution_change(&f.payload) {
                                cb(AoaEvent::Resolution(w, h));
                            }
                        }
                        (SERVICE_DISPLAY, MSG_PHONE_INFO) => {
                            let (name, mv) = parse_phone_info(&f.payload);
                            cb(AoaEvent::PhoneInfo(name, mv));
                        }
                        (SERVICE_CONTROL_AUDIO, MSG_AUDIO_PCM) => cb(AoaEvent::Audio(f.payload)),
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
    }

    hb_task.abort();
    writer_task.abort();
    hub.clients.lock().await.remove(&client_id);
    cb(AoaEvent::Disconnected);
}

async fn cfg_snapshot(cfg: &Arc<Mutex<WifiConfig>>) -> WifiConfig {
    cfg.lock().await.clone()
}
