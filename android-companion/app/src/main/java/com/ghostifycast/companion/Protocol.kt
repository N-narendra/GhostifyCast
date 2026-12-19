package com.ghostifycast.companion

import java.io.DataInputStream
import java.io.DataOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Clean-room 8-byte big-endian framed protocol matching GhostifyCast desktop.
 *
 * Header: [serviceId: u16be] [messageId: u16be] [payloadLength: u32be] [payload: byte[N]]
 */
object Protocol {
    const val MAX_PAYLOAD_SIZE = 0x4FFFF8

    const val SERVICE_CONTROL_AUDIO = 1
    const val SERVICE_DISPLAY = 2

    // Service 1 — Phone -> PC
    const val MSG_AUDIO_PCM = 4
    const val MSG_SOURCE_HEARTBEAT = 10

    // Service 2 — PC -> Phone
    const val MSG_SINK_AVAILABLE = 1
    const val MSG_SINK_NOT_AVAILABLE = 2
    const val MSG_SINK_TEST = 3
    const val MSG_SINK_HEARTBEAT = 4

    // Service 2 — Phone -> PC
    const val MSG_SOURCE_READY = 1
    const val MSG_VIDEO_FRAME = 2
    const val MSG_VIDEO_KEYFRAME = 3
    const val MSG_RESOLUTION_CHANGE = 11
    const val MSG_PHONE_INFO = 12

    const val WIFI_DISCOVERY_PORT = 53540
    const val WIFI_STREAM_PORT = 53541

    data class Frame(val serviceId: Int, val messageId: Int, val payload: ByteArray)

    @Synchronized
    fun writeFrame(out: DataOutputStream, serviceId: Int, messageId: Int, payload: ByteArray) {
        if (payload.size > MAX_PAYLOAD_SIZE) return
        out.writeShort(serviceId)
        out.writeShort(messageId)
        out.writeInt(payload.size)
        if (payload.isNotEmpty()) out.write(payload)
        out.flush()
    }

    fun readFrame(input: DataInputStream): Frame {
        val serviceId = input.readUnsignedShort()
        val messageId = input.readUnsignedShort()
        val length = input.readInt()
        if (length < 0 || length > MAX_PAYLOAD_SIZE) {
            throw IllegalStateException("Invalid frame length: $length")
        }
        val payload = ByteArray(length)
        if (length > 0) input.readFully(payload)
        return Frame(serviceId, messageId, payload)
    }

    fun encodeResolution(width: Int, height: Int): ByteArray =
        ByteBuffer.allocate(8).order(ByteOrder.BIG_ENDIAN).putInt(width).putInt(height).array()
}
