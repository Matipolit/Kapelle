package org.kapelle.android.model

import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.MapSerializer
import kotlinx.serialization.builtins.serializer
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.protocol.Allows
import org.kapelle.android.protocol.Profile
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.wireJson
import java.io.File
import java.net.URLDecoder

/** A host this app can open, as the desktop's `remoteHosts` keeps one. */
@Serializable
data class Host(
    val name: String,
    /** Its static public key, 64 lowercase hex digits. */
    val key: String,
    val direct: List<String> = emptyList(),
    val relay: String? = null,
)

/** The app's own settings, kept between runs. */
@Serializable
data class AppSettings(
    /**
     * Every computer stays connected while the app is away, its foreground service running, so
     * that what a thread does is told at once (Android cuts a background app's network within
     * seconds); off: each only while a thread works on it.
     */
    val stayConnected: Boolean = true,
    /** The user was asked once to let the app off battery optimization. */
    val askedBattery: Boolean = false,
    /** Use Android's Material You wallpaper colours instead of Kapelle's Swiss Signal palette. */
    val useSystemColors: Boolean = false,
)

/**
 * What a computer last said of itself, kept between runs: its section is there, and its row says
 * what it lets the phone do, before (or without) it being reached.
 */
@Serializable
data class Seen(
    /** Its Kapelle's version. */
    val kapelle: String? = null,
    val allows: Allows? = null,
    val projects: List<Project> = emptyList(),
    val profiles: List<Profile> = emptyList(),
)

/** `kapelle://pair?v=1&k=<key>&s=<secret>&n=<name>&d=<addr>,<addr>&r=<relay>` */
data class PairingLink(val host: Host, val secret: String) {
    companion object {
        private val HEX64 = Regex("^[0-9a-f]{64}$")
        private val HEX32 = Regex("^[0-9a-f]{32}$")

        /** The link in `text`, or why it isn't one. */
        fun parse(text: String): Result<PairingLink> = runCatching {
            val link = text.trim()
            val rest = link.removePrefix("kapelle://pair")
            if (rest == link) throw IllegalArgumentException("Not a Kapelle pairing link: it starts with kapelle://pair.")
            val query = rest.removePrefix("/").removePrefix("?")
            val params = query.split('&').filter { it.isNotEmpty() }.associate { part ->
                val (k, v) = part.split('=', limit = 2).let { it[0] to it.getOrElse(1) { "" } }
                k to URLDecoder.decode(v, "UTF-8")
            }
            if (params["v"] != "1") throw IllegalArgumentException("A pairing link of another version (${params["v"] ?: "none"}); update the app.")
            val key = params["k"]?.lowercase() ?: ""
            if (!HEX64.matches(key)) throw IllegalArgumentException("The link's host key isn't 64 hex digits.")
            val secret = params["s"]?.lowercase() ?: ""
            if (!HEX32.matches(secret)) throw IllegalArgumentException("The link's secret isn't 32 hex digits.")
            val direct = params["d"]?.split(',')?.map { it.trim() }?.filter { it.isNotEmpty() } ?: emptyList()
            val relay = params["r"]?.trim()?.takeIf { it.isNotEmpty() }
            if (direct.isEmpty() && relay == null) throw IllegalArgumentException("The link has no address to reach the host at.")
            val name = params["n"]?.trim()?.takeIf { it.isNotEmpty() } ?: "Kapelle"
            PairingLink(Host(name, key, direct, relay), secret)
        }
    }
}

/** `host:port`, `[v6]:port` or `v6:port`, split. */
fun splitAddress(address: String): Pair<String, Int> {
    val trimmed = address.trim()
    if (trimmed.startsWith("[")) {
        val end = trimmed.indexOf(']')
        require(end > 0 && trimmed.getOrNull(end + 1) == ':') { "An address without a port: $address" }
        return trimmed.substring(1, end) to trimmed.substring(end + 2).toInt()
    }
    val colon = trimmed.lastIndexOf(':')
    require(colon > 0) { "An address without a port: $address" }
    return trimmed.substring(0, colon) to trimmed.substring(colon + 1).toInt()
}

/** The app's own key and its hosts, in its private storage. */
class HostStore(private val dir: File) {
    private val keyFile = File(dir, "remote-key")
    private val hostsFile = File(dir, "hosts.json")
    private val hostsSerializer = ListSerializer(Host.serializer())
    private val finishFile = File(dir, "finish-notify.json")
    private val finishSerializer = MapSerializer(String.serializer(), ListSerializer(String.serializer()))

    /** Writes `file` aside and renames it into place, so that it is never there half written. */
    private fun replace(file: File, write: (File) -> Unit) {
        dir.mkdirs()
        val temp = File(dir, "${file.name}.new")
        write(temp)
        temp.renameTo(file)
    }

    /** By host key: the threads whose turns ending the user wants to be told of. */
    @Synchronized
    fun finishWatched(): Map<String, Set<String>> =
        if (!finishFile.exists()) emptyMap()
        else runCatching { wireJson.decodeFromString(finishSerializer, finishFile.readText()).mapValues { it.value.toSet() } }.getOrDefault(emptyMap())

    @Synchronized
    fun saveFinishWatched(watched: Map<String, Set<String>>) = replace(finishFile) { temp ->
        temp.writeText(wireJson.encodeToString(finishSerializer, watched.filterValues { it.isNotEmpty() }.mapValues { it.value.sorted() }))
    }

    private val settingsFile = File(dir, "settings.json")

    @Synchronized
    fun settings(): AppSettings =
        if (!settingsFile.exists()) AppSettings()
        else runCatching { wireJson.decodeFromString(AppSettings.serializer(), settingsFile.readText()) }.getOrDefault(AppSettings())

    @Synchronized
    fun saveSettings(settings: AppSettings) = replace(settingsFile) { temp -> temp.writeText(wireJson.encodeToString(AppSettings.serializer(), settings)) }

    private val profilesFile = File(dir, "profiles.json")
    private val profilesSerializer = MapSerializer(String.serializer(), String.serializer())

    /** By host key: the profile the user last picked to see there. */
    @Synchronized
    fun profiles(): Map<String, String> =
        if (!profilesFile.exists()) emptyMap()
        else runCatching { wireJson.decodeFromString(profilesSerializer, profilesFile.readText()) }.getOrDefault(emptyMap())

    @Synchronized
    fun saveProfile(host: String, profile: String) {
        dir.mkdirs()
        val temp = File(dir, "profiles.json.new")
        temp.writeText(wireJson.encodeToString(profilesSerializer, profiles() + (host to profile)))
        temp.renameTo(profilesFile)
    }

    private val seenFile = File(dir, "seen.json")
    private val seenSerializer = MapSerializer(String.serializer(), Seen.serializer())

    /** By host key: what each last said of itself. */
    @Synchronized
    fun seen(): Map<String, Seen> =
        if (!seenFile.exists()) emptyMap()
        else runCatching { wireJson.decodeFromString(seenSerializer, seenFile.readText()) }.getOrDefault(emptyMap())

    /** Keeps `seen` of the hosts there are: one removed meanwhile isn't written back. */
    @Synchronized
    fun saveSeen(seen: Map<String, Seen>) = replace(seenFile) { temp ->
        val keys = hosts().mapTo(HashSet()) { it.key }
        temp.writeText(wireJson.encodeToString(seenSerializer, (seen() + seen).filterKeys { it in keys }))
    }

    /** The app's static key pair, made on first use. */
    @Synchronized
    fun keyPair(): KeyPair {
        if (keyFile.exists()) {
            val bytes = keyFile.readBytes()
            if (bytes.size == 32) return KeyPair.fromPrivate(bytes)
        }
        val pair = KeyPair.generate()
        replace(keyFile) { temp ->
            temp.writeBytes(pair.private)
            temp.setReadable(false, false)
            temp.setReadable(true, true)
        }
        return pair
    }

    @Synchronized
    fun hosts(): List<Host> =
        if (!hostsFile.exists()) emptyList()
        else runCatching { wireJson.decodeFromString(hostsSerializer, hostsFile.readText()) }.getOrDefault(emptyList())

    @Synchronized
    fun save(hosts: List<Host>) = replace(hostsFile) { temp -> temp.writeText(wireJson.encodeToString(hostsSerializer, hosts)) }

    /** Keeps `host`, in the place of one with the same key. */
    @Synchronized
    fun put(host: Host) = hosts().let { all ->
        save(if (all.any { it.key == host.key }) all.map { if (it.key == host.key) host else it } else all + host)
    }

    @Synchronized
    fun remove(key: String) {
        save(hosts().filter { it.key != key })
        saveFinishWatched(finishWatched() - key)
        if (seenFile.exists()) saveSeen(emptyMap())
        if (profilesFile.exists()) profilesFile.writeText(wireJson.encodeToString(profilesSerializer, profiles() - key))
    }
}
