//! GhostifyCast 8-byte big-endian framed binary wire protocol.
//! Frame layout: [u16be service_id][u16be message_id][u32be payload_len][payload]

use bytes::{BufMut, Bytes, BytesMut};
use serde::{Deserialize, Serialize};

pub const HEADER_SIZE: usize = 8;
pub const MAX_PAYLOAD_SIZE: usize = 0x4FFFF8; // 5 MB pool minus 8-byte header

pub const SERVICE_CONTROL_AUDIO: u16 = 1;
pub const SERVICE_DISPLAY: u16 = 2;

// Service 1 — Phone -> PC
pub const MSG_AUDIO_PCM: u16 = 4;
pub const MSG_SOURCE_HEARTBEAT: u16 = 10;
pub const MSG_DEVICE_TEMP: u16 = 13;

// Service 1 — PC -> Phone
pub const MSG_SET_STAY_AWAKE: u16 = 14;

// Service 2 — PC -> Phone
pub const MSG_SINK_AVAILABLE: u16 = 1;
pub const MSG_SINK_NOT_AVAILABLE: u16 = 2;
pub const MSG_SINK_HEARTBEAT: u16 = 4;

// Service 2 — Phone -> PC
pub const MSG_SOURCE_READY: u16 = 1;
pub const MSG_VIDEO_FRAME: u16 = 2;
pub const MSG_VIDEO_KEYFRAME: u16 = 3;
pub const MSG_RESOLUTION_CHANGE: u16 = 11;
pub const MSG_PHONE_INFO: u16 = 12;

pub const DISCOVERY_PORT: u16 = 53540;
pub const STREAM_PORT: u16 = 53541;
pub const DEFAULT_HTTP_PORT: u16 = 53542;
pub const UPDATE_PORT: u16 = 53543;
pub const PROMPT_PORT: u16 = 53544;

// WebSocket binary message tags (matching GhostifyCast UI app.js)
pub const WS_TAG_AUDIO_PCM: u8 = 0x02;
pub const WS_TAG_H264_KEY: u8 = 0x03;
pub const WS_TAG_H264_DELTA: u8 = 0x04;

pub const AUDIO_SAMPLE_RATE: u32 = 44100;
pub const AUDIO_CHANNELS: u8 = 2;

#[derive(Debug, Clone)]
pub struct Frame {
    pub service_id: u16,
    pub message_id: u16,
    pub payload: Bytes,
}

impl Frame {
    pub fn encode(&self) -> Vec<u8> {
        let len = self.payload.len();
        let mut buf = Vec::with_capacity(HEADER_SIZE + len);
        buf.put_u16(self.service_id);
        buf.put_u16(self.message_id);
        buf.put_u32(len as u32);
        buf.extend_from_slice(&self.payload);
        buf
    }
}

pub struct FrameParser {
    buf: BytesMut,
}

impl Default for FrameParser {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameParser {
    pub fn new() -> Self {
        Self {
            buf: BytesMut::with_capacity(256 * 1024),
        }
    }

    pub fn feed(&mut self, data: &[u8], out: &mut Vec<Frame>) -> Result<(), String> {
        self.buf.extend_from_slice(data);
        while self.buf.len() >= HEADER_SIZE {
            let service_id = u16::from_be_bytes([self.buf[0], self.buf[1]]);
            let message_id = u16::from_be_bytes([self.buf[2], self.buf[3]]);
            let len = u32::from_be_bytes([self.buf[4], self.buf[5], self.buf[6], self.buf[7]]) as usize;
            if len > MAX_PAYLOAD_SIZE {
                self.buf.clear();
                return Err(format!("Invalid frame length: {len}"));
            }
            let total = HEADER_SIZE + len;
            if self.buf.len() < total {
                break;
            }
            let raw = self.buf.split_to(total).freeze();
            let payload = raw.slice(HEADER_SIZE..total);
            out.push(Frame {
                service_id,
                message_id,
                payload,
            });
        }
        Ok(())
    }
}

pub fn build_sink_available(
    width: i32,
    height: i32,
    density_dpi: i32,
    fps: i32,
    bitrate: i32,
    enable_audio: bool,
) -> Vec<u8> {
    let mut payload = BytesMut::with_capacity(24);
    payload.put_i32(width);
    payload.put_i32(height);
    payload.put_i32(density_dpi);
    payload.put_i32(fps);
    payload.put_i32(bitrate);
    payload.put_i32(if enable_audio { 1 } else { 0 });
    Frame {
        service_id: SERVICE_DISPLAY,
        message_id: MSG_SINK_AVAILABLE,
        payload: payload.freeze(),
    }
    .encode()
}

pub fn build_sink_heartbeat() -> Vec<u8> {
    Frame {
        service_id: SERVICE_DISPLAY,
        message_id: MSG_SINK_HEARTBEAT,
        payload: Bytes::new(),
    }
    .encode()
}

pub fn build_sink_not_available() -> Vec<u8> {
    Frame {
        service_id: SERVICE_DISPLAY,
        message_id: MSG_SINK_NOT_AVAILABLE,
        payload: Bytes::new(),
    }
    .encode()
}

pub fn build_stay_awake(enabled: bool) -> Vec<u8> {
    Frame {
        service_id: SERVICE_CONTROL_AUDIO,
        message_id: MSG_SET_STAY_AWAKE,
        payload: Bytes::from_static(if enabled { &[1u8] } else { &[0u8] }),
    }
    .encode()
}

pub fn parse_resolution_change(payload: &[u8]) -> Option<(i32, i32)> {
    if payload.len() < 8 {
        return None;
    }
    let w = i32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
    let h = i32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]);
    if w > 0 && h > 0 && w <= 8192 && h <= 8192 {
        Some((w, h))
    } else {
        None
    }
}

pub fn parse_phone_info(payload: &[u8]) -> (String, String) {
    let text = String::from_utf8_lossy(payload).trim().to_string();
    if let Some((name, rest)) = text.split_once(',') {
        let n = name.trim();
        (
            if n.is_empty() {
                "Android Device".to_string()
            } else {
                n.to_string()
            },
            rest.trim().to_string(),
        )
    } else {
        (
            if text.is_empty() {
                "Android Device".to_string()
            } else {
                text
            },
            String::new(),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceTempInfo {
    pub temp_c: f32,
    pub battery: Option<i32>,
    #[serde(default)]
    pub charging: bool,
}

pub fn parse_device_temp(payload: &[u8]) -> Option<DeviceTempInfo> {
    serde_json::from_slice::<DeviceTempInfo>(payload).ok()
}

/// Split Annex-B byte stream into individual NAL units (without start codes).
pub fn split_annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let n = data.len();
    let mut i = 0;
    while i + 3 < n {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            let sc_start = if i > 0 && data[i - 1] == 0 { i - 1 } else { i };
            starts.push((sc_start, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut nals = Vec::with_capacity(starts.len());
    for idx in 0..starts.len() {
        let pstart = starts[idx].1;
        let end = if idx + 1 < starts.len() {
            starts[idx + 1].0
        } else {
            n
        };
        if end > pstart {
            nals.push(&data[pstart..end]);
        }
    }
    nals
}

pub fn has_key_nal(payload: &[u8]) -> bool {
    if payload.len() > 4 && matches!(payload[4] & 0x1F, 5 | 7 | 8) {
        return true;
    }
    let mut i = 0;
    while i + 3 < payload.len() {
        if payload[i] == 0 && payload[i + 1] == 0 && payload[i + 2] == 1 {
            let nt = payload[i + 3] & 0x1F;
            if matches!(nt, 5 | 7 | 8) {
                return true;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    false
}
