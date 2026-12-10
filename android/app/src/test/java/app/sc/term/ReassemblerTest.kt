package app.sc.term

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ReassemblerTest {
    private fun frame(seq: Int, total: Int, body: ByteArray = ByteArray(0)): ByteArray =
        byteArrayOf((seq shr 8).toByte(), seq.toByte(), (total shr 8).toByte(), total.toByte()) + body

    @Test
    fun aSplitMessageComesBackWhole() {
        val message = ByteArray(KxBle.MESSAGE_MAX) { it.toByte() }
        val inbound = KxBle.Reassembler()

        val got = KxBle.frames(message, KxBle.REQUESTED_MTU).mapNotNull(inbound::add)

        assertEquals(1, got.size)
        assertArrayEquals(message, got[0])
    }

    // A peer that names 65535 frames must not make this device keep them.
    // 相手が 65535 個のフレームを名乗っても、この端末はそれを溜めない。
    @Test
    fun framesBeyondTheLimitAreNotKept() {
        val inbound = KxBle.Reassembler()

        (0 until MANY).forEach { assertNull(inbound.add(frame(it, MANY))) }

        assertEquals(0, inbound.held())
    }

    @Test
    fun aMessageLongerThanTheLimitIsDropped() {
        val inbound = KxBle.Reassembler()
        val body = ByteArray(BODY)
        val total = KxBle.MESSAGE_MAX / BODY + 1

        val got = (0 until total).mapNotNull { inbound.add(frame(it, total, body)) }

        assertEquals(emptyList<ByteArray>(), got)
        assertEquals(0, inbound.held())
    }

    @Test
    fun aFrameNumberedPastTheEndIsNotKept() {
        val inbound = KxBle.Reassembler()

        assertNull(inbound.add(frame(seq = 5, total = 2)))

        assertEquals(0, inbound.held())
    }

    private companion object {
        const val MANY = 0xffff
        const val BODY = 500
    }
}
