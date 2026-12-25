package org.kapelle.android

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.AppSettings
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostStore
import org.kapelle.android.model.Seen
import org.kapelle.android.protocol.Allows
import org.kapelle.android.protocol.Profile
import org.kapelle.android.protocol.Project
import java.io.File
import java.nio.file.Files

class SettingsTest {
    private fun store() = HostStore(Files.createTempDirectory("kapelle-settings").toFile())

    @Test
    fun a_new_app_stays_connected_and_has_asked_nothing() {
        val settings = store().settings()
        assertTrue(settings.stayConnected)
        assertFalse(settings.askedBattery)
    }

    @Test
    fun settings_are_kept_between_runs() {
        val dir = Files.createTempDirectory("kapelle-settings").toFile()
        HostStore(dir).saveSettings(AppSettings(stayConnected = false, askedBattery = true))
        assertEquals(AppSettings(stayConnected = false, askedBattery = true), HostStore(dir).settings())
    }

    @Test
    fun a_file_from_an_older_app_or_a_broken_one_reads_as_the_defaults_it_lacks() {
        val dir = Files.createTempDirectory("kapelle-settings").toFile()
        File(dir, "settings.json").writeText("""{"stayConnected":false}""")
        assertEquals(AppSettings(stayConnected = false), HostStore(dir).settings())
        File(dir, "settings.json").writeText("not json")
        assertEquals(AppSettings(), HostStore(dir).settings())
    }

    /** What the app with one computer open at a time (0.10.6) left in its files, as it wrote them. */
    private fun older() = Files.createTempDirectory("kapelle-older").toFile().also { dir ->
        val (a, b) = "ab".repeat(32) to "cd".repeat(32)
        File(dir, "hosts.json").writeText("""[{"name":"laptop","key":"$a","direct":["192.168.1.20:47100"],"relay":"relay.example.org:47101"},{"name":"PC","key":"$b","direct":["192.168.1.30:47100"]}]""")
        File(dir, "settings.json").writeText("""{"stayConnected":false,"lastHost":"$b","askedBattery":true,"useSystemColors":true}""")
        File(dir, "profiles.json").writeText("""{"$a":"work","$b":"home"}""")
        File(dir, "finish-notify.json").writeText("""{"$a":["t1","t2"]}""")
        File(dir, "remote-key").writeBytes(KEY)
    }

    @Test
    fun an_older_apps_files_lose_nothing() {
        val dir = older()
        val store = HostStore(dir)
        val (a, b) = "ab".repeat(32) to "cd".repeat(32)
        assertEquals(listOf(Host("laptop", a, listOf("192.168.1.20:47100"), "relay.example.org:47101"), Host("PC", b, listOf("192.168.1.30:47100"))), store.hosts())
        assertEquals(AppSettings(stayConnected = false, askedBattery = true, useSystemColors = true), store.settings())
        assertEquals(mapOf(a to "work", b to "home"), store.profiles())
        assertEquals(mapOf(a to setOf("t1", "t2")), store.finishWatched())
        // The key the computers know this phone by.
        assertArrayEquals(KEY, store.keyPair().private)
        assertEquals(emptyMap<String, Seen>(), store.seen())
        // Writing what is new leaves the rest as it was.
        store.saveSettings(store.settings())
        store.saveSeen(mapOf(a to Seen("0.10.6")))
        assertEquals(listOf("laptop", "PC"), HostStore(dir).hosts().map { it.name })
        assertArrayEquals(KEY, HostStore(dir).keyPair().private)
    }

    @Test
    fun what_a_computer_last_said_is_kept_until_it_is_removed() {
        val dir = older()
        val (a, b) = HostStore(dir).hosts().map { it.key }
        val seen = Seen("0.10.6", Allows(steer = true), listOf(Project(id = "p", title = "garden", color = 3)), listOf(Profile("w", "Work")))
        HostStore(dir).saveSeen(mapOf(a to seen))
        // One written later leaves the other's; one that isn't paired is nobody's.
        HostStore(dir).saveSeen(mapOf(b to Seen("0.8.14"), "ef" to Seen()))
        assertEquals(mapOf(a to seen, b to Seen("0.8.14")), HostStore(dir).seen())
        HostStore(dir).remove(a)
        assertEquals(setOf(b), HostStore(dir).seen().keys)
        assertEquals(listOf("PC"), HostStore(dir).hosts().map { it.name })
    }

    @Test
    fun a_computer_paired_anew_keeps_its_place_in_the_list() {
        val store = HostStore(older())
        val first = store.hosts().first()
        store.put(first.copy(direct = listOf("10.0.0.2:47100")))
        assertEquals(listOf("laptop", "PC"), store.hosts().map { it.name })
        assertEquals(listOf("10.0.0.2:47100"), store.hosts().first().direct)
    }

    private companion object {
        val KEY = ByteArray(32) { (7 * it + 1).toByte() }
    }
}
