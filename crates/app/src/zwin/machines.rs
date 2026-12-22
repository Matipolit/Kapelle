//! Settings → Computers: this computer's service (keep running without a window, lingering),
//! who is let in and how this computer is reached, the paired phones and computers with what each
//! may do, pairing, and the machines reached over ssh (add, edit, test, remove, reconnect). Then
//! adding a project on another machine by walking its folders, and in the chat the open thread's
//! jobs on its machine, with a line while that machine is away.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kapelle_core::config::Allows;
use kapelle_core::model::{Id, PcJob, Ts};
use kapelle_core::protocol::{Command, MachineView, PairedView, RemoteAccessView, UNKNOWN_MACHINE_PROBLEM};
use kapelle_core::secrets::Secret;
use zax::components::describe;
use zax::reactive::{effect, signal, untrack};
use zax::taffy::LengthPercentageAuto;
use zax::{for_each, AnyView, Color, Cx, Icon, Key, KeyEvent, Mods, NodeId, Signal, Tone, View, ViewExt, banner, button, column, elapsed, icon, icon_button, item, radius, rich, row, scroll, separator, space, span, spinner, switch, text, text_input, toggle};

use super::parts::{MORE, compact_input, hairline_panel, nothing, page_head, section_overline, status_pill, tinted, typo, when};
use super::state::{Page, Shared};

/// How wide a page's content grows, logical pixels.
const WIDTH: f32 = 720.0;

pub fn page(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    page_frame(column((page_head(win.clone(), || "Computers".to_string()), computers(win)))).background(theme.canvas)
}

/// Settings → Computers: three clean sections — This computer, Paired devices (with inline Pair
/// & Link actions), and SSH hosts (with inline Add action).
pub fn computers(win: Shared) -> impl View + use<> {
    let access = win.shown.remote_access;
    let problem = win.shown.problem;
    let refused = move || access.with(|access| access.as_ref().and_then(|access| access.problem.clone()).unwrap_or_default());
    let body = column((
        banner(move || problem.get()).tone(Tone::Negative).shown(move || !problem.get().is_empty()),
        banner(refused).tone(Tone::Negative).shown(move || !refused().is_empty()),
        this_computer_section(win.clone()),
        paired_section(win.clone()),
        ssh_section(win.clone()),
    ))
    .gap(space::L);
    page_body(body)
}

// ---- Section 1: This computer

/// Background service + Remote access + collapsible Network & relay inside one hairline panel.
fn this_computer_section(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let access = win.shown.remote_access;
    let keep = move || access.with(|access| access.as_ref().map(|access| access.keep_running.clone()).unwrap_or_default());
    let keep_on = {
        let win = win.clone();
        synced(move || keep().on, move |on| win.send(Command::SetKeepRunning { on }))
    };
    let onto_service = win.shown.onto_service;
    let counts = win.shown.counts;
    let negative = theme.negative;

    let service_row = {
        let win = win.clone();
        when(move || keep().offered, move || {
            let linger = {
                let win = win.clone();
                when(move || keep().on && !keep().lingering, move || {
                    let win = win.clone();
                    inline_notice("Lingering is off — stops on logout.", button("Turn on").small().on_click(move || win.send(Command::EnableLinger)))
                })
            };
            let restart = {
                let win = win.clone();
                when(move || keep().on && !onto_service.get(), move || {
                    let win = win.clone();
                    let now = button("Restart now")
                        .small()
                        .on_click(move || {
                            // As the Qt window's `restart_onto_service`: the threads go on, with
                            // their secrets.
                            if let Some(service) = win.commands.borrow_mut().take() {
                                service.restart();
                            }
                            crate::shared::start::start_again();
                            win.window.quit();
                        })
                        .visible(move || counts.get().0 == 0);
                    inline_notice("Applies from the next start of Kapelle.", now)
                })
            };
            let stop = {
                let win = win.clone();
                when(move || !keep().on && keep().windowless, move || {
                    let win = win.clone();
                    let now = button("Stop now").small().on_click(move || {
                        win.send(Command::StopService { restart: false, when_idle: false });
                        win.window.quit();
                    });
                    inline_notice("Background service keeps running until stopped.", now)
                })
            };
            let problem = move || keep().problem.unwrap_or_default();
            column((
                column((
                    line(said("Background service", "Keep agents and remote access running without a window"), toggle(keep_on)),
                    linger,
                    restart,
                    stop,
                    when(move || !problem().is_empty(), move || text(problem).size(typo::META.size).color(negative)),
                ))
                .gap(space::S)
                .padding_xy(space::M, space::S),
                separator(),
            ))
        })
    };

    let kept = move |pick: fn(&RemoteAccessView) -> Option<String>| access.with(|access| access.as_ref().and_then(pick).unwrap_or_default());
    let listen = follow(move || kept(|access| access.listen.clone()));
    let relay = follow(move || kept(|access| access.relay.clone()));
    let enabled_now = move || access.with(|access| access.as_ref().is_some_and(|access| access.enabled));
    let save: Rc<dyn Fn(bool)> = {
        let win = win.clone();
        Rc::new(move |enabled| win.send(Command::SetRemoteAccess { enabled, listen: given(&listen.get_untracked()), relay: given(&relay.get_untracked()) }))
    };
    let enabled = {
        let save = save.clone();
        synced(enabled_now, move |on| save(on))
    };

    let remote_row = column((line(said("Remote access", "Allow paired phones and computers to connect"), toggle(enabled)),)).padding_xy(space::M, space::S);

    let reach_open = signal(false);
    let reach_summary = move || {
        let parts: Vec<String> = [kept(|access| access.listen.clone()), kept(|access| access.relay.clone())]
            .into_iter()
            .zip(["direct ", "relay "])
            .filter(|(value, _)| !value.is_empty())
            .map(|(value, how)| format!("{how}{value}"))
            .collect();
        if parts.is_empty() { "Not configured".to_string() } else { parts.join(" · ") }
    };
    let relay_badge = {
        let theme = theme.clone();
        switch(
            move || {
                let relay_set = !kept(|access| access.relay.clone()).is_empty();
                if !relay_set || !enabled_now() {
                    return None;
                }
                Some((access.with(|access| access.as_ref().and_then(|access| access.relay_up)), kept(|access| access.relay_reason.clone())))
            },
            move |state| match state {
                None => nothing(),
                Some((Some(true), _)) => AnyView::new(status_pill("RELAY OK", theme.positive, 0.16)),
                Some((Some(false), reason)) => AnyView::new(status_pill("RELAY ERR", theme.negative, 0.16).tooltip(reason)),
                Some((None, _)) => AnyView::new(status_pill("CONNECTING", theme.warning, 0.16)),
            },
        )
    };
    let chevron = icon(Icon::ChevronRight).size(13.0).color(theme.text_faint).rotation(move || if reach_open.get() { 90.0f32 } else { 0.0f32 });
    let reach_hovered = signal(false);
    let reach_head = tinted(
        &theme,
        row((
            column((
                row((text("Network & relay").size(typo::UI.size), relay_badge)).gap(space::S).align_center(),
                rich(move || vec![span(reach_summary()).mono()]).size(typo::META).color(theme.text_dim).elide(),
            ))
            .gap(2.0)
            .grow(1.0)
            .min_width(0.0),
            chevron,
        ))
        .gap(space::S)
        .align_center()
        .padding_xy(space::M, space::S)
        .cursor(zax::CursorShape::Pointer)
        .on_click(move || reach_open.update(|open| *open = !*open)),
        || false,
        reach_hovered,
    )
    .radius(0.0);

    let changed = move || listen.with(|now| *now != kept(|access| access.listen.clone())) || relay.with(|now| *now != kept(|access| access.relay.clone()));
    let reach_fields = {
        let save = save.clone();
        let win = win.clone();
        let theme = theme.clone();
        when(move || reach_open.get(), move || {
            let enter = {
                let save = save.clone();
                move || {
                    if changed() {
                        save(enabled.get_untracked());
                    }
                }
            };
            let (enter2, left, left2) = (enter.clone(), enter.clone(), enter.clone());
            let password = relay_password(win.clone(), relay);
            let key = move || kept(|access| access.key.clone());
            let relay_err = move || {
                if access.with(|access| access.as_ref().and_then(|access| access.relay_up)) == Some(false) {
                    kept(|access| access.relay_reason.clone())
                } else {
                    String::new()
                }
            };
            column((
                separator(),
                column((
                    row((
                        field("Direct listen", compact_field(text_input().value(listen).placeholder("0.0.0.0:47100").on_blur(move || left()).on_key(on_enter(enter)), &theme)).grow(1.0).min_width(0.0),
                        field("Relay", compact_field(text_input().value(relay).placeholder("relay.example.org:47101").on_blur(move || left2()).on_key(on_enter(enter2)), &theme)).grow(1.0).min_width(0.0),
                    ))
                    .gap(space::S),
                    password,
                    when(move || !relay_err().is_empty(), move || text(relay_err).size(typo::META.size).color(theme.negative)),
                    when(move || !key().is_empty(), move || {
                        column((
                            text("Public key").dim().size(typo::META.size),
                            rich(move || vec![span(key()).mono().break_anywhere()]).size(typo::META).color(theme.text_dim).selectable(),
                        ))
                        .gap(2.0)
                    }),
                ))
                .gap(space::S)
                .padding_xy(space::M, space::M)
                .background(theme.sunken),
            ))
        })
    };

    column((
        section_overline("THIS COMPUTER").padding_xy(2.0, 0.0),
        hairline_panel((service_row, remote_row, separator(), reach_head, reach_fields)),
    ))
    .gap(space::S)
}

/// The relay's password: never shown, as the service never says it; Enter keeps what is typed.
fn relay_password(win: Shared, relay: Signal<String>) -> impl View + use<> {
    let theme = super::theme_now();
    let access = win.shown.remote_access;
    let set = move || access.with(|access| access.as_ref().is_some_and(|access| access.relay_password_set));
    when(move || !relay.get().trim().is_empty(), move || {
        let typed = signal(String::new());
        let keep = {
            let win = win.clone();
            move || {
                let password = typed.get_untracked();
                if !password.is_empty() {
                    win.send(Command::SetRelayPassword { password: Some(Secret(password)) });
                    typed.set(String::new());
                }
            }
        };
        let forget = {
            let win = win.clone();
            when(set, move || {
                let win = win.clone();
                button("Forget").small().ghost().on_click(move || win.send(Command::SetRelayPassword { password: None }))
            })
        };
        let input = compact_field(
            text_input()
                .password()
                .value(typed)
                .placeholder(move || if set() { "Saved · type new password to change" } else { "Optional relay password" })
                .on_blur({
                    let keep = keep.clone();
                    move || keep()
                })
                .on_key(on_enter(keep)),
            &theme,
        );
        field("Relay password", row((input, forget)).gap(space::S).align_center())
    })
}

// ---- Section 2: Paired devices (with inline Pair & Add-by-link actions in the section header)

fn paired_section(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let access = win.shown.remote_access;
    let enabled = move || access.with(|access| access.as_ref().is_some_and(|access| access.enabled));
    let pairing = move || access.with(|access| access.as_ref().and_then(|access| access.pairing.clone()));
    let pair_open = signal(false);
    let link_open = signal(false);

    let pair_btn = button("Pair device")
        .small()
        .ghost()
        .icon(Icon::Plus)
        .enabled(enabled)
        .on_click(move || {
            link_open.set(false);
            pair_open.update(|o| *o = !*o);
        })
        .tooltip(move || if enabled() { "Generate a one-time QR & pairing link" } else { "Enable Remote access first" });
    let link_btn = button("Add by link")
        .small()
        .ghost()
        .icon(Icon::Globe)
        .on_click(move || {
            pair_open.set(false);
            link_open.update(|o| *o = !*o);
        })
        .tooltip("Connect to another Kapelle using its pairing link");

    let head = row((section_overline("PAIRED DEVICES").padding_xy(2.0, 0.0), column(()).grow(1.0), pair_btn, link_btn)).gap(space::XS).align_center();

    // Inline Pair drawer (preset switches → QR + link).
    let (steer, files, projects) = (signal(true), signal(false), signal(true));
    let pair_drawer = {
        let win = win.clone();
        switch(move || (pairing().map(|p| (p.link, p.until)), pair_open.get()), move |(shown, open)| {
            if let Some((link, until)) = shown {
                return AnyView::new(hairline_panel((pairing_link(win.clone(), link, until),)));
            }
            if !open {
                return nothing();
            }
            let win = win.clone();
            let show = button("Show QR & link").small().primary().on_click(move || {
                let may = Allows { steer: steer.get_untracked(), files: files.get_untracked(), projects: projects.get_untracked() };
                win.send(Command::PairDevice { may: Some(may) });
                pair_open.set(false);
            });
            AnyView::new(hairline_panel((
                column((
                    row((section_overline("NEW DEVICE PERMISSIONS"), column(()).grow(1.0), text("Can be changed later").dim().size(typo::META.size))).align_center(),
                    line(text("See & steer threads").size(typo::UI.size), toggle(steer)),
                    line(text("Use files & run commands").size(typo::UI.size), toggle(files)),
                    line(text("Add projects").size(typo::UI.size), toggle(projects)),
                    row((column(()).grow(1.0), button("Cancel").small().ghost().on_click(move || pair_open.set(false)), show)).gap(space::S).align_center(),
                ))
                .gap(space::S)
                .padding(space::M),
            )))
        })
    };

    // Inline Add-by-link bar.
    let link_val = signal(String::new());
    let with_host = move || access.with(|access| access.as_ref().is_some_and(|access| access.pairing_with_host));
    let outcome = move || access.with(|access| access.as_ref().and_then(|access| access.paired_with_host.clone()).unwrap_or_default());
    {
        let last = Rc::new(RefCell::new(untrack(outcome)));
        effect(move || {
            let now = outcome();
            if *last.borrow() != now {
                if now.starts_with("Paired") {
                    untrack(|| {
                        link_val.set(String::new());
                        link_open.set(false);
                    });
                }
                *last.borrow_mut() = now;
            }
        });
    }
    let link_drawer = {
        let win = win.clone();
        let theme = theme.clone();
        when(move || link_open.get() || !outcome().is_empty(), move || {
            let add = {
                let win = win.clone();
                move || {
                    let given = link_val.get_untracked().trim().to_string();
                    if !given.is_empty() && !untrack(with_host) {
                        win.send(Command::PairWithHost { link: given });
                    }
                }
            };
            let add2 = add.clone();
            let input = compact_field(text_input().value(link_val).placeholder("kapelle://pair?…").autofocus(true).on_key(on_enter(add)), &theme);
            hairline_panel((
                column((
                    row((
                        input,
                        button(move || if with_host() { "Pairing…" } else { "Connect" })
                            .small()
                            .primary()
                            .enabled(move || !link_val.get().trim().is_empty() && !with_host())
                            .on_click(move || add2()),
                        icon_button(Icon::X).small().on_click(move || link_open.set(false)).tooltip("Close"),
                    ))
                    .gap(space::S)
                    .align_center(),
                    when(move || !outcome().is_empty(), move || text(outcome).dim().size(typo::META.size)),
                ))
                .gap(space::XS)
                .padding(space::M),
            ))
        })
    };

    let keys = move || access.with(|access| access.as_ref().map(|access| access.paired.iter().map(|paired| paired.key.clone()).collect::<Vec<_>>()).unwrap_or_default());
    let list = switch(keys, move |keys| {
        if keys.is_empty() {
            return AnyView::new(hairline_panel((
                row((text("No phones or computers paired yet.").dim().size(typo::UI.size),)).padding_xy(space::M, space::M),
            )));
        }
        let mut rows: Vec<AnyView> = Vec::new();
        for (i, key) in keys.into_iter().enumerate() {
            if i > 0 {
                rows.push(AnyView::new(separator()));
            }
            rows.push(AnyView::new(paired_row(win.clone(), key)));
        }
        AnyView::new(hairline_panel(rows))
    });

    column((head, pair_drawer, link_drawer, list)).gap(space::S)
}

/// One paired device: compact 2-line summary with at-a-glance permission chips and a 1-click
/// expandable permission rail.
fn paired_row(win: Shared, key: String) -> impl View + use<> {
    let theme = super::theme_now();
    let access = win.shown.remote_access;
    let machines = win.shown.machines;
    let get: Rc<dyn Fn() -> Option<PairedView>> = {
        let key = key.clone();
        Rc::new(move || access.with(|access| access.as_ref().and_then(|access| access.paired.iter().find(|paired| paired.key == key).cloned())))
    };
    let field_of = {
        let get = get.clone();
        move |pick: fn(&PairedView) -> String| get().as_ref().map(pick).unwrap_or_default()
    };
    let name = {
        let field_of = field_of.clone();
        move || field_of(|paired| paired.name.clone())
    };
    let host = {
        let get = get.clone();
        move || get().is_some_and(|paired| paired.host)
    };
    let connected = {
        let get = get.clone();
        move || get().is_some_and(|paired| paired.connected > 0)
    };
    let (positive, faint, warning) = (theme.positive, theme.text_faint, theme.warning);
    let dot = dot(move || if connected() { positive } else { faint });

    let meta = {
        let get = get.clone();
        move || get().map(|paired| detail(&paired)).unwrap_or_default()
    };
    let host_problem = {
        let get = get.clone();
        move || {
            let Some(paired) = get() else { return String::new() };
            if !paired.host {
                return String::new();
            }
            match (&paired.said, paired.allows) {
                (Some(said), _) => said.clone(),
                (None, None) => "Connecting…".into(),
                (None, Some(allows)) if lets(allows).is_empty() => "No permissions granted there yet".into(),
                (None, Some(allows)) => format!("Allows: {}", lets(allows)),
            }
        }
    };
    let is_error = {
        let get = get.clone();
        move || get().is_some_and(|paired| paired.host && paired.said.is_some())
    };

    let may: Rc<dyn Fn() -> Allows> = {
        let get = get.clone();
        Rc::new(move || get().map(|paired| paired.may).unwrap_or_default())
    };
    let expanded = signal(false);

    // Compact permission chips visible at a glance without expanding the row.
    let perm_chips = {
        let may = may.clone();
        let theme = theme.clone();
        let [tr, tg, tb, _] = theme.text;
        let chip_col: Color = [tr, tg, tb, 0.72];
        switch(move || may(), move |allows| {
            let mut pills: Vec<AnyView> = Vec::new();
            if allows.steer {
                pills.push(AnyView::new(status_pill("STEER", chip_col, 0.08)));
            }
            if allows.files {
                pills.push(AnyView::new(status_pill("FILES", chip_col, 0.08)));
            }
            if allows.projects {
                pills.push(AnyView::new(status_pill("PROJECTS", chip_col, 0.08)));
            }
            if pills.is_empty() {
                pills.push(AnyView::new(status_pill("NO ACCESS", theme.text_faint, 0.06)));
            }
            AnyView::new(row(pills).gap(space::XS).align_center())
        })
    };

    let has_host_problem = host_problem.clone();
    let words = column((
        row((
            rich({
                let name = name.clone();
                move || vec![span(name()).weight(600)]
            })
            .size(typo::UI)
            .elide()
            .grow(1.0)
            .min_width(0.0),
        ))
        .align_center(),
        text(meta).size(typo::META.size).color(theme.text_dim).elide(),
        when(move || !has_host_problem().is_empty(), move || {
            let host_problem = host_problem.clone();
            let is_error = is_error.clone();
            text(host_problem).size(typo::META.size).color(move || if is_error() { warning } else { theme.text_dim }).elide()
        }),
    ))
    .gap(2.0)
    .grow(1.0)
    .min_width(0.0);

    let open = {
        let win = win.clone();
        let name = name.clone();
        when(host.clone(), move || {
            let (win, name) = (win.clone(), name.clone());
            button("Open").small().on_click(move || open_remote_host(&win, &name()))
        })
    };
    let chevron = icon(Icon::ChevronRight).size(13.0).color(theme.text_faint).rotation(move || if expanded.get() { 90.0f32 } else { 0.0f32 });
    let toggle_perms = {
        let hovered = signal(false);
        let hover = theme.hover;
        row((perm_chips, chevron))
            .gap(space::XS)
            .align_center()
            .padding_xy(6.0, space::XS)
            .radius(theme.radii.small)
            .background(move || if hovered.get() { hover } else { [0.0; 4] })
            .hovered(hovered)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || expanded.update(|o| *o = !*o))
            .tooltip("Edit permissions")
    };
    let remove = {
        let (win, get, name) = (win.clone(), get.clone(), name.clone());
        icon_button(Icon::Trash)
            .small()
            .on_click(move || {
                let (doer, get) = (win.clone(), get.clone());
                win.ask(super::dialogs::Ask::new(format!("Remove \u{201c}{}\u{201d}?", name()), "It can't connect or be opened from here until paired again. Nothing on it is deleted.", "Remove", move || {
                    let Some(paired) = get() else { return };
                    if paired.host {
                        doer.send(Command::RemoveRemoteHost { name: paired.name.clone() });
                    }
                    doer.send(Command::RemoveDevice { key: paired.key });
                }));
            })
            .tooltip("Remove device")
    };

    let head = row((column((dot,)).padding_xy(0.0, 6.0), words, toggle_perms, open, remove))
        .gap(space::S)
        .align_center()
        .padding_xy(space::M, space::S);

    // Expandable permissions rail + optional SSH twin.
    let drawer = {
        let (win, key, may, field_of, theme) = (win.clone(), key.clone(), may.clone(), field_of.clone(), theme.clone());
        when(move || expanded.get(), move || {
            let allow = |title: &'static str, about: &'static str, pick: fn(&mut Allows) -> &mut bool| {
                let (win, key) = (win.clone(), key.clone());
                let (may, may2) = (may.clone(), may.clone());
                let on = synced(move || *pick(&mut may()), move |on| {
                    let mut now = may2();
                    *pick(&mut now) = on;
                    win.send(Command::SetAllows { key: key.clone(), may: now });
                });
                line(said(title, about), toggle(on))
            };
            let steer = allow("See & steer threads", "Send, answer, stop and read project files", |a| &mut a.steer);
            let files = allow("Use files & run commands", "For remote agents working on this computer", |a| &mut a.files);
            let projects = allow("Add projects", "Browse folders and add/rename/remove projects here", |a| &mut a.projects);

            let twin = field_of(|paired| paired.machine.clone().unwrap_or_default());
            let twin_view: AnyView = if twin.is_empty() {
                nothing()
            } else {
                let has_ssh = machines.with_untracked(|all| all.iter().find(|m| m.name == twin).is_some_and(|m| !m.ssh.is_empty()));
                let note = if has_ssh { format!("Also linked via SSH as {twin} (see SSH hosts below).") } else { format!("Holds remote project folders as {twin}.") };
                AnyView::new(text(note).dim().size(typo::META.size))
            };

            let [tr, tg, tb, _] = theme.text;
            let rail = column(()).width(1.0).background([tr, tg, tb, 0.14]).layout(|s| {
                use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
                s.position = Position::Absolute;
                s.inset = Rect { left: L::length(0.0), right: L::auto(), top: L::length(2.0), bottom: L::length(2.0) };
            });
            let inner = row((
                rail,
                column((
                    steer,
                    files,
                    projects,
                    twin_view,
                    text("Note: Full access threads can run any command via their agent.").dim().size(typo::META.size),
                ))
                .gap(space::S)
                .grow(1.0)
                .min_width(0.0)
                .layout(|s| s.padding.left = zax::taffy::LengthPercentage::length(space::M)),
            ));
            column((separator(), column((inner,)).padding_xy(space::M, space::M).background(theme.sunken)))
        })
    };

    column((head, drawer))
}

/// What a paired row's switches let, in words.
fn lets(allows: Allows) -> String {
    let mut parts = Vec::new();
    if allows.steer {
        parts.push("steer");
    }
    if allows.files {
        parts.push("files");
    }
    if allows.projects {
        parts.push("projects");
    }
    parts.join(" · ")
}

/// A paired row's second line: what it is, whether it is connected and how, since when it is paired.
fn detail(paired: &PairedView) -> String {
    let mut parts = vec![if paired.computer { "computer".to_string() } else { "phone".to_string() }];
    if paired.connected > 0 {
        parts.push("connected".into());
    }
    if !paired.direct.is_empty() || paired.relay.is_some() {
        parts.push(if paired.direct.is_empty() { "relay".into() } else { "direct".into() });
    }
    if paired.paired > 0 {
        parts.push(super::parts::short_date(paired.paired));
    }
    parts.join(" · ")
}

/// Opens a window onto the other Kapelle named `name`, as another process.
fn open_remote_host(win: &Shared, name: &str) {
    let program = std::env::current_exe().unwrap_or_else(|_| "kapelle".into());
    let data = crate::shared::start::DATA_NAME.get().cloned().unwrap_or_else(|| "default".into());
    let started = std::process::Command::new(program).args(["--data", &data, "--remote", name]).stdin(std::process::Stdio::null()).spawn();
    match started {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(err) => win.set_problem(format!("Couldn't open a window on {name}: {err}")),
    }
}

/// The pairing link in force: QR code alongside link, countdown, Copy and Cancel.
fn pairing_link(win: Shared, link: String, until: i64) -> impl View + use<> {
    let theme = super::theme_now();
    let left = signal(seconds_left(until));
    let _ = zax::reactive::interval(Duration::from_secs(1), move || left.set(seconds_left(until)));
    let timer = move || {
        let left = left.get();
        format!("Expires in {}:{:02}", left / 60, left % 60)
    };
    let copied = link.clone();
    row((
        qr_code(&link),
        column((
            row((section_overline("SCAN OR PASTE LINK"), column(()).grow(1.0), rich(move || vec![span(timer()).weight(600)]).size(typo::META).color(theme.warning))).align_center(),
            text("Android: Add host · Desktop: Settings → Computers → Add by link").dim().size(typo::META.size),
            rich(vec![span(link).mono().break_anywhere()]).size(typo::META).color(theme.text_dim).selectable(),
            row((CopyButton(move || copied.clone()), button("Cancel").small().ghost().on_click(move || win.send(Command::CancelPairing)))).gap(space::S),
        ))
        .gap(space::S)
        .grow(1.0)
        .min_width(0.0),
    ))
    .gap(space::M)
    .align_start()
    .padding(space::M)
}

fn seconds_left(until: i64) -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
    (until - now).max(0)
}

/// `text` as a QR code, drawn as its dark runs on white.
fn qr_code(text: &str) -> AnyView {
    const MODULE: f32 = 3.0;
    let Ok(code) = qrcode::QrCode::new(text.as_bytes()) else { return nothing() };
    let width = code.width();
    let colors = code.to_colors();
    let dark = |x: usize, y: usize| colors[y * width + x] == qrcode::Color::Dark;
    let ink: Color = [0.0, 0.0, 0.0, 1.0];
    let rows: Vec<AnyView> = (0..width)
        .map(|y| {
            let mut runs: Vec<AnyView> = Vec::new();
            let mut x = 0;
            while x < width {
                let on = dark(x, y);
                let start = x;
                while x < width && dark(x, y) == on {
                    x += 1;
                }
                let run = column(()).size((x - start) as f32 * MODULE, MODULE);
                runs.push(if on { AnyView::new(run.background(ink)) } else { AnyView::new(run) });
            }
            AnyView::new(row(runs))
        })
        .collect();
    AnyView::new(column(rows).padding(3.0 * MODULE).background([1.0, 1.0, 1.0, 1.0]).radius(radius::SMALL))
}

/// A button that puts what `text` gives on the clipboard.
struct CopyButton<F>(F);

impl<F: Fn() -> String + 'static> View for CopyButton<F> {
    fn build(self, cx: &mut Cx) -> NodeId {
        let clipboard = cx.clipboard();
        let text = self.0;
        button("Copy link").small().icon(Icon::Copy).on_click(move || clipboard.copy(text())).build(cx)
    }
}

// ---- Section 3: SSH hosts (with inline + Add SSH action in header)

fn ssh_section(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let machines = win.shown.machines;
    let add_open = signal(false);
    let head = row((
        section_overline("SSH HOSTS").padding_xy(2.0, 0.0),
        column(()).grow(1.0),
        button("Add SSH").small().ghost().icon(Icon::Plus).on_click(move || add_open.update(|o| *o = !*o)),
    ))
    .gap(space::XS)
    .align_center();

    let (name, ssh, data) = (signal(String::new()), signal(String::new()), signal(String::new()));
    let close = move || {
        add_open.set(false);
        name.set(String::new());
        ssh.set(String::new());
        data.set(String::new());
    };
    let adding: Rc<RefCell<String>> = Rc::default();
    {
        let adding = adding.clone();
        effect(move || {
            let there = machines.with(|all| all.iter().any(|machine| !adding.borrow().is_empty() && machine.name == *adding.borrow()));
            if there {
                adding.borrow_mut().clear();
                untrack(close);
            }
        });
    }
    let add_form = {
        let win = win.clone();
        let theme = theme.clone();
        when(move || add_open.get(), move || {
            let add: Rc<dyn Fn()> = {
                let (win, adding) = (win.clone(), adding.clone());
                Rc::new(move || {
                    let (new_name, new_ssh) = (name.get_untracked().trim().to_string(), ssh.get_untracked().trim().to_string());
                    if new_name.is_empty() || new_ssh.is_empty() {
                        return;
                    }
                    *adding.borrow_mut() = new_name.clone();
                    win.send(Command::AddMachine { name: new_name, ssh: new_ssh, data: given(&data.get_untracked()) });
                })
            };
            let enter = |add: &Rc<dyn Fn()>| {
                let add = add.clone();
                on_enter(move || add())
            };
            let click = add.clone();
            hairline_panel((
                column((
                    row((
                        field("Name", compact_field(text_input().value(name).placeholder("workstation").autofocus(true).on_key(enter(&add)), &theme)).grow(1.0).min_width(0.0),
                        field("SSH destination", compact_field(text_input().value(ssh).placeholder("me@pc.lan").on_key(enter(&add)), &theme)).grow(1.5).min_width(0.0),
                        field("Data", compact_field(text_input().value(data).placeholder("default").on_key(enter(&add)), &theme)).width(110.0),
                    ))
                    .gap(space::S),
                    row((
                        column(()).grow(1.0),
                        button("Cancel").small().ghost().on_click(close),
                        button("Add").small().primary().icon(Icon::Plus).enabled(move || !name.get().trim().is_empty() && !ssh.get().trim().is_empty()).on_click(move || click()),
                    ))
                    .gap(space::S)
                    .align_center(),
                ))
                .gap(space::S)
                .padding(space::M),
            ))
        })
    };

    let names = move || machines.with(|all| all.iter().map(|machine| machine.name.clone()).collect::<Vec<_>>());
    let list = switch(names, move |names| {
        if names.is_empty() {
            return AnyView::new(hairline_panel((
                row((text("No SSH hosts configured.").dim().size(typo::UI.size),)).padding_xy(space::M, space::M),
            )));
        }
        let mut rows: Vec<AnyView> = Vec::new();
        for (i, name) in names.into_iter().enumerate() {
            if i > 0 {
                rows.push(AnyView::new(separator()));
            }
            rows.push(AnyView::new(machine_row(win.clone(), name)));
        }
        AnyView::new(hairline_panel(rows))
    });

    column((head, add_form, list)).gap(space::S)
}

/// How Kapelle's link to a machine is.
#[derive(Clone, PartialEq)]
enum Link {
    Refused(String),
    None,
    Connected(Ts),
    Connecting,
    Lost(Ts, String),
}

fn link(machine: &MachineView) -> Link {
    let reason = machine.reason.clone().unwrap_or_default();
    match () {
        _ if machine.refused => Link::Refused(reason),
        _ if !machine.linked => Link::None,
        _ if machine.connected => Link::Connected(machine.since),
        _ if reason.is_empty() => Link::Connecting,
        _ => Link::Lost(machine.since, reason),
    }
}

/// The titles of the projects on `machine`.
fn projects_on(win: &Shared, machine: &MachineView) -> Vec<String> {
    if machine.id.is_some() && machine.id == win.this_computer() {
        return Vec::new();
    }
    win.projects().into_iter().filter(|project| Some(project.machine) == machine.id).map(|project| project.title).collect()
}

/// One SSH host row inside the unified SSH hosts hairline panel.
fn machine_row(win: Shared, name: String) -> impl View + use<> {
    let theme = super::theme_now();
    let machines = win.shown.machines;
    let tests = win.shown.tests;
    let negative = theme.negative;
    let get: Rc<dyn Fn() -> Option<MachineView>> = {
        let name = name.clone();
        Rc::new(move || machines.with(|all| all.iter().find(|machine| machine.name == name).cloned()))
    };
    let editing = signal(false);
    let head = {
        let (win, name, get) = (win.clone(), name.clone(), get.clone());
        switch(move || editing.get(), move |open| {
            if open {
                AnyView::new(machine_fields(win.clone(), get().unwrap_or_else(|| blank(&name)), editing))
            } else {
                AnyView::new(machine_head(win.clone(), name.clone(), get.clone(), editing))
            }
        })
    };
    let accept = {
        let (win, name, get) = (win.clone(), name.clone(), get.clone());
        when(move || get().is_some_and(|machine| machine.other_id_answered), move || {
            let (win, name) = (win.clone(), name.clone());
            let use_it = button("Use this computer").small().icon(Icon::Monitor).on_click(move || {
                let (doer, name) = (win.clone(), name.clone());
                let ask = super::dialogs::Ask::new(
                    format!("Use the computer that answers as \u{201c}{name}\u{201d} now?"),
                    "Its projects run on that computer from now on. Previously followed jobs stop.",
                    "Use this computer",
                    move || doer.send(Command::AcceptMachine { name: name.clone() }),
                )
                .harmless(Icon::Monitor);
                win.ask(ask);
            });
            column((separator(), inline_notice("Another computer answers there.", use_it).padding_xy(space::M, space::S)))
        })
    };
    let found = {
        let name = name.clone();
        move || tests.with(|tests| tests.get(&name).cloned().flatten())
    };
    let tested = switch(found, move |found| {
        let Some(found) = found else { return nothing() };
        let said = if found.problem.is_empty() {
            rich(vec![span(found.lines.join("\n")).mono()]).size(typo::META).selectable()
        } else {
            rich(vec![span(found.problem).mono()]).size(typo::META).color(negative)
        };
        AnyView::new(column((separator(), column((said,)).padding_xy(space::M, space::S).background(theme.sunken))))
    });
    column((head, accept, tested))
}

fn machine_head(win: Shared, name: String, get: Rc<dyn Fn() -> Option<MachineView>>, editing: Signal<bool>) -> impl View + use<> {
    let theme = super::theme_now();
    let tests = win.shown.tests;
    let state = {
        let get = get.clone();
        move || get().as_ref().map_or(Link::None, link)
    };
    let (positive, negative, warning, faint) = (theme.positive, theme.negative, theme.warning, theme.text_faint);
    let dot = {
        let state = state.clone();
        dot(move || match state() {
            Link::Connected(_) => positive,
            Link::Refused(_) | Link::Lost(..) => negative,
            Link::Connecting => warning,
            Link::None => faint,
        })
    };
    let address = {
        let (get, win) = (get.clone(), win.clone());
        move || {
            let Some(machine) = get() else { return String::new() };
            let mut parts = vec![if machine.ssh.is_empty() { "paired".to_string() } else { machine.ssh.clone() }];
            if let Some(data) = machine.data.as_ref().filter(|data| !data.is_empty()) {
                parts.push(format!("data:{data}"));
            }
            match projects_on(&win, &machine).len() {
                0 => {}
                1 => parts.push("1 project".into()),
                n => parts.push(format!("{n} projects")),
            }
            parts.join(" · ")
        }
    };
    let link_pill = switch(state.clone(), move |state| match state {
        Link::Connected(since) => AnyView::new(status_pill(format!("CONNECTED {}", super::chat::clock_time(since)), positive, 0.14)),
        Link::Connecting => AnyView::new(status_pill("CONNECTING", warning, 0.16)),
        Link::Refused(reason) => AnyView::new(status_pill("REFUSED", negative, 0.16).tooltip(reason)),
        Link::Lost(_, reason) => AnyView::new(status_pill("DISCONNECTED", negative, 0.16).tooltip(reason)),
        Link::None => AnyView::new(status_pill("IDLE", faint, 0.10)),
    });
    let err_line = switch(state.clone(), move |state| match state {
        Link::Refused(reason) | Link::Lost(_, reason) if !reason.is_empty() => AnyView::new(text(reason).size(typo::META.size).color(negative).elide()),
        _ => nothing(),
    });
    let jobs: Rc<dyn Fn() -> u32> = {
        let get = get.clone();
        Rc::new(move || get().map_or(0, |machine| machine.jobs_running))
    };
    let lingering = {
        let get = get.clone();
        move || get().is_some_and(|machine| machine.lingering == Some(false))
    };
    let any_jobs = jobs.clone();
    let words = column((
        row((rich(vec![span(name.clone()).weight(600)]).size(typo::UI).elide(), link_pill)).gap(space::S).align_center(),
        rich(move || vec![span(address()).mono()]).size(typo::OVERLINE).color(theme.text_dim).elide(),
        err_line,
        when(move || any_jobs() > 0, move || {
            let jobs = jobs.clone();
            text(move || jobs_said(jobs())).dim().size(typo::META.size)
        }),
        when(lingering, move || text("Lingering off — stops on logout").color(warning).size(typo::META.size)),
    ))
    .gap(2.0)
    .grow(1.0)
    .min_width(0.0);

    let away = move || matches!(state(), Link::Refused(_) | Link::Lost(..) | Link::Connecting);
    let reconnect = {
        let (win, name) = (win.clone(), name.clone());
        when(away, move || {
            let (win, name) = (win.clone(), name.clone());
            button("Reconnect").small().on_click(move || win.send(Command::ReconnectMachine { name: name.clone() }))
        })
    };
    let testing = {
        let name = name.clone();
        move || tests.with(|tests| matches!(tests.get(&name), Some(None)))
    };
    let test = {
        let (win, name) = (win.clone(), name.clone());
        let testing2 = testing.clone();
        button(move || if testing() { "Testing…" } else { "Test" }).small().ghost().enabled(move || !testing2()).on_click(move || win.test_machine(name.clone()))
    };
    let menu_open = signal(false);
    let removing = signal(false);
    let more = {
        let (listing, get) = (win.clone(), get.clone());
        let items = move || {
            let used = get().map(|machine| projects_on(&listing, &machine)).unwrap_or_default();
            let remove = if used.is_empty() { "Remove".to_string() } else { format!("Remove (used by {})", used.join(", ")) };
            vec![
                item("Edit").icon(Icon::FilePen).on_select(move || editing.set(true)),
                item(remove).icon(Icon::Trash).enabled(used.is_empty()).on_select(move || removing.set(true)),
            ]
        };
        let anchor = icon_button(MORE).small().on_click(move || menu_open.set(true)).tooltip("More").menu(menu_open, items);
        let (win, name) = (win.clone(), name.clone());
        effect(move || {
            if removing.get() {
                untrack(|| {
                    removing.set(false);
                    let (doer, name) = (win.clone(), name.clone());
                    win.ask(super::dialogs::Ask::new(format!("Remove SSH host \u{201c}{name}\u{201d}?"), "Kapelle stops reaching it. Nothing on it is deleted.", "Remove", move || doer.send(Command::RemoveMachine { name: name.clone() })));
                });
            }
        });
        anchor
    };
    row((column((dot,)).padding_xy(0.0, 6.0), words, reconnect, test, more))
        .gap(space::S)
        .align_center()
        .padding_xy(space::M, space::S)
}

fn blank(name: &str) -> MachineView {
    MachineView {
        name: name.to_string(),
        id: None,
        connected: false,
        since: 0,
        reason: None,
        jobs_running: 0,
        ssh: String::new(),
        data: None,
        linked: false,
        refused: false,
        lingering: None,
        calls_running: 0,
        other_id_answered: false,
        show_me: String::new(),
    }
}

fn machine_fields(win: Shared, machine: MachineView, editing: Signal<bool>) -> impl View + use<> {
    let theme = super::theme_now();
    let name = signal(machine.name.clone());
    let ssh = signal(machine.ssh.clone());
    let data = signal(machine.data.clone().unwrap_or_default());
    let save = Rc::new(move || {
        let (new_name, new_ssh, new_data) = (name.get_untracked().trim().to_string(), ssh.get_untracked().trim().to_string(), data.get_untracked().trim().to_string());
        if new_name.is_empty() || new_ssh.is_empty() {
            return;
        }
        if new_name != machine.name || new_ssh != machine.ssh || new_data != machine.data.clone().unwrap_or_default() {
            win.send(Command::EditMachine { name: machine.name.clone(), new_name, ssh: new_ssh, data: given(&new_data) });
        }
        editing.set(false);
    });
    let enter = |save: &Rc<dyn Fn()>| {
        let save = save.clone();
        on_enter(move || save())
    };
    let save: Rc<dyn Fn()> = save;
    let click = save.clone();
    column((
        row((
            field("Name", compact_field(text_input().value(name).autofocus(true).on_key(enter(&save)), &theme)).grow(1.0).min_width(0.0),
            field("SSH destination", compact_field(text_input().value(ssh).on_key(enter(&save)), &theme)).grow(1.5).min_width(0.0),
            field("Data", compact_field(text_input().value(data).placeholder("default").on_key(enter(&save)), &theme)).width(110.0),
        ))
        .gap(space::S),
        row((
            column(()).grow(1.0),
            button("Cancel").small().ghost().on_click(move || editing.set(false)),
            button("Save").small().primary().enabled(move || !name.get().trim().is_empty() && !ssh.get().trim().is_empty()).on_click(move || click()),
        ))
        .gap(space::S)
        .align_center(),
    ))
    .gap(space::S)
    .padding(space::M)
    .background(theme.sunken)
}

// ---- A project on another machine

/// Adding a project on `machine`: its folders from home on (or from where this page was last),
/// a path can be typed, a folder opens on a click, and "Add this folder" adds the one shown.
pub fn remote_folder(win: Shared, machine: String) -> impl View + use<> {
    let theme = super::theme_now();
    let folders = win.shown.folders;
    let ours = {
        let machine = machine.clone();
        move || folders.with(|shown| shown.machine == machine)
    };
    // What the path field says; something was typed into it since the last asking.
    let path = signal(String::new());
    let typing = signal(false);
    let list: Rc<dyn Fn(String)> = {
        let (win, machine) = (win.clone(), machine.clone());
        Rc::new(move |at: String| {
            typing.set(false);
            win.list_folders(machine.clone(), at);
        })
    };
    let start = folders.with_untracked(|shown| if shown.machine == machine && shown.problem.is_empty() { shown.path.clone() } else { String::new() });
    list(start);
    // Each answer: its path as the machine has it, to go on from, unless something else is typed.
    {
        let ours = ours.clone();
        effect(move || {
            let (mine, waiting, at) = folders.with(|shown| (ours(), shown.waiting, shown.path.clone()));
            if mine && !waiting && !at.is_empty() && !untrack(|| typing.get()) {
                untrack(|| path.set(at));
            }
        });
    }
    effect(move || {
        let typed = path.get();
        untrack(|| {
            if folders.with(|shown| shown.path != typed) {
                typing.set(true);
            }
        });
    });
    let waiting = {
        let ours = ours.clone();
        move || ours() && folders.with(|shown| shown.waiting)
    };
    // The folder shown, as the machine names it; empty while asked and when it couldn't be listed.
    let shown_path = {
        let ours = ours.clone();
        move || if ours() { folders.with(|shown| if shown.waiting || !shown.problem.is_empty() { String::new() } else { shown.path.clone() }) } else { String::new() }
    };
    let problem = {
        let ours = ours.clone();
        move || if ours() { folders.with(|shown| shown.problem.clone()) } else { String::new() }
    };

    let typed = move || path.get().trim().to_string();
    let go = {
        let list = list.clone();
        on_enter(move || list(path.get_untracked().trim().to_string()))
    };
    let home = {
        let list = list.clone();
        button("Home").small().ghost().on_click(move || list(String::new()))
    };
    let up = {
        let list = list.clone();
        button("Up").small().ghost().enabled(move || parent_folder(&typed()) != typed()).on_click(move || list(parent_folder(&path.get_untracked().trim().to_string())))
    };
    let field = text_input().value(path).placeholder(format!("A folder on {machine}: /home/me/project or ~/project")).autofocus(true).on_key(go).grow(1.0).min_width(0.0);
    let top = column((
        row((field, home, up)).gap(space::S).align_center(),
        fit(banner(problem.clone()).tone(Tone::Negative).shown(move || !problem().is_empty())),
    ))
    .gap(space::S)
    .padding_xy(space::L, space::XS);

    let listing = {
        let (list, machine) = (list.clone(), machine.clone());
        let theme = theme.clone();
        let shown_path = shown_path.clone();
        switch(move || (waiting(), shown_path(), folders.with(|shown| shown.folders.clone())), move |(waiting, at, names)| {
            if waiting {
                return AnyView::new(row((spinner(), text(format!("Asking {machine}…")).dim())).gap(space::S).align_center().justify_center().padding(space::XL));
            }
            if at.is_empty() {
                return nothing();
            }
            if names.is_empty() {
                return AnyView::new(row((text("No folders here").dim(),)).justify_center().padding(space::XL));
            }
            let rows: Vec<AnyView> = names
                .into_iter()
                .map(|name| {
                    let list = list.clone();
                    let into = if at.ends_with('/') { format!("{at}{name}") } else { format!("{at}/{name}") };
                    let hovered = signal(false);
                    let inner = row((icon(Icon::Folder).size(16.0).color(theme.text_dim), text(name).elide().grow(1.0).min_width(0.0)))
                        .gap(space::S)
                        .align_center()
                        .padding_xy(space::M, space::S);
                    AnyView::new(tinted(&theme, inner, || false, hovered).cursor(zax::CursorShape::Pointer).on_click(move || list(into.clone())))
                })
                .collect();
            AnyView::new(column(rows).gap(2.0))
        })
    };
    let add = {
        let win = win.clone();
        let shown_path = shown_path.clone();
        let shown_path2 = shown_path.clone();
        button("Add this folder").primary().icon(Icon::Plus).enabled(move || !shown_path2().is_empty()).on_click(move || {
            let at = shown_path();
            if at.is_empty() {
                return;
            }
            let machine = folders.with_untracked(|shown| shown.machine.clone());
            win.send(Command::AddProject { path: at.into(), profile: win.shown_profile(), machine: Some(machine) });
            win.show_page(Page::Chat);
        })
    };
    let foot = row((text(move || shown_path()).dim().elide().grow(1.0).min_width(0.0), add)).gap(space::M).align_center().padding_xy(space::L, space::S).border(1.0, theme.border);
    page_frame(column((page_head(win, move || format!("Add a project on {machine}")), top, page_body(listing), foot))).background(theme.canvas)
}

/// The folder `path` is in: `/a/b` → `/a` (as the Qt window's `parent_folder`).
fn parent_folder(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(at) => match trimmed[..at].trim_end_matches('/') {
            "" => "/".to_owned(),
            parent => parent.to_owned(),
        },
        // `/` itself.
        None if path.starts_with('/') => "/".to_owned(),
        None => trimmed.to_owned(),
    }
}

// ---- The open thread's jobs on another machine

/// Over the composer: a line while the open thread's machine is away, and its jobs there that
/// haven't ended, each with how long it has run, its output when asked for, Show me and Stop.
pub fn jobs_strip(win: Shared) -> impl View + use<> {
    let thread = win.shown.thread;
    // The service stops watching a job when another thread opens: what was shown goes.
    {
        let outputs = win.shown.job_outputs;
        let last: Rc<Cell<Option<Id>>> = Rc::default();
        effect(move || {
            let open = thread.with(|shown| shown.id);
            if last.replace(open) != open {
                untrack(|| outputs.set(HashMap::new()));
            }
        });
    }
    // A row a job, kept by its id: another job starting or ending leaves the others as they are
    // (their output, what is selected in it, where it is scrolled to).
    let jobs = signal(Vec::<PcJob>::new());
    effect(move || {
        let now = thread.with(|shown| shown.jobs.clone());
        if jobs.with_untracked(|jobs| *jobs != now) {
            jobs.set(now);
        }
    });
    // No jobs, it is nothing: no room, and no gap in the composer's column.
    when(move || jobs.with(|jobs| !jobs.is_empty()), move || {
        let win = win.clone();
        let rows = for_each(jobs, |job: &PcJob| job.id, move |job: Signal<PcJob>| job_row(win.clone(), job.get_untracked()));
        // As the strip of running work under it: full width under a hairline, its rows in line
        // with the message's text.
        column((zax::separator(), column((rows,)).padding_xy(0.0, space::XS)))
    })
}

/// The open thread's machine away, under the thread's toolbar (as the Qt window has it).
pub fn away(win: Shared) -> impl View + use<> {
    let thread = win.shown.thread;
    when(move || thread.with(|shown| shown.id.is_some() && shown.machine_away), move || column((away_line(win.clone()),)).padding_xy(space::L, space::XS))
}

/// The open thread's machine is away: since when, and how many of its jobs run there; or it was
/// refused, with what it said; or it isn't in the settings, with nothing to reconnect.
fn away_line(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let thread = win.shown.thread;
    let machines = win.shown.machines;
    let name = move || thread.with(|shown| shown.machine.clone());
    // When it went and why it was refused; `None`: it isn't in the settings.
    let known = move || {
        let name = name();
        machines.with(|all| all.iter().find(|machine| machine.name == name).map(|machine| (machine.since, if machine.refused { machine.reason.clone().unwrap_or_default() } else { String::new() })))
    };
    let body = theme.type_scale.body;
    let said = switch(known, move |known| match known {
        None => AnyView::new(text(UNKNOWN_MACHINE_PROBLEM)),
        Some((_, problem)) if !problem.is_empty() => AnyView::new(text(problem)),
        Some((since, _)) => AnyView::new(
            row((
                text(move || format!("{} disconnected", name())),
                elapsed(at(since), true).ago().size(body),
                text(move || match thread.with(|shown| shown.jobs_running) {
                    0 => String::new(),
                    jobs => format!("· {}", jobs_said(jobs)),
                }),
            ))
            .gap(space::XS)
            .align_center(),
        ),
    });
    let reconnect = when(move || known().is_some(), move || {
        let win = win.clone();
        button("Reconnect").small().on_click(move || win.send(Command::ReconnectMachine { name: name() }))
    });
    row((icon(Icon::CircleAlert).size(16.0).color(theme.warning), said.grow(1.0).min_width(0.0), reconnect))
        .gap(space::S)
        .align_center()
        .padding_xy(space::M, space::S)
        .background(Tone::Warning.soft(&theme))
        .radius(radius::MEDIUM)
}

/// A job of the open thread: its name and command, how long it has run, its output when shown,
/// and what can be done with it, none of it while its machine is away.
fn job_row(win: Shared, job: PcJob) -> impl View + use<> {
    let theme = super::theme_now();
    let thread = win.shown.thread;
    let outputs = win.shown.job_outputs;
    let machines = win.shown.machines;
    let id = job.id;
    let away = move || thread.with(|shown| shown.machine_away);
    let machine = move || thread.with(|shown| shown.machine.clone());
    let shown = move || outputs.with(|outputs| outputs.contains_key(&id));
    let show_me = move || {
        let name = machine();
        machines.with(|all| all.iter().find(|known| known.name == name).map(|known| known.show_me.clone()).unwrap_or_default())
    };
    let small = theme.type_scale.small;
    let started = job.started_at;
    // While away, how long it had run when its machine went.
    let ran = switch(away, move |away| {
        if !away {
            return AnyView::new(elapsed(at(started), true));
        }
        let name = untrack(machine);
        let since = untrack(|| machines.with(|all| all.iter().find(|known| known.name == name).map_or(started, |known| known.since)));
        let (ran, _) = describe(Duration::from_millis((since - started).max(0) as u64));
        AnyView::new(text(format!("{ran} when {name} disconnected")).dim().size(small.size))
    });
    let watch = {
        let win = win.clone();
        switch(shown, move |on| {
            let win = win.clone();
            AnyView::new(
                button(if on { "Hide output" } else { "Show output" })
                    .small()
                    .ghost()
                    .icon(if on { Icon::ChevronDown } else { Icon::ChevronRight })
                    .enabled(move || !away())
                    .on_click(move || win.watch_job(id, !on))
                    .tooltip(move || if away() { format!("{} is disconnected", machine()) } else { String::new() }),
            )
        })
    };
    let again = {
        let win = win.clone();
        button("Show me")
            .small()
            .ghost()
            .enabled(move || !away() && show_me().is_empty())
            .on_click(move || {
                if let Some(thread) = win.open() {
                    win.send(Command::ShowJob { thread, job: id });
                }
            })
            .tooltip(move || if away() { format!("{} is disconnected", machine()) } else if show_me().is_empty() { format!("Start this command again on {}, with its window here", machine()) } else { format!("Show me: {}", show_me()) })
    };
    // Asked in a dialog, as the Qt window's: stop it, or keep it running.
    let stop = {
        let win = win.clone();
        let label = job.label.clone();
        icon_button(Icon::Square)
            .small()
            .enabled(move || !away())
            .on_click(move || {
                let doer = win.clone();
                let ask = super::dialogs::Ask::new(format!("Stop job `{label}`?"), format!("It is stopped on {}, and the agent is told.", machine()), "Stop job", move || {
                    if let Some(thread) = doer.open() {
                        doer.send(Command::StopJob { thread, job: id });
                    }
                })
                .keeping("Keep it running");
                win.ask(ask);
            })
            .tooltip(move || if away() { format!("{} is disconnected", machine()) } else { "Stop job".to_string() })
    };
    let head = row((
        icon(Icon::Terminal).size(14.0).color(theme.text_dim),
        text(job.label.clone()).elide().max_width(220.0),
        rich(vec![span(job.command.clone()).mono()]).size(small).color(theme.text_dim).elide().grow(1.0).min_width(0.0),
        ran,
        watch,
        again,
        stop,
    ))
    .gap(space::S)
    .align_center()
    .padding_xy(space::M, 2.0);
    // Its last lines, kept at the newest unless scrolled up.
    let output = when(move || outputs.with(|outputs| outputs.get(&id).is_some_and(|text| !text.is_empty())), move || {
        let tail = move || outputs.with(|outputs| outputs.get(&id).map(|text| last_lines(text, 40)).unwrap_or_default());
        scroll(rich(move || vec![span(tail()).mono().break_anywhere()]).size(small).selectable())
            .follow_end()
            .layout(|s| s.max_size.height = LengthPercentageAuto::length(200.0))
            .padding_xy(space::M, space::XS)
            .layout(|s| s.margin.left = LengthPercentageAuto::length(14.0 + space::S))
    });
    column((head, output))
}

/// The last `count` lines of `text`, each as a terminal leaves it: what a carriage return wrote
/// over is gone.
fn last_lines(text: &str, count: usize) -> String {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<&str> = text.split('\n').collect();
    let from = lines.len().saturating_sub(count);
    lines[from..]
        .iter()
        .map(|line| {
            let ended = line.trim_end_matches('\r');
            ended.rsplit('\r').next().unwrap_or(ended)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// "1 job running there", "3 jobs running there".
fn jobs_said(jobs: u32) -> String {
    if jobs == 1 { "1 job running there".to_string() } else { format!("{jobs} jobs running there") }
}

/// A time in ms since the epoch, as a `SystemTime`.
fn at(ms: Ts) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64)
}

// ---- Parts

/// A page filling the room it is given, and no more: its scroll area takes what is left.
fn page_frame(page: impl View + 'static) -> impl View {
    page.grow(1.0)
}

/// A page's content under its head, scrolling, at most `WIDTH` wide and centred.
fn page_body(content: impl View + 'static) -> impl View {
    let centred = row((content.max_width(WIDTH).grow(1.0).min_width(0.0).layout(|s| s.size.width = zax::taffy::Dimension::length(0.0)),)).justify_center();
    scroll(centred.padding_xy(space::XL, space::L)).grow(1.0).min_width(0.0)
}

/// `view` as wide as it is given in a column, and no wider whatever its text: a page is laid
/// over the chat in a box that zax widens to its content's unwrapped width, past the window
/// (so `page_body`'s content has no width of its own either, only what it grows to).
fn fit(view: impl View + 'static) -> impl View {
    row((view.grow(1.0).min_width(0.0).layout(|s| s.size.width = zax::taffy::Dimension::length(0.0)),))
}

/// A compact inline warning/action strip inside a row.
fn inline_notice(words: &'static str, action: impl View + 'static) -> impl View {
    let theme = super::theme_now();
    row((text(words).size(typo::META.size).color(theme.warning).grow(1.0).min_width(0.0), action))
        .gap(space::S)
        .align_center()
}

/// Applies the shared compact 28 px input sizing and theme small radius.
fn compact_field<V: ViewExt + 'static>(input: V, theme: &zax::Theme) -> impl View + use<V> {
    input.radius(theme.radii.small).layout(compact_input)
}

/// A title, and what it means under it, dimmer.
fn said(title: impl zax::IntoProp<String>, about: impl zax::IntoProp<String>) -> impl View {
    column((text(title).size(typo::UI.size), text(about).dim().size(typo::META.size))).gap(2.0)
}

/// `words` taking the room left by `end`, beside it.
fn line(words: impl View + 'static, end: impl View + 'static) -> impl View {
    row((column((words,)).grow(1.0).min_width(0.0), end)).gap(space::M).align_center()
}

/// A field with its label over it.
fn field(label: &'static str, input: impl View + 'static) -> impl View {
    column((text(label).dim().size(typo::META.size), input)).gap(space::XS)
}

/// A round mark of a machine's or a device's state.
fn dot(colour: impl zax::IntoProp<Color>) -> impl View {
    column(()).size(7.0, 7.0).radius(radius::FULL).background(colour)
}

/// A key handler: Enter alone runs `act`.
fn on_enter(act: impl Fn() + 'static) -> impl FnMut(&KeyEvent) -> bool + 'static {
    move |ev| {
        if ev.key == Key::Enter && ev.mods == Mods::NONE {
            act();
            return true;
        }
        false
    }
}

/// A toggle's value: what `get` says, following it; the user's flips go to `put`.
fn synced(get: impl Fn() -> bool + 'static, put: impl Fn(bool) + 'static) -> Signal<bool> {
    let get = Rc::new(get);
    let on = signal(untrack(|| get()));
    {
        let get = get.clone();
        effect(move || {
            let now = get();
            untrack(|| on.set(now));
        });
    }
    effect(move || {
        let wanted = on.get();
        untrack(|| {
            if wanted != get() {
                put(wanted);
            }
        });
    });
    on
}

/// A field's text: what `from` says, set again only when that changes, so that what is typed
/// isn't written over by news of something else.
fn follow(from: impl Fn() -> String + 'static) -> Signal<String> {
    let start = untrack(&from);
    let field = signal(start.clone());
    let last = RefCell::new(start);
    effect(move || {
        let now = from();
        if *last.borrow() != now {
            *last.borrow_mut() = now.clone();
            untrack(|| field.set(now));
        }
    });
    field
}

/// An address as given: `None` when empty.
fn given(address: &str) -> Option<String> {
    Some(address.trim().to_string()).filter(|address| !address.is_empty())
}
