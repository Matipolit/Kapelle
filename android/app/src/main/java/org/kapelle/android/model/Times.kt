package org.kapelle.android.model

import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale

/** When a turn began: `14:02` today, `Mon 14:02` within the week, the date before that; `""` when it isn't known. */
fun turnTime(at: Long, now: Long = System.currentTimeMillis(), zone: ZoneId = ZoneId.systemDefault()): String {
    if (at <= 0) return ""
    val then = Instant.ofEpochMilli(at).atZone(zone)
    val today = Instant.ofEpochMilli(now).atZone(zone)
    val days = ChronoUnit.DAYS.between(then.toLocalDate(), today.toLocalDate())
    val pattern = when {
        days == 0L -> "HH:mm"
        days in 1..6 -> "EEE HH:mm"
        then.year == today.year -> "d MMM HH:mm"
        else -> "d MMM yyyy HH:mm"
    }
    return DateTimeFormatter.ofPattern(pattern, Locale.ENGLISH).format(then)
}
