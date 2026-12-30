//! Numbers and names said in few letters: a limit's name, the time left, a count of tokens.

/// `Codex · 5-hour` → `5h`, `Codex · weekly` → `Week`, `Antigravity · Gemini 5-hour` →
/// `Gemini 5h`: the window in the same words everywhere.
pub fn limit_name(label: &str) -> String {
    let name = label.replace("Codex · ", "").replace("Antigravity · ", "");
    match name.as_str() {
        "5-hour" => return "5h".into(),
        "weekly" => return "Week".into(),
        _ => {}
    }
    for (suffix, short) in [(" 5-hour", " 5h"), (" weekly", " week")] {
        if let Some(pool) = name.strip_suffix(suffix) {
            let pool = if pool == "Claude/GPT" { "Others" } else { pool };
            return format!("{pool}{short}");
        }
    }
    if let Some(hours) = name.strip_suffix(" h").and_then(|h| h.parse::<u32>().ok()) {
        return if hours >= 24 { format!("{}d", (hours as f32 / 24.0).round()) } else { format!("{hours}h") };
    }
    name
}

/// How long until what is `seconds` from now: `45m`, `2h 10m`, `6d 23h`.
pub fn until(seconds: i64) -> String {
    let minutes = (seconds / 60).max(0);
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return if minutes % 60 == 0 { format!("{hours}h") } else { format!("{hours}h {}m", minutes % 60) };
    }
    let (days, rest) = (hours / 24, hours % 24);
    if rest == 0 { format!("{days}d") } else { format!("{days}d {rest}h") }
}

/// A count of tokens: `950`, `62k`, `1.2M`.
pub fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..999_500 => format!("{}k", (n as f64 / 1000.0).round()),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_go_by_short_names() {
        assert_eq!(limit_name("Codex · 5-hour"), "5h");
        assert_eq!(limit_name("Codex · weekly"), "Week");
        assert_eq!(limit_name("Antigravity · Gemini 5-hour"), "Gemini 5h");
        assert_eq!(limit_name("Antigravity · Claude/GPT weekly"), "Others week");
        assert_eq!(limit_name("Codex · 168 h"), "7d");
    }

    #[test]
    fn times_left_are_said_relative() {
        assert_eq!(until(45 * 60), "45m");
        assert_eq!(until(2 * 3600 + 10 * 60), "2h 10m");
        assert_eq!(until(6 * 86400 + 23 * 3600), "6d 23h");
        assert_eq!(until(-5), "0m");
    }

    #[test]
    fn tokens_are_said_short() {
        assert_eq!(tokens(950), "950");
        assert_eq!(tokens(62_400), "62k");
        assert_eq!(tokens(999_499), "999k");
        assert_eq!(tokens(999_500), "1.0M");
        assert_eq!(tokens(1_234_567), "1.2M");
    }
}
