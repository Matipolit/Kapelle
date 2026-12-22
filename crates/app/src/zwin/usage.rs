//! The plan usage at the foot of the sidebar: each agent's limits, a bar each, amber from 90%,
//! red from 97% (`kapelle_core::usage::FIRST` and `SECOND`), with every limit in the tooltip. A
//! reading older than 20 minutes is dimmed. An agent's name folds its limits away to one line,
//! which keeps the fullest of them; the settings take an agent out altogether.

use kapelle_core::protocol::UsageView;
use kapelle_core::usage::Limit;
use zax::reactive::{interval, signal};
use zax::{AnyView, Color, Icon, Theme, TypeSize, View, ViewExt, column, icon, rich, row, separator, space, span, switch, text};

use super::state::Shared;

/// A section of the meter: an agent and its limits, each with the name its line shows.
struct Section {
    id: &'static str,
    title: &'static str,
    rows: Vec<(String, Limit)>,
}

pub fn meter(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let usage = win.shown.usage;
    let settings = win.shown.settings;
    let folded = win.shown.folded_usage;
    // The clock, read once a minute, for the times to reset.
    let now = signal(unix_now());
    let _ticks = interval(std::time::Duration::from_secs(60), move || now.set(unix_now()));
    let shape = move || {
        let shows = settings.with(|settings| settings.as_ref().map_or((true, true, true), |s| (s.show_claude_usage, s.show_codex_usage, s.show_antigravity_usage)));
        (usage.get(), shows, folded.get(), now.get() / 60)
    };
    switch(shape, move |(usage, shows, folded, minute)| {
        let Some(usage) = usage else { return super::parts::nothing() };
        let sections = sections(&usage, shows);
        if sections.is_empty() {
            return super::parts::nothing();
        }
        let now = minute * 60;
        let stale = usage.fetched_at.is_none_or(|at| now - at > 1200);
        let mut parts: Vec<AnyView> = Vec::new();
        // The names' column as wide as the widest name of every section: the bars line up.
        let widest = sections.iter().flat_map(|section| section.rows.iter().map(|(name, _)| name.chars().count())).max().unwrap_or(0);
        let name_width = (widest as f32 * theme.type_scale.caption.size * 0.6).ceil().max(24.0);
        for (n, section) in sections.iter().enumerate() {
            if n > 0 {
                parts.push(AnyView::new(column((separator(),)).padding_xy(0.0, space::XS).opacity(0.6)));
            }
            let is_folded = folded.contains(section.id);
            let fullest = section.rows.iter().map(|(_, limit)| limit.percent).fold(0.0f64, f64::max);
            let (id, win) = (section.id, win.clone());
            let caption = theme.type_scale.caption;
            // The agent's logo before its name; the name and the arrow brighten under the pointer.
            let hovered = signal(false);
            let logo: AnyView = match super::logos::logo(section.id) {
                Some((glyph, tint)) => AnyView::new(icon(glyph).size(12.0).color(tint)),
                None => super::parts::nothing(),
            };
            let head = row((
                logo,
                rich(vec![span(section.title).weight(600)]).size(caption).color(theme.text).opacity(move || if hovered.get() { 1.0f32 } else { 0.7 }).grow(1.0),
                text(if is_folded { format!("{}%", fullest.floor()) } else { String::new() }).size(caption.size).color(if fullest >= 90.0 { colour(&theme, fullest) } else { theme.text_dim }),
                icon(if is_folded { Icon::ChevronRight } else { Icon::ChevronDown }).size(12.0).color(theme.text).opacity(move || if hovered.get() { 1.0f32 } else { 0.5 }),
            ))
            .gap(space::XS)
            .align_center()
            .hovered(hovered)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || win.fold_usage(id, !is_folded));
            parts.push(AnyView::new(head));
            if !is_folded {
                for (name, limit) in &section.rows {
                    parts.push(AnyView::new(limit_row(&theme, name, limit, now, name_width)));
                }
            }
        }
        let details = details(&usage, &sections, now, stale);
        AnyView::new(column(parts).gap(2.0).opacity(if stale { 0.5 } else { 1.0 }).tooltip(details))
    })
}

/// Every limit of another computer's usage, a line each: what hovering it says.
pub fn said(usage: &UsageView) -> String {
    let now = unix_now();
    let sections = sections(usage, (true, true, true));
    if sections.is_empty() { String::new() } else { details(usage, &sections, now, usage.fetched_at.is_none_or(|at| now - at > 1200)) }
}

/// One limit: its name, a bar, how full, and how long until it resets.
fn limit_row(theme: &Theme, name: &str, limit: &Limit, now: i64, name_width: f32) -> impl View + use<> {
    let small = TypeSize { size: theme.type_scale.caption.size, line: theme.type_scale.caption.line };
    let percent = limit.percent.clamp(0.0, 100.0) as f32;
    let fill = colour(theme, limit.percent);
    let [r, g, b, _] = theme.text;
    let bar = row((column(()).layout(move |s| s.size.width = zax::taffy::Dimension::percent(percent / 100.0)).height(4.0).radius(2.0).background(fill),))
        .height(4.0)
        .radius(2.0)
        .background([r, g, b, 0.14])
        .grow(1.0)
        .min_width(16.0);
    let reset = limit.resets_at.map(|at| until(at - now)).unwrap_or_default();
    // The percentages and the resets right-aligned in their columns.
    row((
        text(name.to_string()).size(small.size).elide().width(name_width),
        bar,
        end(text(format!("{}%", limit.percent.floor())).size(small.size).color(if limit.percent >= 90.0 { fill } else { theme.text }), 36.0),
        end(text(reset).size(small.size).dim(), 52.0),
    ))
    .gap(space::S)
    .align_center()
}

/// Each agent's limits, as the settings show them: Claude's session and week; Codex's and
/// Antigravity's each, by short names.
fn sections(usage: &UsageView, (claude, codex, antigravity): (bool, bool, bool)) -> Vec<Section> {
    let mut sections = Vec::new();
    if claude {
        let rows: Vec<(String, Limit)> = [("5h", "session"), ("Week", "weekly_all")]
            .into_iter()
            .filter_map(|(name, kind)| usage.limits.iter().find(|limit| limit.kind == kind).map(|limit| (name.to_string(), limit.clone())))
            .collect();
        sections.push(Section { id: "claude", title: "Claude", rows });
    }
    if codex {
        sections.push(Section { id: "codex", title: "Codex", rows: usage.codex.iter().map(|limit| (short_name(&limit.label), limit.clone())).collect() });
    }
    if antigravity {
        sections.push(Section { id: "antigravity", title: "Antigravity", rows: usage.antigravity.iter().map(|limit| (short_name(&limit.label), limit.clone())).collect() });
    }
    sections.retain(|section| !section.rows.is_empty());
    sections
}

/// `Codex · 5-hour` → `5h`, `Codex · weekly` → `Week`, `Antigravity · Gemini 5-hour` →
/// `Gemini 5h`: the window in the same words everywhere.
fn short_name(label: &str) -> String {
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

/// The bar's colour: calm monochrome normally, amber from 90%, red from 97%.
fn colour(theme: &Theme, percent: f64) -> Color {
    if percent >= 97.0 {
        theme.negative
    } else if percent >= 90.0 {
        theme.warning
    } else {
        let [r, g, b, _] = theme.text;
        [r, g, b, if theme.dark { 0.72 } else { 0.68 }]
    }
}

/// How long until a reset `seconds` from now: `45m`, `2h 10m`, `6d 23h`.
fn until(seconds: i64) -> String {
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

/// Every limit, a line each, and when they were read.
fn details(usage: &UsageView, sections: &[Section], now: i64, stale: bool) -> String {
    let mut lines: Vec<String> = sections
        .iter()
        .flat_map(|section| {
            section.rows.iter().map(|(_, limit)| {
                let reset = limit.resets_at.map(|at| format!("  resets {}", day_and_time(at * 1000))).unwrap_or_default();
                format!("{}  {}%{reset}", limit.label, limit.percent.floor())
            })
        })
        .collect();
    let read = match usage.fetched_at {
        None => "Not read yet".to_string(),
        Some(at) if stale => format!("Last updated {} min ago", (now - at) / 60),
        Some(at) => format!("Read {}", super::chat::clock_time(at * 1000)),
    };
    let failed = usage.error.as_ref().map(|error| format!(" ({})", error.replace('_', " "))).unwrap_or_default();
    lines.push(String::new());
    lines.push(format!("{read}{failed}"));
    lines.join("\n")
}

/// `view` at the end of a column `width` wide.
fn end<V: View + 'static>(view: V, width: f32) -> impl View {
    row((view,)).width(width).layout(|s| s.justify_content = zax::taffy::JustifyContent::END)
}

/// A moment as `Mon 14:00`: a weekly limit's reset is days away.
fn day_and_time(ms: i64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let tm = super::chat::local(ms);
    format!("{} {:02}:{:02}", DAYS[tm.tm_wday.rem_euclid(7) as usize], tm.tm_hour, tm.tm_min)
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_go_by_short_names() {
        assert_eq!(short_name("Codex · 5-hour"), "5h");
        assert_eq!(short_name("Codex · weekly"), "Week");
        assert_eq!(short_name("Antigravity · Gemini 5-hour"), "Gemini 5h");
        assert_eq!(short_name("Antigravity · Claude/GPT weekly"), "Others week");
        assert_eq!(short_name("Codex · 168 h"), "7d");
    }

    #[test]
    fn resets_are_said_relative() {
        assert_eq!(until(45 * 60), "45m");
        assert_eq!(until(2 * 3600 + 10 * 60), "2h 10m");
        assert_eq!(until(6 * 86400 + 23 * 3600), "6d 23h");
        assert_eq!(until(-5), "0m");
    }
}
