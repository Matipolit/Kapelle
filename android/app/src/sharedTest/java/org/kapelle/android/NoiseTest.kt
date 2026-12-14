package org.kapelle.android

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import org.kapelle.android.noise.HandshakeState
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.noise.NoiseException
import org.kapelle.android.noise.hex
import org.kapelle.android.noise.toHex

/**
 * A transcript made by the Rust `snow` crate (0.10) with fixed static and
 * ephemeral keys, prologue `kapelle-remote-1`: what Kapelle's host side
 * speaks. The program that printed it is described in android/README.md.
 */
class NoiseTest {
    private val prologue = "kapelle-remote-1".toByteArray()
    private val initiatorStatic = KeyPair.fromPrivate(hex("01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da"))
    private val initiatorEphemeral = KeyPair.fromPrivate(hex("020910171e252c333a41484f565d646b727980878e959ca3aab1b8bfc6cdd4db"))
    private val responderStatic = KeyPair.fromPrivate(hex("030a11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dc"))
    private val responderEphemeral = KeyPair.fromPrivate(hex("040b121920272e353c434a51585f666d747b828990979ea5acb3bac1c8cfd6dd"))

    private val msg1 = "73e79971c9110029723632a80b707bf4f62c125763346e1e8718d6c0dcc3aa3a"
    private val msg2 = "f74e5bb7515d565274967af75d88497dc6fc7fcd607da9dd91a617db86ad0110859df445560e76daafba5eed849416bf9139659e4c825dde549c10d13996ec43dbb7089f7e2a0c5da66481ba0b2a9d3eefe93597a8cf72e0fb0463b36847092f86e830ec36f1c920c1882453c90f"
    private val msg3 = "0505199194f00dccc862bf2a531dfe120cbc4bc8fbe8193816c8a762602f4ca2475bbd9db2124c6b0e94ada17dbc4cb5aceca48ee60b0495ce367c7026249aa145a7f0563446f09f92cda538fd3d"
    private val handshakeHash = "8732b153b5a1aec37fc25ac2d79ee9307eb2608f6492bd523941580adc89e487"
    private val i2r = listOf(
        "hello host" to "c666168e58ee732c91c3059dca65a4a4bdc22062808275c45c45",
        "second" to "e867e194c27392942c63d84e9b78ba6a35c86c885124",
        "" to "c4f7858b46200de29f30047eeee21ac5",
    )
    private val r2i = listOf(
        "hello client" to "c1389c69b0b79714166b0c1d388aa4699aeb059da87f59057b9b850c",
        "again" to "e40a9c7b0f9be41b1af64d096bcc63bbe077693203",
    )

    @Test
    fun public_keys_match_snow() {
        assertEquals("c8feca81be196cdf2cadeabf13c4903d7632dce4955aa68b6e5d9adef54e2616", initiatorStatic.public.toHex())
        assertEquals("bb50ff9e82a574cfbf820e97f60fb9c143ec7415cf514f8cfd98eff59e059614", responderStatic.public.toHex())
    }

    @Test
    fun the_initiator_writes_what_snow_wrote_and_reads_what_snow_sent() {
        val hs = HandshakeState(true, initiatorStatic, prologue, initiatorEphemeral)
        assertEquals(msg1, hs.writeMessage(ByteArray(0)).toHex())
        assertEquals("from responder", String(hs.readMessage(hex(msg2))))
        assertEquals(responderStatic.public.toHex(), hs.remoteStatic!!.toHex())
        assertEquals(msg3, hs.writeMessage("from initiator".toByteArray()).toHex())
        val transport = hs.finish()
        assertEquals(handshakeHash, transport.handshakeHash.toHex())
        for ((plain, sealed) in i2r) assertEquals(sealed, transport.encrypt(plain.toByteArray()).toHex())
        for ((plain, sealed) in r2i) assertEquals(plain, String(transport.decrypt(hex(sealed))))
    }

    @Test
    fun the_responder_writes_what_snow_wrote_and_reads_what_snow_sent() {
        val hs = HandshakeState(false, responderStatic, prologue, responderEphemeral)
        assertEquals(0, hs.readMessage(hex(msg1)).size)
        assertEquals(msg2, hs.writeMessage("from responder".toByteArray()).toHex())
        assertEquals("from initiator", String(hs.readMessage(hex(msg3))))
        assertEquals(initiatorStatic.public.toHex(), hs.remoteStatic!!.toHex())
        val transport = hs.finish()
        assertEquals(handshakeHash, transport.handshakeHash.toHex())
        for ((plain, sealed) in i2r) assertEquals(plain, String(transport.decrypt(hex(sealed))))
        for ((plain, sealed) in r2i) assertEquals(sealed, transport.encrypt(plain.toByteArray()).toHex())
    }

    @Test
    fun two_of_ours_with_fresh_keys_talk() {
        val a = HandshakeState(true, KeyPair.generate(), prologue)
        val bStatic = KeyPair.generate()
        val b = HandshakeState(false, bStatic, prologue)
        b.readMessage(a.writeMessage(ByteArray(0)))
        a.readMessage(b.writeMessage(ByteArray(0)))
        b.readMessage(a.writeMessage(ByteArray(0)))
        val (ta, tb) = a.finish() to b.finish()
        assertArrayEquals(bStatic.public, ta.remoteStatic)
        assertEquals("x", String(tb.decrypt(ta.encrypt("x".toByteArray()))))
        assertEquals("y", String(ta.decrypt(tb.encrypt("y".toByteArray()))))
    }

    @Test
    fun a_tampered_message_or_another_prologue_fails() {
        val hs = HandshakeState(true, initiatorStatic, prologue, initiatorEphemeral)
        hs.writeMessage(ByteArray(0))
        val bad = hex(msg2).also { it[40] = (it[40].toInt() xor 1).toByte() }
        assertThrows(NoiseException::class.java) { hs.readMessage(bad) }

        val other = HandshakeState(true, initiatorStatic, "kapelle-remote-2".toByteArray(), initiatorEphemeral)
        other.writeMessage(ByteArray(0))
        assertThrows(NoiseException::class.java) { other.readMessage(hex(msg2)) }
    }

    @Test
    fun a_replayed_transport_message_fails() {
        val hs = HandshakeState(false, responderStatic, prologue, responderEphemeral)
        hs.readMessage(hex(msg1))
        hs.writeMessage("from responder".toByteArray())
        hs.readMessage(hex(msg3))
        val transport = hs.finish()
        transport.decrypt(hex(i2r[0].second))
        assertThrows(NoiseException::class.java) { transport.decrypt(hex(i2r[0].second)) }
    }
}
