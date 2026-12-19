package com.ghostifycast.companion;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/**
 * Clean-room 8-byte big-endian framed protocol matching GhostifyCast desktop.
 * Header: [serviceId: u16be] [messageId: u16be] [payloadLength: u32be] [payload]
 *
 * IMPORTANT: Android's USB Accessory kernel driver (f_accessory) requires large
 * bulk read() buffers (>= maxPacketSize, 16 KB recommended) and performs best
 * with single write() calls combining header + payload.
 */
public final class Protocol {
    public static final int HEADER_SIZE = 8;
    public static final int MAX_PAYLOAD_SIZE = 0x4FFFF8;

    public static final int SERVICE_CONTROL_AUDIO = 1;
    public static final int SERVICE_DISPLAY = 2;

    // Service 1 — Phone -> PC
    public static final int MSG_AUDIO_PCM = 4;
    public static final int MSG_SOURCE_HEARTBEAT = 10;
    public static final int MSG_DEVICE_TEMP = 13;

    // Service 1 — PC -> Phone
    public static final int MSG_SET_STAY_AWAKE = 14;

    // Service 2 — PC -> Phone
    public static final int MSG_SINK_AVAILABLE = 1;
    public static final int MSG_SINK_NOT_AVAILABLE = 2;
    public static final int MSG_SINK_TEST = 3;
    public static final int MSG_SINK_HEARTBEAT = 4;

    // Service 2 — Phone -> PC
    public static final int MSG_SOURCE_READY = 1;
    public static final int MSG_VIDEO_FRAME = 2;
    public static final int MSG_VIDEO_KEYFRAME = 3;
    public static final int MSG_RESOLUTION_CHANGE = 11;
    public static final int MSG_PHONE_INFO = 12;

    public static final int WIFI_DISCOVERY_PORT = 53540;
    public static final int WIFI_STREAM_PORT = 53541;

    private Protocol() {}

    public static final class Frame {
        public final int serviceId;
        public final int messageId;
        public final byte[] payload;

        public Frame(int serviceId, int messageId, byte[] payload) {
            this.serviceId = serviceId;
            this.messageId = messageId;
            this.payload = payload;
        }
    }

    /** Reusable zero-allocation buffer helper for single-syscall writes (eliminates GC heat/stutter). */
    public static byte[] writeFramePooled(OutputStream out, byte[] pool, int serviceId, int messageId, byte[] payload) throws IOException {
        int len = (payload == null) ? 0 : payload.length;
        if (len > MAX_PAYLOAD_SIZE) return pool;
        int total = HEADER_SIZE + len;
        byte[] packet = (pool != null && pool.length >= total) ? pool : new byte[Math.max(total, 65536)];
        packet[0] = (byte) ((serviceId >> 8) & 0xFF);
        packet[1] = (byte) (serviceId & 0xFF);
        packet[2] = (byte) ((messageId >> 8) & 0xFF);
        packet[3] = (byte) (messageId & 0xFF);
        packet[4] = (byte) ((len >> 24) & 0xFF);
        packet[5] = (byte) ((len >> 16) & 0xFF);
        packet[6] = (byte) ((len >> 8) & 0xFF);
        packet[7] = (byte) (len & 0xFF);
        if (len > 0) {
            System.arraycopy(payload, 0, packet, HEADER_SIZE, len);
        }
        out.write(packet, 0, total);
        out.flush();
        return packet;
    }

    /** Write header + payload in ONE single syscall (required for fast/reliable USB AOA). */
    public static void writeFrame(OutputStream out, int serviceId, int messageId, byte[] payload) throws IOException {
        writeFramePooled(out, null, serviceId, messageId, payload);
    }

    /** Buffered frame reader using 16 KB reads (safe on Android f_accessory). */
    public static final class FrameReader {
        private final InputStream in;
        private final byte[] ioBuf = new byte[16384];
        private byte[] acc = new byte[16384];
        private int accLen = 0;

        public FrameReader(InputStream in) {
            this.in = in;
        }

        public Frame readFrame() throws IOException {
            while (true) {
                if (accLen >= HEADER_SIZE) {
                    int serviceId = ((acc[0] & 0xFF) << 8) | (acc[1] & 0xFF);
                    int messageId = ((acc[2] & 0xFF) << 8) | (acc[3] & 0xFF);
                    int len = ((acc[4] & 0xFF) << 24)
                            | ((acc[5] & 0xFF) << 16)
                            | ((acc[6] & 0xFF) << 8)
                            | (acc[7] & 0xFF);
                    if (len < 0 || len > MAX_PAYLOAD_SIZE) {
                        throw new IOException("Invalid frame length: " + len);
                    }
                    int total = HEADER_SIZE + len;
                    if (accLen >= total) {
                        byte[] payload = new byte[len];
                        if (len > 0) System.arraycopy(acc, HEADER_SIZE, payload, 0, len);
                        int rem = accLen - total;
                        if (rem > 0) System.arraycopy(acc, total, acc, 0, rem);
                        accLen = rem;
                        return new Frame(serviceId, messageId, payload);
                    }
                }
                int n = in.read(ioBuf, 0, ioBuf.length);
                if (n < 0) throw new IOException("Stream closed");
                if (n == 0) continue;
                ensureCapacity(accLen + n);
                System.arraycopy(ioBuf, 0, acc, accLen, n);
                accLen += n;
            }
        }

        private void ensureCapacity(int needed) {
            if (needed <= acc.length) return;
            int next = Math.max(acc.length * 2, needed);
            byte[] grown = new byte[next];
            System.arraycopy(acc, 0, grown, 0, accLen);
            acc = grown;
        }
    }

    public static byte[] encodeResolution(int width, int height) {
        return ByteBuffer.allocate(8).order(ByteOrder.BIG_ENDIAN).putInt(width).putInt(height).array();
    }
}
