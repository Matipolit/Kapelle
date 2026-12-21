package org.kapelle.android.ui

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.kapelle.android.protocol.Limit
import org.kapelle.android.protocol.SettingsView
import org.kapelle.android.protocol.UsageView

/** A provider's limits as the meter shows them: its name, and each limit with its short name. */
data class UsageSection(val title: String, val rows: List<Pair<String, Limit>>)

/**
 * `Codex · 5-hour` → `5h`, `Codex · weekly` → `Week`, `Antigravity · Gemini 5-hour` → `Gemini 5h`:
 * as the desktop's meter names them.
 */
fun shortLimitName(label: String): String {
    val name = label.replace("Codex · ", "").replace("Antigravity · ", "")
    if (name == "5-hour") return "5h"
    if (name == "weekly") return "Week"
    Regex("^(.+) (5-hour|weekly)$").matchEntire(name)?.let { m ->
        val pool = if (m.groupValues[1] == "Claude/GPT") "Others" else m.groupValues[1]
        return pool + if (m.groupValues[2] == "weekly") " week" else " 5h"
    }
    Regex("^(\\d+) h$").matchEntire(name)?.let { m ->
        val hours = m.groupValues[1].toInt()
        return if (hours >= 24) "${Math.round(hours / 24.0)}d" else "${hours}h"
    }
    return name
}

/** The sections the meter shows: Claude's session and week, Codex's and Antigravity's limits, each if shown and there. */
fun usageSections(usage: UsageView, settings: SettingsView?): List<UsageSection> {
    val claude = if (settings?.showClaudeUsage != false) usage.limits else emptyList()
    val codex = if (settings?.showCodexUsage != false) usage.codex else emptyList()
    val antigravity = if (settings?.showAntigravityUsage != false) usage.antigravity else emptyList()
    return listOf(
        UsageSection("Claude", listOfNotNull(claude.firstOrNull { it.kind == "session" }?.let { "5h" to it }, claude.firstOrNull { it.kind == "weekly_all" }?.let { "Week" to it })),
        UsageSection("Codex", codex.map { shortLimitName(it.label) to it }),
        UsageSection("Antigravity", antigravity.map { shortLimitName(it.label) to it }),
    ).filter { it.rows.isNotEmpty() }
}

/** How long until `resetsAt` (unix seconds), always relative: `45m`, `2h 10m`, `6d 23h`. */
fun untilReset(resetsAt: Long?, now: Long): String {
    resetsAt ?: return ""
    val minutes = ((resetsAt * 1000 - now) / 60_000).coerceAtLeast(0)
    if (minutes < 60) return "${minutes}m"
    val hours = minutes / 60
    if (hours < 24) return if (minutes % 60 == 0L) "${hours}h" else "${hours}h ${minutes % 60}m"
    val days = hours / 24
    return if (hours % 24 == 0L) "${days}d" else "${days}d ${hours % 24}h"
}

@Composable
private fun limitColour(percent: Double): Color = when {
    percent >= 97 -> MaterialTheme.colorScheme.error
    percent >= 90 -> waitingColor()
    else -> MaterialTheme.colorScheme.secondary
}

/** The plan's usage, as the desktop's meter shows it; a tap folds it to the fullest limit of each provider. */
@Composable
fun UsageMeter(usage: UsageView?, settings: SettingsView?, modifier: Modifier = Modifier) {
    usage ?: return
    val sections = remember(usage, settings) { usageSections(usage, settings) }
    if (sections.isEmpty()) return
    val palette = KapellePalette.colors
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            now = System.currentTimeMillis()
            delay(60_000)
        }
    }
    // Folded to a line a provider at first: the threads matter more on a phone.
    var folded by rememberSaveable { mutableStateOf(true) }
    // Not read for 20 minutes: dimmed, as on the desktop.
    val stale = usage.fetchedAt == null || now / 1000 - usage.fetchedAt > 1200
    val chevronRotation by animateFloatAsState(if (folded) 0f else 180f, label = "usage-chevron")

    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, palette.cardBorder),
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 6.dp)
            .alpha(if (stale) 0.55f else 1f)
            .clip(RoundedCornerShape(SwissRadius.Card))
            .clickable { folded = !folded }
            .animateContentSize(),
    ) {
        Column(
            Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (folded) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        for (section in sections) {
                            val (_, fullest) = section.rows.maxBy { it.second.percent }
                            UsageRow(section.title, fullest, now, providerIcon = providerIconRes(section.title))
                        }
                    }
                    Icon(
                        Icons.Default.ExpandMore,
                        contentDescription = "Expand usage",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(18.dp).rotate(chevronRotation),
                    )
                }
            } else {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    OverlineLabel("PLAN USAGE")
                    Icon(
                        Icons.Default.ExpandMore,
                        contentDescription = "Collapse usage",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(18.dp).rotate(chevronRotation),
                    )
                }
                sections.forEachIndexed { idx, section ->
                    if (idx > 0) HorizontalDivider(color = palette.cardBorder)
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            providerIconRes(section.title)?.let { res ->
                                Image(painterResource(res), null, Modifier.size(15.dp))
                            }
                            Text(
                                section.title,
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.onSurface,
                            )
                        }
                        for ((name, limit) in section.rows) {
                            UsageRow(name, limit, now, providerIcon = null)
                        }
                    }
                }
                if (usage.error != null) {
                    Text(
                        "Couldn't refresh usage: ${usage.error.replace('_', ' ')}",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun UsageRow(name: String, limit: Limit, now: Long, providerIcon: Int?) {
    val fraction = (limit.percent / 100.0).toFloat().coerceIn(0f, 1f)
    val barColor = limitColour(limit.percent)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            modifier = Modifier.width(if (providerIcon != null) 92.dp else 72.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (providerIcon != null) {
                Image(painterResource(providerIcon), null, Modifier.size(15.dp))
            }
            Text(
                name,
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Box(
            modifier = Modifier
                .weight(1f)
                .height(4.dp)
                .clip(RoundedCornerShape(2.dp))
                .background(MaterialTheme.colorScheme.surfaceContainerHighest),
        ) {
            if (fraction > 0f) {
                Box(
                    modifier = Modifier
                        .fillMaxHeight()
                        .fillMaxWidth(fraction.coerceAtLeast(0.02f))
                        .clip(RoundedCornerShape(2.dp))
                        .background(barColor),
                )
            }
        }
        Text(
            "${limit.percent.toInt()}%",
            style = MaterialTheme.typography.labelMedium.copy(
                fontFeatureSettings = "tnum",
                fontWeight = if (limit.percent >= 90) FontWeight.Bold else FontWeight.SemiBold,
            ),
            color = if (limit.percent >= 90) barColor else MaterialTheme.colorScheme.onSurface,
            textAlign = TextAlign.End,
            modifier = Modifier.width(36.dp),
        )
        val reset = untilReset(limit.resetsAt, now)
        if (reset.isNotEmpty()) {
            Text(
                reset,
                style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.End,
                modifier = Modifier.width(46.dp),
                maxLines = 1,
            )
        }
    }
}
