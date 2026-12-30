package org.kapelle.android

import org.junit.Assert.assertArrayEquals
import org.junit.Test
import org.kapelle.android.model.Native

/** The Rust library is in the app, and text goes there and back whole. */
class NativeTest {
    @Test
    fun a_text_reaches_rust_whole() {
        assertArrayEquals(intArrayOf("żółw 🐢".length), Native.echo("żółw 🐢"))
        assertArrayEquals(intArrayOf(0), Native.echo(""))
    }
}
