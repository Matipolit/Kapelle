package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.CodeClass
import org.kapelle.android.model.highlight
import org.kapelle.android.model.languageOf

/** As the core's `highlight` tests: the two must agree. */
class HighlightTest {
    private fun classes(code: String, lang: String) = highlight(code, lang).map { code.substring(it.start, it.end) to it.kind }

    @Test
    fun rust_words_strings_comments_and_numbers() {
        assertEquals(
            listOf(
                "fn" to CodeClass.Keyword, "let" to CodeClass.Keyword, "u32" to CodeClass.Type, "42" to CodeClass.Number,
                "// the answer" to CodeClass.Comment, "\"hi {x}\"" to CodeClass.String, "Some" to CodeClass.Literal, "Vec" to CodeClass.Type,
            ),
            classes("fn main() { let x: u32 = 42; // the answer\n    println!(\"hi {x}\"); Some(Vec::new()) }", "rust"),
        )
    }

    @Test
    fun shell_comments_need_a_space_before_them() {
        assertEquals(listOf("echo" to CodeClass.Keyword, "# done" to CodeClass.Comment), classes("echo a#b # done\n", "sh"))
        assertEquals(emptyList<Any>(), classes("cargo test --release", "sh"))
    }

    @Test
    fun a_string_still_streaming_runs_to_its_line_end() {
        assertEquals(listOf("\"unfinished" to CodeClass.String, "1" to CodeClass.Number), classes("x = \"unfinished\ny = 1", "python"))
        assertEquals(listOf("'a b'" to CodeClass.String, "\"c\\\"d\"" to CodeClass.String), classes("'a b' \"c\\\"d\"", "python"))
    }

    @Test
    fun urls_are_no_comments_and_unknown_languages_are_plain() {
        assertEquals(
            listOf("let" to CodeClass.Keyword, "\"x\"" to CodeClass.String, "// ok" to CodeClass.Comment),
            classes("let u = \"x\"; // ok\nhttps://example.com", "ts"),
        )
        assertTrue(highlight("anything at all", "brainfuck").isEmpty())
        assertEquals(listOf("SELECT" to CodeClass.Keyword, "FROM" to CodeClass.Keyword), classes("SELECT id FROM t", "sql"))
    }

    @Test
    fun a_file_name_says_its_language() {
        assertEquals("make", languageOf("/src/Makefile"))
        assertEquals("sh", languageOf("~/.bashrc"))
        assertEquals("html", languageOf("a/b/page.HTML"))
        assertEquals("", languageOf("README"))
        assertTrue(highlight("<!-- note --><a href=\"x\">", "html").isNotEmpty())
        assertTrue(highlight("local x = nil -- a comment", "lua").isNotEmpty())
    }
}
