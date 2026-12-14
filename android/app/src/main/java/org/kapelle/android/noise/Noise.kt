package org.kapelle.android.noise

import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.PublicKey
import java.security.spec.NamedParameterSpec
import java.security.spec.PKCS8EncodedKeySpec
import java.security.spec.X509EncodedKeySpec
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.IvParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * `Noise_XX_25519_ChaChaPoly_SHA256` (Noise rev 34), on the platform's own
 * crypto: X25519 through "XDH", ChaCha20-Poly1305, HMAC-SHA256, SHA-256.
 */
const val PROTOCOL_NAME = "Noise_XX_25519_ChaChaPoly_SHA256"
const val DH_LEN = 32
const val HASH_LEN = 32
const val TAG_LEN = 16
/** A Noise message is at most this long, as is each frame on the wire. */
const val MAX_MESSAGE = 65535
/** The most plaintext one transport message carries. */
const val MAX_PLAINTEXT = MAX_MESSAGE - TAG_LEN

class NoiseException(message: String) : Exception(message)

/** An X25519 key pair as raw 32-byte strings. */
class KeyPair(val private: ByteArray, val public: ByteArray) {
    companion object {
        fun generate(): KeyPair {
            val generator = KeyPairGenerator.getInstance("XDH")
            try {
                generator.initialize(NamedParameterSpec.X25519)
            } catch (_: java.security.InvalidAlgorithmParameterException) {
                // Android's Conscrypt takes no parameters: X25519 is all it makes.
            }
            val pair = generator.generateKeyPair()
            val public = X25519.rawPublic(pair.public)
            val private = X25519.rawPrivate(pair.private)
            return KeyPair(private, public)
        }

        /** The pair of a known private key (a stored one, or a test's). */
        fun fromPrivate(private: ByteArray): KeyPair {
            require(private.size == DH_LEN) { "An X25519 private key is 32 bytes." }
            return KeyPair(private.copyOf(), X25519.publicOf(private))
        }
    }
}

object X25519 {
    // DER prefixes of an X25519 key in X.509 and PKCS#8 form; the raw key follows.
    private val X509_PREFIX = hex("302a300506032b656e032100")
    private val PKCS8_PREFIX = hex("302e020100300506032b656e04220420")
    private val BASE_POINT = ByteArray(32).also { it[0] = 9 }

    private fun keyFactory() = KeyFactory.getInstance("XDH")

    fun publicKey(raw: ByteArray): PublicKey = keyFactory().generatePublic(X509EncodedKeySpec(X509_PREFIX + raw))

    fun privateKey(raw: ByteArray): PrivateKey = keyFactory().generatePrivate(PKCS8EncodedKeySpec(PKCS8_PREFIX + raw))

    fun rawPublic(key: PublicKey): ByteArray {
        val encoded = key.encoded
        return encoded.copyOfRange(encoded.size - DH_LEN, encoded.size)
    }

    fun rawPrivate(key: PrivateKey): ByteArray {
        val encoded = key.encoded
        // PKCS#8 may carry the public key after the private one (v2); the
        // private key is the OCTET STRING right after the algorithm.
        val at = indexOf(encoded, hex("04220420"))
        if (at < 0) throw NoiseException("An X25519 private key in an unknown encoding.")
        return encoded.copyOfRange(at + 4, at + 4 + DH_LEN)
    }

    fun dh(private: ByteArray, public: ByteArray): ByteArray {
        val agreement = KeyAgreement.getInstance("XDH")
        agreement.init(privateKey(private))
        agreement.doPhase(publicKey(public), true)
        val secret = agreement.generateSecret()
        if (secret.all { it == 0.toByte() }) throw NoiseException("A key agreement gave nothing.")
        return secret
    }

    /** The public key of `private`: its product with the base point. */
    fun publicOf(private: ByteArray): ByteArray = dh(private, BASE_POINT)

    private fun indexOf(haystack: ByteArray, needle: ByteArray): Int {
        outer@ for (i in 0..haystack.size - needle.size) {
            for (j in needle.indices) if (haystack[i + j] != needle[j]) continue@outer
            return i
        }
        return -1
    }
}

fun hex(text: String): ByteArray {
    require(text.length % 2 == 0) { "Hex of odd length." }
    return ByteArray(text.length / 2) { i -> text.substring(2 * i, 2 * i + 2).toInt(16).toByte() }
}

fun ByteArray.toHex(): String = joinToString("") { "%02x".format(it) }

private fun sha256(vararg parts: ByteArray): ByteArray {
    val digest = MessageDigest.getInstance("SHA-256")
    parts.forEach { digest.update(it) }
    return digest.digest()
}

private fun hmac(key: ByteArray, vararg parts: ByteArray): ByteArray {
    val mac = Mac.getInstance("HmacSHA256")
    mac.init(SecretKeySpec(key, "HmacSHA256"))
    parts.forEach { mac.update(it) }
    return mac.doFinal()
}

/** Noise's HKDF: two or three outputs. */
internal fun hkdf(chainingKey: ByteArray, input: ByteArray, outputs: Int): List<ByteArray> {
    val temp = hmac(chainingKey, input)
    val first = hmac(temp, byteArrayOf(1))
    val second = hmac(temp, first, byteArrayOf(2))
    if (outputs == 2) return listOf(first, second)
    return listOf(first, second, hmac(temp, second, byteArrayOf(3)))
}

private fun chachaCipher(): Cipher =
    try {
        Cipher.getInstance("ChaCha20-Poly1305")
    } catch (_: Exception) {
        Cipher.getInstance("ChaCha20/Poly1305/NoPadding")
    }

/** Noise's CipherState: a key and a counter used as the nonce. */
class CipherState {
    private var key: SecretKeySpec? = null
    private var nonce = 0L
    private val cipher by lazy { chachaCipher() }

    fun initializeKey(key: ByteArray?) {
        this.key = key?.let { SecretKeySpec(it, "ChaCha20") }
        nonce = 0
    }

    fun hasKey() = key != null

    /** 4 zero bytes, then the counter as 8 little-endian bytes. */
    private fun iv(n: Long): IvParameterSpec {
        val iv = ByteArray(12)
        for (i in 0 until 8) iv[4 + i] = (n ushr (8 * i)).toByte()
        return IvParameterSpec(iv)
    }

    fun encryptWithAd(ad: ByteArray, plaintext: ByteArray): ByteArray {
        val key = key ?: return plaintext
        if (nonce == -1L) throw NoiseException("The nonces ran out.")
        cipher.init(Cipher.ENCRYPT_MODE, key, iv(nonce))
        cipher.updateAAD(ad)
        val out = cipher.doFinal(plaintext)
        nonce++
        return out
    }

    fun decryptWithAd(ad: ByteArray, ciphertext: ByteArray): ByteArray {
        val key = key ?: return ciphertext
        if (nonce == -1L) throw NoiseException("The nonces ran out.")
        if (ciphertext.size < TAG_LEN) throw NoiseException("A message too short to be sealed.")
        cipher.init(Cipher.DECRYPT_MODE, key, iv(nonce))
        cipher.updateAAD(ad)
        val out = try {
            cipher.doFinal(ciphertext)
        } catch (_: AEADBadTagException) {
            throw NoiseException("A message that doesn't open: tampered with, or not for us.")
        }
        nonce++
        return out
    }
}

/** Noise's SymmetricState. */
class SymmetricState(protocolName: String) {
    private val cipher = CipherState()
    private var ck: ByteArray
    var h: ByteArray
        private set

    init {
        val name = protocolName.toByteArray(Charsets.US_ASCII)
        h = if (name.size <= HASH_LEN) name.copyOf(HASH_LEN) else sha256(name)
        ck = h.copyOf()
    }

    fun mixKey(input: ByteArray) {
        val (newCk, tempK) = hkdf(ck, input, 2)
        ck = newCk
        cipher.initializeKey(tempK.copyOf(32))
    }

    fun mixHash(data: ByteArray) {
        h = sha256(h, data)
    }

    fun hasKey() = cipher.hasKey()

    fun encryptAndHash(plaintext: ByteArray): ByteArray {
        val out = cipher.encryptWithAd(h, plaintext)
        mixHash(out)
        return out
    }

    fun decryptAndHash(ciphertext: ByteArray): ByteArray {
        val out = cipher.decryptWithAd(h, ciphertext)
        mixHash(ciphertext)
        return out
    }

    /** The two transport ciphers: the initiator's sending one first. */
    fun split(): Pair<CipherState, CipherState> {
        val (k1, k2) = hkdf(ck, ByteArray(0), 2)
        return Pair(CipherState().apply { initializeKey(k1.copyOf(32)) }, CipherState().apply { initializeKey(k2.copyOf(32)) })
    }
}

/** What a finished handshake leaves: a cipher each way and the peer's static key. */
class Transport(private val send: CipherState, private val receive: CipherState, val remoteStatic: ByteArray, val handshakeHash: ByteArray) {
    fun encrypt(plaintext: ByteArray): ByteArray {
        require(plaintext.size <= MAX_PLAINTEXT) { "A transport message's plaintext is at most $MAX_PLAINTEXT bytes." }
        return send.encryptWithAd(ByteArray(0), plaintext)
    }

    fun decrypt(ciphertext: ByteArray): ByteArray = receive.decryptWithAd(ByteArray(0), ciphertext)
}

/**
 * The XX pattern:
 * ```
 * -> e
 * <- e, ee, s, es
 * -> s, se
 * ```
 * Call [writeMessage] and [readMessage] in turn (the initiator writes
 * first); after three messages [finish] gives the transport.
 * `ephemeral` is for tests with fixed keys only.
 */
class HandshakeState(
    val initiator: Boolean,
    private val static: KeyPair,
    prologue: ByteArray,
    private val ephemeral: KeyPair? = null,
) {
    private val symmetric = SymmetricState(PROTOCOL_NAME)
    private var e: KeyPair? = null
    private var re: ByteArray? = null
    var remoteStatic: ByteArray? = null
        private set
    private var step = 0

    init {
        symmetric.mixHash(prologue)
    }

    val finished get() = step == 3

    private fun myTurn() = (step % 2 == 0) == initiator

    fun writeMessage(payload: ByteArray): ByteArray {
        if (finished || !myTurn()) throw NoiseException("Not this side's turn to write.")
        val out = java.io.ByteArrayOutputStream()
        when (step) {
            0 -> writeE(out)
            1 -> {
                writeE(out)
                symmetric.mixKey(X25519.dh(e!!.private, re!!))
                out.write(symmetric.encryptAndHash(static.public))
                symmetric.mixKey(X25519.dh(static.private, re!!))
            }
            2 -> {
                out.write(symmetric.encryptAndHash(static.public))
                symmetric.mixKey(X25519.dh(static.private, re!!))
            }
        }
        out.write(symmetric.encryptAndHash(payload))
        step++
        val message = out.toByteArray()
        if (message.size > MAX_MESSAGE) throw NoiseException("A handshake message too long.")
        return message
    }

    private fun writeE(out: java.io.ByteArrayOutputStream) {
        val pair = ephemeral ?: KeyPair.generate()
        e = pair
        out.write(pair.public)
        symmetric.mixHash(pair.public)
    }

    fun readMessage(message: ByteArray): ByteArray {
        if (finished || myTurn()) throw NoiseException("Not this side's turn to read.")
        var at = 0
        fun take(n: Int): ByteArray {
            if (message.size - at < n) throw NoiseException("A handshake message too short.")
            return message.copyOfRange(at, at + n).also { at += n }
        }
        fun sealedLength(n: Int) = if (symmetric.hasKey()) n + TAG_LEN else n
        when (step) {
            0 -> readE(take(DH_LEN))
            1 -> {
                readE(take(DH_LEN))
                symmetric.mixKey(X25519.dh(e!!.private, re!!))
                remoteStatic = symmetric.decryptAndHash(take(sealedLength(DH_LEN)))
                symmetric.mixKey(X25519.dh(e!!.private, remoteStatic!!))
            }
            2 -> {
                remoteStatic = symmetric.decryptAndHash(take(sealedLength(DH_LEN)))
                symmetric.mixKey(X25519.dh(e!!.private, remoteStatic!!))
            }
        }
        val payload = symmetric.decryptAndHash(message.copyOfRange(at, message.size))
        step++
        return payload
    }

    private fun readE(key: ByteArray) {
        re = key
        symmetric.mixHash(key)
    }

    fun finish(): Transport {
        if (!finished) throw NoiseException("The handshake isn't over.")
        val (c1, c2) = symmetric.split()
        return if (initiator) Transport(c1, c2, remoteStatic!!, symmetric.h) else Transport(c2, c1, remoteStatic!!, symmetric.h)
    }
}
