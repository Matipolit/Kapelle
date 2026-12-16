package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.AppSettings
import org.kapelle.android.model.HostStore
import java.io.File
import java.nio.file.Files

class SettingsTest {
    private fun store() = HostStore(Files.createTempDirectory("kapelle-settings").toFile())

    @Test
    fun a_new_app_stays_connected_and_has_asked_nothing() {
        val settings = store().settings()
        assertTrue(settings.stayConnected)
        assertNull(settings.lastHost)
        assertFalse(settings.askedBattery)
    }

    @Test
    fun settings_are_kept_between_runs() {
        val dir = Files.createTempDirectory("kapelle-settings").toFile()
        HostStore(dir).saveSettings(AppSettings(stayConnected = false, lastHost = "k1", askedBattery = true))
        assertEquals(AppSettings(stayConnected = false, lastHost = "k1", askedBattery = true), HostStore(dir).settings())
    }

    @Test
    fun a_file_from_an_older_app_or_a_broken_one_reads_as_the_defaults_it_lacks() {
        val dir = Files.createTempDirectory("kapelle-settings").toFile()
        File(dir, "settings.json").writeText("""{"lastHost":"k1"}""")
        assertEquals(AppSettings(lastHost = "k1"), HostStore(dir).settings())
        File(dir, "settings.json").writeText("not json")
        assertEquals(AppSettings(), HostStore(dir).settings())
    }
}
