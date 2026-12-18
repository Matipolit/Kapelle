//! Settings: the general ones (the chat's text size, the model new threads start on, the usage
//! meter), the chats' (the model that writes titles, importing T3 Code's), profiles (each tied to a
//! Plasma activity or none), and the way to the computers. Every change applies at once.

use std::rc::Rc;

use kapelle_core::model::{ModelChoice, PermissionMode, ProviderInfo};
use kapelle_core::profiles::Profile;
use kapelle_core::protocol::{Command, SettingsView};
use zax::reactive::{effect, signal, untrack};
use zax::{AnyView, Cx, Icon, Key, Mods, NodeId, Signal, View, ViewExt, button, column, icon_button, panel, rich, row, scroll, select, space, span, switch, text, text_input, toggle};

use super::parts::{confirm, page_head, when};
use super::state::{Page, Shared};

/// How wide the settings grow, logical pixels.
const WIDTH: f32 = 720.0;
/// How wide a profile's activity picker is, so their names line up.
const ACTIVITY: f32 = 200.0;

pub fn page(win: Shared) -> impl View + use<> {
    let body = column((
        section("General", panel((text_size(win.clone()), new_threads(win.clone())))),
        section("Usage meter", panel((usage(win.clone(), "Claude", "claude", |s| s.show_claude_usage), usage(win.clone(), "Codex", "codex", |s| s.show_codex_usage), usage(win.clone(), "Antigravity", "antigravity", |s| s.show_antigravity_usage)))),
        section("Chats", panel((title_model(win.clone()), link_row("Chats from T3 Code", "Import…", win.clone(), Page::Import)))),
        section("Profiles", profiles(win.clone())),
        section("Computers", panel((link_row("Other computers, this one's service, remote access and pairing", "Computers…", win.clone(), Page::Computers),))),
    ))
    .gap(space::XL)
    .grow(1.0)
    .max_width(WIDTH);
    let content = column((body,)).align_center().padding_xy(space::XL, space::L);
    column((page_head(win, || "Settings".to_string()), scroll(content).grow(1.0))).grow(1.0).min_width(0.0)
}

/// A group of settings under its title.
fn section<V: View>(title: &'static str, body: V) -> impl View + use<V> {
    let theme = super::theme_now();
    column((rich(vec![span(title).weight(600)]).size(theme.type_scale.small).color(theme.text_dim).padding_xy(space::XS, 0.0), body)).gap(space::S)
}

/// A setting's row: what it sets on the left, its control on the right.
fn setting<L: Into<String>, V: View>(label: L, control: V) -> impl View + use<L, V> {
    row((text(label.into()).grow(1.0).min_width(0.0), control)).gap(space::L).align_center().padding_xy(space::XS, 0.0)
}

/// A row with a button that shows another page.
fn link_row(label: &'static str, action: &'static str, win: Shared, to: Page) -> impl View + use<> {
    setting(label, button(action).on_click(move || win.show_page(to.clone())))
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
    let names: Vec<String> = sizes().into_iter().map(|size| if size == 0 { "System".to_string() } else { format!("{size} pt") }).collect();
    let index = bound(
        move || sizes().iter().position(|&size| size == shown.get()).unwrap_or(0),
        move |at| win.send(Command::SetTextSize { size: sizes().get(at).copied().filter(|&size| size > 0) }),
    );
    setting("Text size", select(names, index))
}

/// The model and mode new threads start on: read only, as nothing sets them but the config file.
fn new_threads(win: Shared) -> impl View + use<> {
    let settings = settings_now(&win);
    let providers = win.shown.providers;
    let said = move || match settings() {
        Some(settings) => format!("{} · {}", choice_name(&providers.get(), &settings.default_model), mode_name(settings.default_permission_mode)),
        None => String::new(),
    };
    let theme = super::theme_now();
    setting("New threads start on", column((text(said), text("Set in Kapelle's config.json").dim().size(theme.type_scale.caption.size))).layout(|s| s.align_items = zax::taffy::AlignItems::END))
}

/// What `choice` is called: its provider's name and its model's, and the options picked.
fn choice_name(providers: &[ProviderInfo], choice: &ModelChoice) -> String {
    let provider = providers.iter().find(|p| p.id == choice.provider);
    let model = provider.and_then(|p| p.models.iter().find(|m| m.id == choice.model));
    let mut said = format!("{} · {}", provider.map_or(choice.provider.as_str(), |p| p.name.as_str()), model.map_or(choice.model.as_str(), |m| m.name.as_str()));
    for (option, value) in &choice.options {
        let name = model.and_then(|m| m.options.iter().find(|o| o.id == *option)).map_or(option.as_str(), |o| o.name.as_str());
        said.push_str(&format!(" · {name} {value}"));
    }
    said
}

fn mode_name(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::FullAccess => "Full access",
        PermissionMode::AcceptEdits => "Accept edits",
        PermissionMode::Ask => "Ask",
    }
}

/// Whether the usage meter shows `provider`'s limits.
fn usage(win: Shared, name: &'static str, provider: &'static str, shows: fn(&SettingsView) -> bool) -> impl View + use<> {
    let settings = settings_now(&win);
    let on = bound(move || settings().as_ref().is_none_or(shows), move |shown| win.send(Command::SetUsageShown { provider: provider.to_string(), shown }));
    setting(name, toggle(on))
}

// ---- Chats

/// Who writes a thread's title: the first line of its first message, or a model.
fn title_model(win: Shared) -> impl View + use<> {
    let settings = settings_now(&win);
    let providers = win.shown.providers;
    // The first line, then every model of every provider that is there; and the model chosen
    // when its provider isn't there now.
    let choices = move || {
        let now = settings().and_then(|settings| settings.title_model);
        let mut list: Vec<(String, Option<ModelChoice>)> = vec![("First line of the message".to_string(), None)];
        for provider in providers.get().iter().filter(|p| p.available) {
            for model in &provider.models {
                list.push((format!("{} · {}", provider.name, model.name), Some(ModelChoice { provider: provider.id.clone(), model: model.id.clone(), options: Default::default() })));
            }
        }
        let same = |a: &ModelChoice, b: &ModelChoice| a.provider == b.provider && a.model == b.model;
        if let Some(now) = &now
            && !list.iter().any(|(_, choice)| choice.as_ref().is_some_and(|choice| same(choice, now)))
        {
            list.push((format!("{} · {} (not available)", now.provider, now.model), Some(now.clone())));
        }
        let at = now.map_or(0, |now| list.iter().position(|(_, choice)| choice.as_ref().is_some_and(|choice| same(choice, &now))).unwrap_or(0));
        (list, at)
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
        select(names, index)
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
    let rows = {
        let win = win.clone();
        switch(move || (listed.with(|settings| settings.as_ref().map(|settings| settings.profiles.clone()).unwrap_or_default()), activities.get()), move |(profiles, activities)| {
            let rows: Vec<AnyView> = profiles.iter().map(|profile| AnyView::new(profile_row(win.clone(), profile, &profiles, activities.as_deref()))).collect();
            AnyView::new(column(rows).gap(space::S))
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
        .placeholder("New profile")
        .on_key(move |ev| match (&ev.key, ev.mods) {
            (Key::Enter, m) if m == Mods::NONE => {
                enter();
                true
            }
            _ => false,
        })
        .grow(1.0)
        .min_width(0.0);
    let adding = row((field, button("Add").icon(Icon::Plus).enabled(move || !name.with(|name| name.trim().is_empty())).on_click(move || add()))).gap(space::S).align_center().padding_xy(space::XS, 0.0);
    let with_activities = move || activities.with(|listed| listed.as_ref().is_some_and(|listed| !listed.is_empty()));
    let said = move || {
        if with_activities() {
            "The sidebar shows the projects of the profile picked in it. A profile tied to an activity is picked when you switch to that activity."
        } else {
            "The sidebar shows the projects of the profile picked in it."
        }
        .to_string()
    };
    column((listing, panel((rows, adding)), text(said).dim().size(theme.type_scale.small.size).padding_xy(space::XS, 0.0))).gap(space::S)
}

/// One profile: its name (Enter renames it, Escape puts it back), its activity, and Remove.
fn profile_row(win: Shared, profile: &Profile, all: &[Profile], activities: Option<&[(String, String)]>) -> impl View + use<> {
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
    let back = start.clone();
    let field = text_input()
        .value(name)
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
        .grow(1.0)
        .min_width(0.0);
    let edited = {
        let start = start.clone();
        move || name.with(|name| !name.trim().is_empty() && *name != start)
    };
    let save = when(edited, move || {
        let rename = rename.clone();
        icon_button(Icon::Check).on_click(move || rename()).tooltip("Rename (Enter)")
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
    let activity: AnyView = if choices.len() > 1 { AnyView::new(column((select(choices.into_iter().map(|(_, name)| name), index),)).width(ACTIVITY)) } else { AnyView::new(column(())) };

    // Where its projects go: the first other profile.
    let heir = all.iter().find(|other| other.id != id).map(|other| other.name.clone());
    let question = format!(
        "Remove the profile “{}”? {}",
        profile.name,
        match heir {
            Some(heir) => format!("Its projects and scratch chats go to “{heir}”. Nothing is deleted."),
            None => "Nothing is deleted; with no profiles, the sidebar shows every project.".to_string(),
        }
    );
    let removing = signal(false);
    let remove = icon_button(Icon::X).on_click(move || removing.set(true)).tooltip("Remove");
    let remove = confirm(remove, removing, move || question.clone(), "Remove", move || win.send(Command::RemoveProfile { profile: id }));
    row((row((field, save)).gap(space::XS).align_center().grow(1.0).min_width(0.0), activity, remove)).gap(space::S).align_center().padding_xy(space::XS, 0.0)
}

/// Plasma's activities, `(id, name)`, through its activity manager on the session bus (asked with
/// systemd's `busctl`, so no Qt is needed); none without it.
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

impl<V: View, F: FnOnce(&mut Cx) -> V> View for WithCx<F> {
    fn build(self, cx: &mut Cx) -> NodeId {
        (self.0)(cx).build(cx)
    }
}
