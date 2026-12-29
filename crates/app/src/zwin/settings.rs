//! Settings: a list of categories (General, Chats, Profiles, Computers) with
//! the one picked beside it; in a narrow window the list alone, a category opening over it. The
//! general ones (the chat's text size, the usage meter), the chats' (the model a new thread starts
//! with, the one that writes titles, importing T3 Code's), profiles (each tied to a Plasma activity or none), and the computers.
//! Every change applies at once.

use std::rc::Rc;

use kapelle_core::model::{ModelChoice, ProviderInfo};
use kapelle_core::profiles::Profile;
use kapelle_core::protocol::{Command, SettingsView};
use zax::reactive::{effect, signal, untrack};
use zax::{AnyView, Color, Cx, Icon, Key, Mods, NodeId, Signal, View, ViewExt, button, column, icon, icon_button, rich, row, scroll, select, separator, space, span, switch, text, text_input, toggle};

use super::parts::{Pad, compact_input, hairline_panel, page_head, panel_row, section, typo, when};
use super::state::{Page, Shared};

/// How wide the settings grow, logical pixels.
const WIDTH: f32 = 720.0;
/// How wide a profile's activity picker is, so their names line up.
const ACTIVITY: f32 = 176.0;

/// The categories: their names and icons.
const CATEGORIES: [(&str, Icon); 4] = [("General", Icon::Settings), ("Chats", Icon::MessageSquare), ("Profiles", Icon::Users), ("Computers", Icon::Monitor)];

/// Below this width the list of categories shows alone (34 grid units).
const NARROW: f32 = 34.0 * super::parts::GRID;

pub fn page(win: Shared) -> impl View + use<> {
    let size = win.shown.window_size;
    let narrow = move || size.with(|size| size.0 > 0.0 && size.0 < NARROW);
    // The category picked; in a narrow window, whether it is open over the list.
    let picked = signal(0usize);
    let opened = signal(false);
    // Back from a category opened over the list goes to the list.
    *win.page_back.borrow_mut() = Some(Rc::new(move || {
        if narrow() && opened.get_untracked() {
            opened.set(false);
            return true;
        }
        false
    }));
    let theme = super::theme_now();
    let list = {
        let theme = theme.clone();
        let [tr, tg, tb, _] = theme.text;
        let picked_bg: Color = [tr, tg, tb, if theme.dark { 0.085 } else { 0.075 }];
        let entries: Vec<AnyView> = CATEGORIES
            .iter()
            .enumerate()
            .map(|(at, (name, glyph))| {
                let hovered = signal(false);
                let (hover, accent, body, calm) = (theme.hover, theme.accent, theme.text, [tr, tg, tb, if theme.dark { 0.80 } else { 0.82 }]);
                let active = move || picked.get() == at && !narrow();
                let bar = column(())
                    .width(2.0)
                    .radius(1.0)
                    .background(move || if active() { accent } else { [0.0; 4] })
                    .inert(true)
                    .layout(|s| {
                        use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
                        s.position = Position::Absolute;
                        s.inset = Rect { left: L::length(0.0), right: L::auto(), top: L::length(space::XS), bottom: L::length(space::XS) };
                    });
                let label = rich(move || vec![span(*name).weight(if active() { 500 } else { 400 })])
                    .size(typo::UI)
                    .color(move || if active() { body } else { calm });
                AnyView::new(
                    row((bar, icon(*glyph).size(14.0).color(theme.text_dim), label))
                        .gap(space::S)
                        .align_center()
                        .height(28.0)
                        .pad(space::M, space::S, 0.0, 0.0)
                        .radius(theme.radii.small)
                        .background(move || if active() { picked_bg } else if hovered.get() { hover } else { [0.0; 4] })
                        .hovered(hovered)
                        .cursor(zax::CursorShape::Pointer)
                        .on_click(move || {
                            picked.set(at);
                            opened.set(true);
                        }),
                )
            })
            .collect();
        column(entries).gap(2.0).padding(space::S)
    };
    let category = {
        let win = win.clone();
        switch(move || picked.get(), move |at| category(win.clone(), at))
    };
    let title = move || if narrow() && opened.get() { CATEGORIES[picked.get()].0.to_string() } else { "Settings".to_string() };
    let nav_divider = column(()).width(1.0).background(theme.border);
    let list_column = row((column((list,)).width(200.0).background(theme.surface), nav_divider)).visible(move || !narrow());
    let narrow_list = when(move || narrow() && !opened.get(), {
        let theme = theme.clone();
        move || list_clone(picked, opened, &theme)
    });
    // Held to the page's height, not its content's: the category scrolls in it.
    let shown = column((category,)).grow(1.0).min_width(0.0).min_height(0.0).background(theme.canvas).visible(move || !narrow() || opened.get());
    column((page_head(win, title), row((list_column, narrow_list, shown)).grow(1.0).min_height(0.0))).grow(1.0).min_width(0.0).min_height(0.0).background(theme.canvas)
}

/// The list of categories alone, in a narrow window: full width, a chevron each.
fn list_clone(picked: Signal<usize>, opened: Signal<bool>, theme: &zax::Theme) -> impl View + use<> {
    let entries: Vec<AnyView> = CATEGORIES
        .iter()
        .enumerate()
        .map(|(at, (name, glyph))| {
            let hovered = signal(false);
            let hover = theme.hover;
            AnyView::new(
                row((icon(*glyph).size(16.0).color(theme.text_dim), text(*name).grow(1.0), icon(Icon::ChevronRight).size(14.0).color(theme.text_faint)))
                    .gap(space::S)
                    .align_center()
                    .padding_xy(space::M, space::M)
                    .radius(zax::radius::SMALL)
                    .background(move || if hovered.get() { hover } else { [0.0; 4] })
                    .hovered(hovered)
                    .cursor(zax::CursorShape::Pointer)
                    .on_click(move || {
                        picked.set(at);
                        opened.set(true);
                    }),
            )
        })
        .collect();
    column(entries).gap(2.0).padding(space::S).grow(1.0)
}

/// What a category holds.
fn category(win: Shared, at: usize) -> AnyView {
    let content = match at {
        0 => AnyView::new(column((
            section("APPEARANCE", hairline_panel((text_size(win.clone()), separator(), plasma_colors(win.clone())))),
            section("USAGE METER", hairline_panel((usage(win.clone(), "Claude", "claude", |s| s.show_claude_usage), separator(), usage(win.clone(), "Codex", "codex", |s| s.show_codex_usage), separator(), usage(win.clone(), "Antigravity", "antigravity", |s| s.show_antigravity_usage)))),
        ))
        .gap(space::L)),
        1 => AnyView::new(section("CHATS", hairline_panel((default_model(win.clone()), separator(), title_model(win.clone()), separator(), link_row("Chats from T3 Code", "Import…", win.clone(), Page::Import))))),
        2 => AnyView::new(profiles(win.clone())),
        // What each paired computer lets this one do is asked again whenever it shows, as on
        // the Computers page: a switch turned on there since is heard here.
        _ => {
            win.send(kapelle_core::protocol::Command::CheckComputers);
            return AnyView::new(super::machines::computers(win));
        }
    };
    // As wide as there is room for, up to `WIDTH`, centred (no wider than given, whatever its text).
    let body = row((column((content,)).max_width(WIDTH).grow(1.0).min_width(0.0).layout(|s| s.size.width = zax::taffy::Dimension::length(0.0)),)).justify_center();
    AnyView::new(scroll(body.padding_xy(space::XL, space::L)).grow(1.0).min_width(0.0))
}

/// A setting's row: what it sets on the left, its control on the right.
fn setting<L: Into<String>, V: View + 'static>(label: L, control: V) -> impl View + use<L, V> {
    panel_row((text(label.into()).size(typo::UI.size).grow(1.0).min_width(0.0), control))
}

/// A row with a button that shows another page.
fn link_row(label: &'static str, action: &'static str, win: Shared, to: Page) -> impl View + use<> {
    setting(label, button(action).small().on_click(move || win.show_page(to.clone())))
}

/// A local copy of what the settings say, for a two-way control: it follows `said` as the service
/// tells, and each change made in it is handed to `change`, unless the service says so already.
fn bound<T: Clone + PartialEq + 'static>(said: impl Fn() -> T + 'static, change: impl Fn(T) + 'static) -> Signal<T> {
    let said = Rc::new(said);
    let local = signal(untrack(|| said()));
    {
        let said = said.clone();
        effect(move || {
            let now = said();
            untrack(|| {
                if local.with(|local| *local != now) {
                    local.set(now);
                }
            });
        });
    }
    effect(move || {
        let wanted = local.get();
        untrack(|| {
            if said() != wanted {
                change(wanted);
            }
        });
    });
    local
}

/// The settings as the service last said; `None` until it has.
fn settings_now(win: &Shared) -> impl Fn() -> Option<SettingsView> + Clone + 'static {
    let settings = win.shown.settings;
    move || settings.get()
}

// ---- General

/// The text sizes offered, in points; 0 for the system's.
fn sizes() -> Vec<u32> {
    std::iter::once(0).chain(7..=24).collect()
}

/// The chat's text size (the chat, the composer and the reader).
fn text_size(win: Shared) -> impl View + use<> {
    let shown = win.shown.text_size;
    let system = system_size();
    let names: Vec<String> = sizes().into_iter().map(|size| if size > 0 { format!("{size} pt") } else if let Some(system) = system { format!("System ({system} pt)") } else { "System".to_string() }).collect();
    let index = bound(
        move || sizes().iter().position(|&size| size == shown.get()).unwrap_or(0),
        move |at| win.send(Command::SetTextSize { size: sizes().get(at).copied().filter(|&size| size > 0) }),
    );
    setting("Text size", select(names, index).small())
}

/// Use KDE Plasma's colour palette instead of Kapelle's Swiss Signal theme (takes effect on next start).
fn plasma_colors(win: Shared) -> impl View + use<> {
    let shown = win.shown.use_plasma_colors;
    let initial = shown.get_untracked();
    let on = bound(move || shown.get(), move |use_plasma| win.set_use_plasma_colors(use_plasma));
    let label = column((
        text("Use Plasma colours").size(typo::UI.size),
        when(move || shown.get() != initial, || text("Reopen the window to apply.").dim().size(typo::META.size)),
    ))
    .gap(2.0)
    .grow(1.0)
    .min_width(0.0);
    panel_row((label, toggle(on)))
}

/// Plasma's font size, in points (`kdeglobals`' `[General] font`), which the
/// System size says.
fn system_size() -> Option<u32> {
    let home = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config")))?;
    let text = std::fs::read_to_string(home.join("kdeglobals")).ok()?;
    let mut general = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            general = line == "[General]";
        } else if general && let Some(font) = line.strip_prefix("font=") {
            return font.split(',').nth(1)?.trim().parse::<f32>().ok().map(|points| points.round() as u32);
        }
    }
    None
}

/// Whether the usage meter shows `provider`'s limits: the agent's logo, its name, a switch.
fn usage(win: Shared, name: &'static str, provider: &'static str, shows: fn(&SettingsView) -> bool) -> impl View + use<> {
    let settings = settings_now(&win);
    let on = bound(move || settings().as_ref().is_none_or(shows), move |shown| win.send(Command::SetUsageShown { provider: provider.to_string(), shown }));
    let logo: AnyView = match super::logos::logo(provider) {
        Some((glyph, tint)) => AnyView::new(icon(glyph).size(16.0).color(tint)),
        None => super::parts::nothing(),
    };
    panel_row((logo, text(name).size(typo::UI.size).grow(1.0).min_width(0.0), toggle(on)))
}

// ---- Chats

/// Every model of every agent that is there, named with its agent, and where among them the one
/// chosen is: `now`, listed last when its agent isn't there or no longer has it.
fn models(now: Option<&ModelChoice>, providers: &[ProviderInfo]) -> (Vec<(String, ModelChoice)>, Option<usize>) {
    let mut list: Vec<(String, ModelChoice)> = Vec::new();
    for provider in providers.iter().filter(|p| p.available) {
        for model in &provider.models {
            list.push((format!("{} · {}", provider.name, model.name), ModelChoice { provider: provider.id.clone(), model: model.id.clone(), options: Default::default() }));
        }
    }
    let Some(now) = now else { return (list, None) };
    let at = list.iter().position(|(_, choice)| choice.provider == now.provider && choice.model == now.model).unwrap_or_else(|| {
        list.push((format!("{} · {} (not available)", now.provider, now.model), now.clone()));
        list.len() - 1
    });
    (list, Some(at))
}

/// What a new thread starts with: an agent's model, and its effort where it has one.
fn default_model(win: Shared) -> impl View + use<> {
    let settings = settings_now(&win);
    let providers = win.shown.providers;
    let shown = move || (settings().map(|settings| settings.default_model), providers.get());
    let picker = switch(shown, move |(now, providers)| {
        let Some(now) = now else { return super::parts::nothing() };
        let known = |choice: &ModelChoice| providers.iter().find(|p| p.id == choice.provider).and_then(|p| p.models.iter().find(|m| m.id == choice.model)).cloned();
        let (list, at) = models(Some(&now), &providers);
        // Each with the options it starts with: what is set now where it has that, else its own.
        let choices: Vec<ModelChoice> = list
            .iter()
            .map(|(_, choice)| known(choice).map_or_else(|| choice.clone(), |model| ModelChoice { options: super::composer::options_for(&model, &now), ..choice.clone() }))
            .collect();
        let model = picked(win.clone(), list.into_iter().map(|(name, _)| name).collect(), at.unwrap_or(0), choices);
        let effort = known(&now).and_then(|model| model.options.into_iter().find(|option| option.id == "effort")).filter(|option| !option.values.is_empty());
        let effort: AnyView = match effort {
            Some(option) => {
                let set = now.options.get(&option.id).or(option.default.as_ref());
                let at = option.values.iter().position(|value| Some(value) == set).unwrap_or(0);
                let choices = option.values.iter().map(|value| {
                    let mut choice = now.clone();
                    choice.options.insert(option.id.clone(), value.clone());
                    choice
                });
                let choices = choices.collect();
                AnyView::new(picked(win.clone(), option.values, at, choices).tooltip(option.name))
            }
            None => super::parts::nothing(),
        };
        AnyView::new(row((model, effort)).gap(space::S).align_center())
    });
    setting("Default model", picker)
}

/// A list of `names`, the one at `at` shown: another picked sets the default model to the choice
/// at its place.
fn picked(win: Shared, names: Vec<String>, at: usize, choices: Vec<ModelChoice>) -> impl View + use<> {
    let index = signal(at);
    effect(move || {
        let picked = index.get();
        if picked != at
            && let Some(model) = choices.get(picked).cloned()
        {
            untrack(|| win.send(Command::SetDefaultModel { model }));
        }
    });
    select(names, index).small()
}

/// Who writes a thread's title: the first line of its first message, or a model.
fn title_model(win: Shared) -> impl View + use<> {
    let settings = settings_now(&win);
    let providers = win.shown.providers;
    // The first line, then the models.
    let choices = move || {
        let now = settings().and_then(|settings| settings.title_model);
        let (offered, at) = models(now.as_ref(), &providers.get());
        let mut list: Vec<(String, Option<ModelChoice>)> = vec![("First line of the message".to_string(), None)];
        list.extend(offered.into_iter().map(|(name, choice)| (name, Some(choice))));
        (list, at.map_or(0, |at| at + 1))
    };
    let picker = switch(choices, move |(list, at)| {
        let index = signal(at);
        let win = win.clone();
        let names: Vec<String> = list.iter().map(|(name, _)| name.clone()).collect();
        effect(move || {
            let picked = index.get();
            if picked != at {
                let model = list.get(picked).and_then(|(_, choice)| choice.clone());
                untrack(|| win.send(Command::SetTitleModel { model }));
            }
        });
        select(names, index).small()
    });
    setting("Thread titles", picker)
}

// ---- Profiles

/// The profiles, a row each: its name to type over, the Plasma activity it is tied to, and a way
/// to remove it; and a row to add one.
fn profiles(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let activities = signal(None::<Vec<(String, String)>>);
    let listing = WithCx(move |cx: &mut Cx| {
        let sender = cx.channel(move |listed: Vec<(String, String)>| activities.set(Some(listed)));
        std::thread::spawn(move || {
            sender.send(plasma_activities());
        });
        column(())
    });
    let listed = win.shown.settings;
    let with_activities = move || activities.with(|listed| listed.as_ref().is_some_and(|listed| !listed.is_empty()));
    let col_head = {
        let theme = theme.clone();
        let [r, g, b, _] = theme.text;
        let head_bg: Color = [r, g, b, 0.02];
        let act_col = when(with_activities, move || rich(vec![span("Plasma activity").weight(600)]).size(typo::META).color(theme.text_faint).width(ACTIVITY));
        column((
            panel_row((
                rich(vec![span("Name").weight(600)]).size(typo::META).color(theme.text_faint).grow(1.0).min_width(0.0),
                act_col,
                column(()).width(28.0),
            ))
            .background(head_bg),
            separator(),
        ))
    };
    let rows = {
        let win = win.clone();
        switch(move || (listed.with(|settings| settings.as_ref().map(|settings| settings.profiles.clone()).unwrap_or_default()), activities.get()), move |(profiles, activities)| {
            let mut entries: Vec<AnyView> = Vec::new();
            for profile in &profiles {
                entries.push(AnyView::new(profile_row(win.clone(), profile, &profiles, activities.as_deref())));
                entries.push(AnyView::new(separator()));
            }
            AnyView::new(column(entries))
        })
    };
    let name = signal(String::new());
    let add = {
        let win = win.clone();
        Rc::new(move || {
            let typed = name.get_untracked();
            if typed.trim().is_empty() {
                return;
            }
            win.send(Command::AddProfile { name: typed.trim().to_string() });
            name.set(String::new());
        })
    };
    let enter = add.clone();
    let field = text_input()
        .value(name)
        .placeholder("New profile…")
        .size(theme.type_scale.small)
        .on_key(move |ev| match (&ev.key, ev.mods) {
            (Key::Enter, m) if m == Mods::NONE => {
                enter();
                true
            }
            _ => false,
        })
        .radius(theme.radii.small)
        .layout(compact_input);
    let adding = panel_row((field, button("Add").small().icon(Icon::Plus).enabled(move || !name.with(|name| name.trim().is_empty())).on_click(move || add())))
        .background(theme.sunken);
    let said = move || {
        if with_activities() {
            "The sidebar shows the projects of the profile picked in it. A profile tied to an activity is picked when you switch to that activity."
        } else {
            "The sidebar shows the projects of the profile picked in it."
        }
        .to_string()
    };
    column((
        listing,
        section("PROFILES", hairline_panel((col_head, rows, adding))),
        text(said).dim().size(theme.type_scale.small.size).padding_xy(2.0, 0.0),
    ))
    .gap(space::S)
}

/// One profile: its name (Enter renames it, Escape puts it back), its activity, and Remove.
fn profile_row(win: Shared, profile: &Profile, all: &[Profile], activities: Option<&[(String, String)]>) -> impl View + use<> {
    let theme = super::theme_now();
    let id = profile.id;
    let start = profile.name.clone();
    let name = signal(start.clone());
    let rename = {
        let win = win.clone();
        let start = start.clone();
        Rc::new(move || {
            let typed = name.get_untracked();
            if !typed.trim().is_empty() && typed != start {
                win.send(Command::RenameProfile { profile: id, name: typed.trim().to_string() });
            }
        })
    };
    let on_enter = rename.clone();
    let on_blur = rename.clone();
    let back = start.clone();
    // Renamed on Enter, and on leaving the field.
    let field = text_input()
        .value(name)
        .size(theme.type_scale.small)
        .on_blur(move || on_blur())
        .on_key(move |ev| match (&ev.key, ev.mods) {
            (Key::Enter, m) if m == Mods::NONE => {
                on_enter();
                true
            }
            (Key::Escape, _) if name.with_untracked(|name| *name != back) => {
                name.set(back.clone());
                true
            }
            _ => false,
        })
        .radius(theme.radii.small)
        .layout(compact_input);
    let edited = {
        let start = start.clone();
        move || name.with(|name| !name.trim().is_empty() && *name != start)
    };
    let save = when(edited, move || {
        let rename = rename.clone();
        icon_button(Icon::Check).small().on_click(move || rename()).tooltip("Rename (Enter)")
    });

    // Plasma's activities, and the one it is tied to even when they can't be listed.
    let mut choices: Vec<(String, String)> = vec![(String::new(), "No activity".to_string())];
    choices.extend(activities.unwrap_or_default().iter().cloned());
    if let Some(tied) = &profile.activity
        && !choices.iter().any(|(each, _)| each == tied)
    {
        choices.push((tied.clone(), "Its activity (not listed)".to_string()));
    }
    let at = choices.iter().position(|(each, _)| Some(each) == profile.activity.as_ref()).unwrap_or(0);
    let index = signal(at);
    {
        let win = win.clone();
        let ids: Vec<String> = choices.iter().map(|(each, _)| each.clone()).collect();
        effect(move || {
            let picked = index.get();
            if picked != at {
                let activity = ids.get(picked).cloned().filter(|each| !each.is_empty());
                untrack(|| win.send(Command::SetProfileActivity { profile: id, activity }));
            }
        });
    }
    // Picking needs a list, or one tied to take away.
    let activity: AnyView = if choices.len() > 1 { AnyView::new(column((select(choices.into_iter().map(|(_, name)| name), index).small(),)).width(ACTIVITY)) } else { super::parts::nothing() };

    // Where its projects go: the first other profile.
    let heir = all.iter().find(|other| other.id != id).map(|other| other.name.clone());
    let title = format!("Remove the profile \u{201c}{}\u{201d}?", profile.name);
    let subtitle = match heir {
        Some(heir) => format!("Its projects and scratch chats go to \u{201c}{heir}\u{201d}. Nothing is deleted."),
        None => "Nothing is deleted; with no profiles, the sidebar shows every project.".to_string(),
    };
    let remove = icon_button(Icon::Trash).small().on_click(move || {
        let doer = win.clone();
        win.ask(super::dialogs::Ask::new(title.clone(), subtitle.clone(), "Remove", move || doer.send(Command::RemoveProfile { profile: id })));
    })
    .tooltip("Remove");
    panel_row((row((field, save)).gap(space::XS).align_center().grow(1.0).min_width(0.0), activity, remove))
}

/// Plasma's activities, `(id, name)`, through its activity manager on the session bus (asked with
/// systemd's `busctl`); none without it.
fn plasma_activities() -> Vec<(String, String)> {
    let asked = std::process::Command::new("busctl")
        .args(["--user", "--json=short", "--timeout=1", "call", "--auto-start=no", "org.kde.ActivityManager", "/ActivityManager/Activities", "org.kde.ActivityManager.Activities", "ListActivitiesWithInformation"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    let Ok(output) = asked.inspect_err(|err| log::debug!("couldn't ask for Plasma's activities: {err}")) else { return Vec::new() };
    if !output.status.success() {
        return Vec::new();
    }
    // `{"type":"a(ssssi)","data":[[[id, name, description, icon, state], …]]}`
    let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    let listed = answer["data"][0].as_array().cloned().unwrap_or_default();
    listed.iter().filter_map(|activity| Some((activity[0].as_str()?.to_string(), activity[1].as_str()?.to_string()))).collect()
}

/// A view made with the `Cx` at hand, for what only it gives (a channel from another thread).
struct WithCx<F>(F);

impl<V: View + 'static, F: FnOnce(&mut Cx) -> V> View for WithCx<F> {
    fn build(self, cx: &mut Cx) -> NodeId {
        (self.0)(cx).build(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapelle_core::model::ModelInfo;

    fn provider(id: &str, name: &str, available: bool, models: &[&str]) -> ProviderInfo {
        ProviderInfo {
            id: id.into(),
            name: name.into(),
            account: String::new(),
            available,
            problem: String::new(),
            models: models.iter().map(|model| ModelInfo { id: model.to_string(), name: model.to_uppercase(), description: String::new(), options: Vec::new() }).collect(),
            permission_modes: Vec::new(),
            reviews_edits: false,
            reviews_everywhere: false,
        }
    }

    fn choice(provider: &str, model: &str) -> ModelChoice {
        ModelChoice { provider: provider.into(), model: model.into(), options: [("effort".to_string(), "high".to_string())].into() }
    }

    fn names(now: Option<&ModelChoice>, providers: &[ProviderInfo]) -> (Vec<String>, Option<usize>) {
        let (list, at) = models(now, providers);
        (list.into_iter().map(|(name, _)| name).collect(), at)
    }

    #[test]
    fn the_models_of_the_agents_that_are_there_are_offered() {
        let providers = [provider("claude", "Claude", true, &["opus", "haiku"]), provider("codex", "Codex", false, &["gpt"])];
        // Known by its agent and model, whatever its effort.
        assert_eq!(names(Some(&choice("claude", "haiku")), &providers), (vec!["Claude · OPUS".to_string(), "Claude · HAIKU".into()], Some(1)));
        assert_eq!(names(None, &providers).1, None);
    }

    #[test]
    fn a_default_that_is_gone_is_still_listed() {
        let providers = [provider("claude", "Claude", true, &["opus"]), provider("codex", "Codex", false, &["gpt"])];
        // Its agent isn't there; its agent is, and no longer has the model.
        for (gone, said) in [(choice("codex", "gpt"), "codex · gpt (not available)"), (choice("claude", "old"), "claude · old (not available)")] {
            assert_eq!(names(Some(&gone), &providers), (vec!["Claude · OPUS".to_string(), said.into()], Some(1)));
            assert_eq!(models(Some(&gone), &providers).0[1].1, gone, "kept as it was set");
        }
    }
}
