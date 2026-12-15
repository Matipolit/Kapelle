package org.kapelle.android.model

import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.ModelInfo
import org.kapelle.android.protocol.PermissionMode
import org.kapelle.android.protocol.ProviderInfo

/** A thread's agent, model, its options and permission mode, as the composer's pickers show them. */
data class Choice(val model: ModelChoice, val mode: PermissionMode)

/** The option of a model the effort picker shows. */
const val EFFORT = "effort"

/** What the permission modes are called, as the desktop's picker calls them. */
fun modeName(mode: PermissionMode): String = when (mode) {
    "fullAccess" -> "Full access"
    "acceptEdits" -> "Accept edits"
    "ask" -> "Ask"
    else -> mode
}

fun List<ProviderInfo>.provider(id: String): ProviderInfo? = firstOrNull { it.id == id }

fun List<ProviderInfo>.model(choice: ModelChoice): ModelInfo? = provider(choice.provider)?.models?.firstOrNull { it.id == choice.model }

/**
 * `choice` with `model` of `provider` in place of its own: an option it had is kept when the new
 * model takes that value, else the new model's default; the permission mode is kept when the
 * provider offers it, else Ask, else its first.
 */
fun Choice.withModel(providers: List<ProviderInfo>, provider: String, model: String): Choice {
    val info = providers.provider(provider)
    val modelInfo = info?.models?.firstOrNull { it.id == model }
    val options = buildMap {
        for (option in modelInfo?.options ?: emptyList()) {
            val kept = this@withModel.model.options[option.id]?.takeIf { it in option.values }
            (kept ?: option.default ?: option.values.firstOrNull())?.let { put(option.id, it) }
        }
    }
    val modes = info?.permissionModes ?: emptyList()
    val mode = when {
        modes.isEmpty() || mode in modes -> mode
        "ask" in modes -> "ask"
        else -> modes.first()
    }
    return Choice(ModelChoice(provider, model, options), mode)
}

fun Choice.withOption(option: String, value: String) = copy(model = model.copy(options = model.options + (option to value)))

/** The model's name as its provider lists it, with the provider's: `Claude · Opus`. */
fun Choice.label(providers: List<ProviderInfo>): String {
    val provider = providers.provider(model.provider)
    val name = providers.model(model)?.name ?: model.model
    return listOfNotNull(provider?.name ?: model.provider.ifEmpty { null }, name).joinToString(" · ")
}
