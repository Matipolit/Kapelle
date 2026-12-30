package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Test
import org.kapelle.android.model.Attached
import org.kapelle.android.model.Choice
import org.kapelle.android.model.label
import org.kapelle.android.model.Brought
import org.kapelle.android.model.splitAttached
import org.kapelle.android.model.withModel
import org.kapelle.android.model.withOption
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.ModelInfo
import org.kapelle.android.protocol.ModelOption
import org.kapelle.android.protocol.ProviderInfo

class ChoiceTest {
    private val effort = ModelOption("effort", listOf("low", "medium", "high", "max"), "high")
    private val providers = listOf(
        ProviderInfo("claude", "Claude", models = listOf(ModelInfo("opus", "Opus", options = listOf(effort)), ModelInfo("haiku", "Haiku")), permissionModes = listOf("fullAccess", "acceptEdits", "ask")),
        ProviderInfo("codex", "Codex", models = listOf(ModelInfo("gpt", "GPT", options = listOf(ModelOption("effort", values = listOf("low", "high"), default = "low")))), permissionModes = listOf("fullAccess", "ask")),
    )

    @Test
    fun another_model_keeps_what_it_can_and_takes_its_defaults_otherwise() {
        val opusMax = Choice(ModelChoice("claude", "opus", mapOf("effort" to "max")), "acceptEdits")
        // Codex has no max effort and no Accept edits: its default effort, and Ask.
        assertEquals(Choice(ModelChoice("codex", "gpt", mapOf("effort" to "low")), "ask"), opusMax.withModel(providers, "codex", "gpt"))
        val opusHigh = opusMax.withOption("effort", "high")
        assertEquals(mapOf("effort" to "high"), opusHigh.withModel(providers, "codex", "gpt").model.options)
        // A model without options has none; the mode stays where it is offered.
        assertEquals(Choice(ModelChoice("claude", "haiku"), "acceptEdits"), opusMax.withModel(providers, "claude", "haiku"))
        assertEquals("Claude · Opus", opusMax.label(providers))
        assertEquals("unknown · x", Choice(ModelChoice("unknown", "x"), "ask").label(emptyList()))
    }

    @Test
    fun a_messages_attachments_are_taken_out_of_its_text() {
        val text = "Look at these\n\n![Pasted image](</home/me/.local/share/kapelle/pasted/1f.png>)\n[report\\.pdf](</home/me/.local/share/kapelle/attached/t1/report.pdf> \"12.3 KB\")"
        val (shown, attached) = splitAttached(text)
        assertEquals("Look at these", shown)
        assertEquals(listOf(Attached.Image("/home/me/.local/share/kapelle/pasted/1f.png"), Attached.File("report.pdf", "12.3 KB", "/home/me/.local/share/kapelle/attached/t1/report.pdf")), attached)
        // The user's own links and images stay text.
        val own = "See [docs](<https://example.org/a> \"x\") and ![x](<pics/a.png>)"
        assertEquals(Brought(own), splitAttached(own))
    }
}
