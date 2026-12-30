package org.kapelle.android

import kotlinx.serialization.json.jsonObject
import org.kapelle.android.noise.HandshakeState
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.KwireDecoder
import org.kapelle.android.protocol.KwireEncoder
import org.kapelle.android.protocol.Message
import org.kapelle.android.protocol.wireJson
import org.kapelle.android.transport.PROLOGUE
import org.kapelle.android.transport.SecureStream
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream

/** A host and the app in one: what the host sends, sealed, and how the app reads it. */
class Sealed {
    private val sent = ByteArrayOutputStream()
    private var coming: InputStream = ByteArrayInputStream(ByteArray(0))
    private val host: SecureStream
    private val app: SecureStream
    private val encoder = KwireEncoder()
    private val decoder = KwireDecoder()

    init {
        val a = HandshakeState(true, KeyPair.generate(), PROLOGUE.toByteArray())
        val b = HandshakeState(false, KeyPair.generate(), PROLOGUE.toByteArray())
        b.readMessage(a.writeMessage(ByteArray(0)))
        a.readMessage(b.writeMessage(ByteArray(0)))
        b.readMessage(a.writeMessage(ByteArray(0)))
        host = SecureStream(coming, sent, b.finish())
        app = SecureStream(object : InputStream() {
            override fun read() = coming.read()
            override fun read(into: ByteArray, at: Int, n: Int) = coming.read(into, at, n)
        }, ByteArrayOutputStream(), a.finish())
    }

    /** The next event, as the host sends it. */
    fun seal(event: String): ByteArray {
        sent.reset()
        host.send(encoder.encode(wireJson.parseToJsonElement("""{"event":$event}""").jsonObject))
        return sent.toByteArray()
    }

    /** The next event, as the app has it. */
    fun open(bytes: ByteArray): Event {
        coming = ByteArrayInputStream(bytes)
        return (Message.from(decoder.decode(app.receive())) as Message.EventMessage).event
    }
}
