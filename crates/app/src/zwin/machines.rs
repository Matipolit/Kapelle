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
use zax::{for_each, AnyView, Color, Cx, Icon, Key, KeyEvent, Mods, NodeId, Signal, Tone, View, ViewExt, ViewSeq, banner, button, column, elapsed, icon, icon_button, item, radius, rich, row, scroll, separator, space, span, spinner, switch, text, text_input, toggle};

use super::parts::{MORE, nothing, page_head, tinted, when};
use super::state::{Page, Shared};

/// How wide a page's content grows, logical pixels.
const WIDTH: f32 = 760.0;

pub fn page(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    page_frame(column((page_head(win.clone(), || "Computers".to_string()), computers(win)))).background(theme.canvas)
}

/// The computers' settings, scrolling: the page's, and Settings' Computers category.
pub fn computers(win: Shared) -> impl View + use<> {
    let access = win.shown.remote_access;
    let problem = win.shown.problem;
    let refused = move || access.with(|access| access.as_ref().and_then(|access| access.problem.clone()).unwrap_or_default());
    let body = column((
        // What went wrong, as the Qt window's page says it: no Dismiss here.
        banner(move || problem.get()).tone(Tone::Negative).shown(move || !problem.get().is_empty()),
        banner(refused).tone(Tone::Negative).shown(move || !refused().is_empty()),
        heading("This computer"),
        keep_running(win.clone()),
        let_in(win.clone()),
        heading("Paired"),
        paired(win.clone()),
        card((said("Steering is not a wall", "A device that may steer a thread in Full access mode can have its agent run any command here. The switches say what a device may do itself."),)),
        heading("Pair"),
        pair(win.clone()),
        heading("Over ssh"),
        over_ssh(win.clone()),
    ))
    .gap(space::M);
    page_body(body)
}

// ---- This computer

/// "Keep running without a window", and what goes with it: lingering, and the service this
/// window runs or is onto.
fn keep_running(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let access = win.shown.remote_access;
    let keep = move || access.with(|access| access.as_ref().map(|access| access.keep_running.clone()).unwrap_or_default());
    let on = {
        let win = win.clone();
        synced(move || keep().on, move |on| win.send(Command::SetKeepRunning { on }))
    };
    let onto_service = win.shown.onto_service;
    let counts = win.shown.counts;
    let negative = theme.negative;
    when(move || keep().offered, move || {
        let linger = {
            let win = win.clone();
            when(move || keep().on && !keep().lingering, move || {
                let win = win.clone();
                below(line(text("Lingering is off: it stops when you log out of this computer."), button("Turn on").small().on_click(move || win.send(Command::EnableLinger))))
            })
        };
        // This window still runs its own service: the switch holds from the next start.
        let restart = {
            let win = win.clone();
            when(move || keep().on && !onto_service.get(), move || {
                let win = win.clone();
                let now = button("Restart now")
                    .small()
                    .on_click(move || {
                        // This window's service stops with its handle; the next start opens onto the unit's.
                        drop(win.commands.borrow_mut().take());
                        crate::ui::start_again();
                        win.window.quit();
                    })
                    .visible(move || counts.get().0 == 0);
                below(line(text("From the next start of Kapelle"), now))
            })
        };
        // Off, from a window onto the service running without one: it runs until stopped.
        let stop = {
            let win = win.clone();
            when(move || !keep().on && keep().windowless, move || {
                let win = win.clone();
                let now = button("Stop now").small().on_click(move || {
                    win.send(Command::StopService { restart: false, when_idle: false });
                    win.window.quit();
                });
                below(line(text("Kapelle keeps running until it is stopped."), now))
            })
        };
        let problem = move || keep().problem.unwrap_or_default();
        card((
            line(said("Keep running without a window", "Kapelle goes on working, and paired computers reach it, with no window open."), toggle(on)),
            linger,
            restart,
            stop,
            when(move || !problem().is_empty(), move || below(text(problem).color(negative))),
        ))
    })
}

/// Whether paired devices and computers are let in, and how this computer is reached: directly,
/// through a relay (with its password), and its key.
fn let_in(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let access = win.shown.remote_access;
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
    let reach_open = signal(false);
    let reach_said = move || {
        let parts: Vec<String> = [kept(|access| access.listen.clone()), kept(|access| access.relay.clone())]
            .into_iter()
            .zip(["directly on ", "relay "])
            .filter(|(value, _)| !value.is_empty())
            .map(|(value, how)| format!("{how}{value}"))
            .collect();
        if parts.is_empty() { "Not reachable from other computers yet".to_string() } else { parts.join(" · ") }
    };
    let chevron = switch(move || reach_open.get(), |open| icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }).size(16.0));
    let reach = {
        let hovered = signal(false);
        let line = line(said("Reaching this computer", reach_said), chevron).padding_xy(space::S, space::XS).layout(|s| {
            s.margin.left = LengthPercentageAuto::length(-space::S);
            s.margin.right = LengthPercentageAuto::length(-space::S);
        });
        tinted(&theme, line, || false, hovered)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || reach_open.update(|open| *open = !*open))
    };
    // Listen and relay are saved on Enter, or with the button that shows while either differs.
    let changed = move || listen.with(|now| *now != kept(|access| access.listen.clone())) || relay.with(|now| *now != kept(|access| access.relay.clone()));
    let fields = {
        let save = save.clone();
        let win = win.clone();
        when(move || reach_open.get(), move || {
            let enter = {
                let save = save.clone();
                move || {
                    if changed() {
                        save(enabled.get_untracked());
                    }
                }
            };
            let enter2 = enter.clone();
            let (left, left2) = (enter.clone(), enter.clone());
            let password = relay_password(win.clone(), relay);
            let key = move || kept(|access| access.key.clone());
            below(column((
                // Saved on Enter, and on leaving the field, as the Qt window's.
                field("Listen for direct connections on", text_input().value(listen).placeholder("0.0.0.0:47100 (empty: none)").on_blur(move || left()).on_key(on_enter(enter))),
                field("Relay", text_input().value(relay).placeholder("relay.example.org:47101 (empty: none)").on_blur(move || left2()).on_key(on_enter(enter2))),
                password,
                when(move || !key().is_empty(), move || said("This computer's key", key)),
            ))
            .gap(space::M))
        })
    };
    let relay_state = {
        let relay_set = move || !kept(|access| access.relay.clone()).is_empty();
        when(move || relay_set() && enabled_now(), move || {
            let up = move || access.with(|access| access.as_ref().and_then(|access| access.relay_up));
            let reason = move || match up() {
                Some(false) => kept(|access| access.relay_reason.clone()),
                _ => String::new(),
            };
            let words = move || match up() {
                Some(true) => "Reachable through the relay",
                Some(false) => "Not reachable through the relay",
                None => "Registering at the relay…",
            };
            below(column((text(words), when(move || !reason().is_empty(), move || text(reason).dim().size(super::theme_now().type_scale.small.size)))).gap(2.0))
        })
    };
    card((line(said("Let paired devices and computers in", "Each may do here only what its switches below allow."), toggle(enabled)), below(separator()), below(reach), fields, relay_state))
}

/// The relay's password: never shown, as the service never says it; Enter keeps what is typed.
fn relay_password(win: Shared, relay: Signal<String>) -> impl View + use<> {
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
                row((button("Forget the relay's password").small().ghost().on_click(move || win.send(Command::SetRelayPassword { password: None })),))
            })
        };
        let input = text_input()
            .password()
            .value(typed)
            .placeholder(move || if set() { "Kept; type a new one to change it" } else { "Only if the relay wants one" })
            .on_blur({
                let keep = keep.clone();
                move || keep()
            })
            .on_key(on_enter(keep));
        column((field("Relay password", input), forget)).gap(space::XS)
    })
}

// ---- Paired phones and computers

fn paired(win: Shared) -> impl View + use<> {
    let access = win.shown.remote_access;
    let keys = move || access.with(|access| access.as_ref().map(|access| access.paired.iter().map(|paired| paired.key.clone()).collect::<Vec<_>>()).unwrap_or_default());
    switch(keys, move |keys| {
        if keys.is_empty() {
            return AnyView::new(card((said("No phones or computers paired yet", "Pair one with a link it is given once: this computer shows it, and its QR code, for ten minutes."),)));
        }
        let cards: Vec<AnyView> = keys.into_iter().map(|key| AnyView::new(paired_card(win.clone(), key))).collect();
        AnyView::new(column(cards).gap(space::M))
    })
}

/// A paired phone or computer: how it is, what it lets this computer do there, what it may do
/// here; and the same computer over ssh, when it is one.
fn paired_card(win: Shared, key: String) -> impl View + use<> {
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
    let (positive, faint) = (theme.positive, theme.text_faint);
    let connected = {
        let get = get.clone();
        move || get().is_some_and(|paired| paired.connected > 0)
    };
    let dot = dot(move || if connected() { positive } else { faint });
    let detail = {
        let get = get.clone();
        move || get().map(|paired| detail(&paired)).unwrap_or_default()
    };
    let lets_here = {
        let get = get.clone();
        move || {
            let Some(paired) = get() else { return String::new() };
            match (&paired.said, paired.allows) {
                (Some(said), _) => said.clone(),
                (None, None) => "Asking what it lets this computer do…".into(),
                (None, Some(allows)) if lets(allows).is_empty() => "It lets this computer do nothing yet; turn that on there.".into(),
                (None, Some(allows)) => format!("It lets this computer: {}", lets(allows)),
            }
        }
    };
    let words = column((
        rich({
            let name = name.clone();
            move || vec![span(name()).weight(600)]
        })
        .elide(),
        text(detail).dim().size(theme.type_scale.small.size).elide(),
        when(host.clone(), move || text(lets_here.clone()).layout(|s| s.margin.top = LengthPercentageAuto::length(space::XS))),
    ))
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
    let remove = {
        let (win, get, name) = (win.clone(), get.clone(), name.clone());
        button("Remove").small().ghost().on_click(move || {
            let (doer, get) = (win.clone(), get.clone());
            win.ask(super::dialogs::Ask::new(format!("Remove \u{201c}{}\u{201d}?", name()), "It can't come in or be opened from here any more; pairing again takes a new link. Nothing on it is deleted.", "Remove", move || {
                let Some(paired) = get() else { return };
                if paired.host {
                    doer.send(Command::RemoveRemoteHost { name: paired.name.clone() });
                }
                doer.send(Command::RemoveDevice { key: paired.key });
            }));
        })
    };
    let head = row((column((dot,)).padding_xy(0.0, 6.0), words, open, remove)).gap(space::M).align_start();

    // What it may do here: a switch each.
    let may: Rc<dyn Fn() -> Allows> = {
        let get = get.clone();
        Rc::new(move || get().map(|paired| paired.may).unwrap_or_default())
    };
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
    let steer = allow("See and steer threads", "Its projects and threads: send, answer, stop; read a project's files.", |allows| &mut allows.steer);
    let files = allow("Use files and run commands", "Anywhere you can, for agents that run on its side.", |allows| &mut allows.files);
    let projects = allow("Add projects (this computer's usage)", "Add, rename and remove projects here, browsing this computer's folders.", |allows| &mut allows.projects);

    // The ssh machine that is the same computer.
    let twin: Rc<dyn Fn() -> String> = {
        let field_of = field_of.clone();
        Rc::new(move || field_of(|paired| paired.machine.clone().unwrap_or_default()))
    };
    let held: Rc<dyn Fn() -> Option<(String, String)>> = {
        let twin = twin.clone();
        Rc::new(move || {
            let twin = twin();
            machines.with(|all| all.iter().find(|machine| !twin.is_empty() && machine.name == twin).map(|machine| (machine.name.clone(), machine.ssh.clone())))
        })
    };
    let shows_held = held.clone();
    let held_line = when(move || shows_held().is_some(), move || {
        let held2 = held.clone();
        let held = held.clone();
        let title = move || if held2().is_some_and(|(_, ssh)| !ssh.is_empty()) { "Also reached over ssh" } else { "Holds folders of projects here" };
        let about = move || match held() {
            Some((name, ssh)) if !ssh.is_empty() => format!("As {name}, below: its projects with files there use the paired way when it lets this computer, ssh otherwise."),
            Some((name, _)) => format!("As {name}, below: their files and commands are there, their agents here."),
            None => String::new(),
        };
        below(said(title, about))
    });
    let twin_card = {
        let win = win.clone();
        switch(move || twin(), move |twin| if twin.is_empty() { nothing() } else { AnyView::new(machine_card(win.clone(), twin)) })
    };
    let may_said = text(move || format!("{} may, on this computer", name())).dim();
    column((card((head, below(separator()), below(may_said), below(steer), below(files), below(projects), held_line)), twin_card)).gap(space::S)
}

/// What a paired row's switches let, in words.
fn lets(allows: Allows) -> String {
    let mut parts = Vec::new();
    if allows.steer {
        parts.push("see and steer threads");
    }
    if allows.files {
        parts.push("use files and run commands");
    }
    if allows.projects {
        parts.push("add projects there");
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
        parts.push(if paired.direct.is_empty() { "through the relay".into() } else { "directly".into() });
    }
    if paired.paired > 0 {
        parts.push(format!("paired {}", super::parts::short_date(paired.paired)));
    }
    parts.join(" · ")
}



/// Opens a window onto the other Kapelle named `name`, as another process.
fn open_remote_host(win: &Shared, name: &str) {
    let program = std::env::current_exe().unwrap_or_else(|_| "kapelle".into());
    let data = crate::ui::DATA_NAME.get().cloned().unwrap_or_else(|| "default".into());
    let started = std::process::Command::new(program).args(["--data", &data, "--remote", name, "--zax"]).stdin(std::process::Stdio::null()).spawn();
    match started {
        // Waited for, so it leaves nothing behind when it closes.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(err) => win.set_problem(format!("Couldn't open a window on {name}: {err}")),
    }
}

// ---- Pairing

/// A pairing link for a new device (what it may do, then the link and its code while it is good),
/// and pairing with another Kapelle by its link.
fn pair(win: Shared) -> impl View + use<> {
    let access = win.shown.remote_access;
    let enabled = move || access.with(|access| access.as_ref().is_some_and(|access| access.enabled));
    let pairing = move || access.with(|access| access.as_ref().and_then(|access| access.pairing.clone()));
    let asking = signal(false);
    let (steer, files, projects) = (signal(true), signal(false), signal(true));
    let new_device = {
        let win = win.clone();
        switch(move || (pairing().map(|pairing| (pairing.link, pairing.until)), asking.get()), move |(shown, open)| {
            if let Some((link, until)) = shown {
                return AnyView::new(pairing_link(win.clone(), link, until));
            }
            if !open {
                let about = move || if enabled() { "It takes a link this computer shows once." } else { "Let paired devices and computers in first." };
                return AnyView::new(line(said("Pair a phone or computer", about), button("Pair…").small().icon(Icon::Plus).enabled(enabled).on_click(move || asking.set(true))));
            }
            let win = win.clone();
            let show = button("Show the link").small().primary().on_click(move || {
                let may = Allows { steer: steer.get_untracked(), files: files.get_untracked(), projects: projects.get_untracked() };
                win.send(Command::PairDevice { may: Some(may) });
                asking.set(false);
            });
            AnyView::new(
                column((
                    said("What the new device may do here", "Preset for a phone; you can change it on its row later."),
                    line(text("See and steer threads"), toggle(steer)),
                    line(text("Use files and run commands"), toggle(files)),
                    line(text("Add projects (this computer's usage)"), toggle(projects)),
                    row((column(()).grow(1.0), button("Cancel").small().ghost().on_click(move || asking.set(false)), show)).gap(space::S).align_center(),
                ))
                .gap(space::M),
            )
        })
    };

    // Another Kapelle's link: pairing with it, to open it from here.
    let link = signal(String::new());
    let with_host = move || access.with(|access| access.as_ref().is_some_and(|access| access.pairing_with_host));
    let outcome = move || access.with(|access| access.as_ref().and_then(|access| access.paired_with_host.clone()).unwrap_or_default());
    // A pairing that went through empties the field.
    {
        let last = Rc::new(RefCell::new(untrack(outcome)));
        effect(move || {
            let now = outcome();
            if *last.borrow() != now {
                if now.starts_with("Paired") {
                    untrack(|| link.set(String::new()));
                }
                *last.borrow_mut() = now;
            }
        });
    }
    let add = {
        let win = win.clone();
        move || {
            let given = link.get_untracked().trim().to_string();
            if !given.is_empty() && !untrack(with_host) {
                win.send(Command::PairWithHost { link: given });
            }
        }
    };
    let add2 = add.clone();
    let by_link = column((
        field("Add a computer by link", text_input().value(link).placeholder("kapelle://pair?…").on_key(on_enter(add))),
        line(
            text("The computer that shows the link is the one used: its projects, its usage.").dim().size(super::theme_now().type_scale.small.size),
            button(move || if with_host() { "Pairing…" } else { "Add" }).small().icon(Icon::Plus).enabled(move || !link.get().trim().is_empty() && !with_host()).on_click(move || add2()),
        ),
        when(move || !outcome().is_empty(), move || text(outcome)),
    ))
    .gap(space::S);
    card((new_device, below(separator()), below(by_link)))
}

/// The pairing link in force: what to do with it, how long it is good for, its QR code, the link.
fn pairing_link(win: Shared, link: String, until: i64) -> impl View + use<> {
    let left = signal(seconds_left(until));
    let _ = zax::reactive::interval(Duration::from_secs(1), move || left.set(seconds_left(until)));
    let words = move || {
        let left = left.get();
        format!(
            "On the phone or computer, open this link or scan the code: in the Android app, Add host; in another Kapelle, Settings → Computers → Add a computer by link. Good for one, {}:{:02} more.",
            left / 60,
            left % 60
        )
    };
    let copied = link.clone();
    column((
        text(words),
        row((qr_code(&link),)).justify_center(),
        rich(vec![span(link).mono().break_anywhere()]).size(super::theme_now().type_scale.small).selectable(),
        row((CopyButton(move || copied.clone()), button("Cancel").small().ghost().on_click(move || win.send(Command::CancelPairing)))).gap(space::S),
    ))
    .gap(space::M)
}

fn seconds_left(until: i64) -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
    (until - now).max(0)
}

/// `text` as a QR code, drawn as its dark runs on white, a module 4 logical pixels (5 physical
/// at 1.25) square.
fn qr_code(text: &str) -> AnyView {
    const MODULE: f32 = 4.0;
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
    AnyView::new(column(rows).padding(4.0 * MODULE).background([1.0, 1.0, 1.0, 1.0]).radius(radius::SMALL))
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

// ---- Machines over ssh

/// The machines reached over ssh, but those shown under their paired computer; and a card to add one.
fn over_ssh(win: Shared) -> impl View + use<> {
    let machines = win.shown.machines;
    let access = win.shown.remote_access;
    let names = move || {
        let twins: Vec<String> = access.with(|access| access.as_ref().map(|access| access.paired.iter().filter_map(|paired| paired.machine.clone()).collect()).unwrap_or_default());
        machines.with(|all| all.iter().map(|machine| machine.name.clone()).filter(|name| !twins.contains(name)).collect::<Vec<_>>())
    };
    let cards = {
        let win = win.clone();
        switch(names, move |names| {
            let cards: Vec<AnyView> = names.into_iter().map(|name| AnyView::new(machine_card(win.clone(), name))).collect();
            AnyView::new(column(cards).gap(space::M))
        })
    };
    column((cards, add_machine(win, move || names().is_empty()))).gap(space::M)
}

/// How Kapelle's link to a machine is.
#[derive(Clone, PartialEq)]
enum Link {
    /// Refused, with why: nothing is tried again until asked.
    Refused(String),
    /// No link kept: it isn't used now.
    None,
    Connected(Ts),
    /// On its first try.
    Connecting,
    /// Lost since then, with why; tried again.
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
    // A machine that is this computer has none: they are this computer's.
    if machine.id.is_some() && machine.id == win.this_computer() {
        return Vec::new();
    }
    win.projects().into_iter().filter(|project| Some(project.machine) == machine.id).map(|project| project.title).collect()
}

/// A machine over ssh: its name, how it is reached and how its link is, Reconnect, Test with what
/// it found, its fields behind Edit, Remove; and taking the computer that answers as it, when
/// another than before did.
fn machine_card(win: Shared, name: String) -> impl View + use<> {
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
    // Taken as the computer that answers there now.
    let accept = {
        let (win, name) = (win.clone(), name.clone());
        let get = get.clone();
        when(move || get().is_some_and(|machine| machine.other_id_answered), move || {
            let (win, name) = (win.clone(), name.clone());
            let use_it = button("Use this computer").small().icon(Icon::Monitor).on_click(move || {
                let (doer, name) = (win.clone(), name.clone());
                let ask = super::dialogs::Ask::new(
                    format!("Use the computer that answers as \u{201c}{name}\u{201d} now?"),
                    "Its projects are run on that computer from now on. The jobs Kapelle followed on the computer before are no longer followed.",
                    "Use this computer",
                    move || doer.send(Command::AcceptMachine { name: name.clone() }),
                )
                .harmless(Icon::Monitor);
                win.ask(ask);
            });
            below(column((separator(), line(said("Another computer answers there", "If it is the same PC with its Kapelle set up again: its projects are run on the computer that answers now."), use_it))).gap(space::M))
        })
    };
    // What the last Test found, or why it couldn't ask.
    let found = {
        let name = name.clone();
        move || tests.with(|tests| tests.get(&name).cloned().flatten())
    };
    let tested = switch(found, move |found| {
        let Some(found) = found else { return nothing() };
        let said = if found.problem.is_empty() { text(found.lines.join("\n")).selectable() } else { text(found.problem).color(negative) };
        AnyView::new(below(column((separator(), said)).gap(space::M)))
    });
    card((head, accept, tested))
}

/// A machine's name, how it is reached and how its link is, and what can be done with it.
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
            let mut parts = vec![if machine.ssh.is_empty() { "reached the paired way".to_string() } else { machine.ssh.clone() }];
            if let Some(data) = machine.data.as_ref().filter(|data| !data.is_empty()) {
                parts.push(format!("data: {data}"));
            }
            match projects_on(&win, &machine).len() {
                0 => {}
                1 => parts.push("1 project".into()),
                n => parts.push(format!("{n} projects")),
            }
            parts.join(" · ")
        }
    };
    let small = theme.type_scale.small;
    let link_said = switch(state.clone(), move |state| match state {
        Link::Refused(reason) => AnyView::new(text(reason).color(negative)),
        Link::None => AnyView::new(text("Not connected")),
        Link::Connected(since) => AnyView::new(text(format!("Connected since {}", super::chat::clock_time(since)))),
        Link::Connecting => AnyView::new(text("Connecting…")),
        Link::Lost(since, reason) => AnyView::new(
            column((row((text("Disconnected"), elapsed(at(since), true).ago().size(super::theme_now().type_scale.body))).gap(space::XS).align_center(), text(reason).color(negative))).gap(2.0),
        ),
    });
    let jobs: Rc<dyn Fn() -> u32> = {
        let get = get.clone();
        Rc::new(move || get().map_or(0, |machine| machine.jobs_running))
    };
    let lingering = {
        let get = get.clone();
        move || get().is_some_and(|machine| machine.lingering == Some(false))
    };
    let name2 = name.clone();
    let any_jobs = jobs.clone();
    let under = column((
        link_said,
        when(move || any_jobs() > 0, move || {
            let jobs = jobs.clone();
            text(move || jobs_said(jobs()))
        }),
        when(lingering, move || text(format!("Lingering is off on {name2}: work there stops when you log out of it."))),
    ))
    .gap(2.0)
    .layout(|s| s.margin.top = LengthPercentageAuto::length(space::XS));
    let words = column((rich(vec![span(name.clone()).weight(600)]).elide(), text(address).dim().size(small.size).elide(), under)).grow(1.0).min_width(0.0);

    let away = move || matches!(state(), Link::Refused(_) | Link::Lost(..) | Link::Connecting);
    let reconnect = {
        let (win, name) = (win.clone(), name.clone());
        when(away, move || {
            let (win, name) = (win.clone(), name.clone());
            button("Reconnect").small().on_click(move || {
                win.send(Command::ReconnectMachine { name: name.clone() });
            })
        })
    };
    let testing = {
        let name = name.clone();
        move || tests.with(|tests| matches!(tests.get(&name), Some(None)))
    };
    let test = {
        let (win, name) = (win.clone(), name.clone());
        let testing2 = testing.clone();
        button(move || if testing() { "Testing…" } else { "Test" }).small().enabled(move || !testing2()).on_click(move || {
            win.test_machine(name.clone());
        })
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
                item(remove).icon(Icon::X).enabled(used.is_empty()).on_select(move || removing.set(true)),
            ]
        };
        let anchor = icon_button(MORE).small().on_click(move || menu_open.set(true)).tooltip("More").menu(menu_open, items);
        let (win, name) = (win.clone(), name.clone());
        // Asked in a dialog when Remove is picked.
        effect(move || {
            if removing.get() {
                untrack(|| {
                    removing.set(false);
                    let (doer, name) = (win.clone(), name.clone());
                    win.ask(super::dialogs::Ask::new(format!("Remove the computer \u{201c}{name}\u{201d} over ssh?"), "Kapelle stops reaching it. Nothing on it is deleted.", "Remove", move || doer.send(Command::RemoveMachine { name: name.clone() })));
                });
            }
        });
        anchor
    };
    row((column((dot,)).padding_xy(0.0, 6.0), words, reconnect, test, more)).gap(space::M).align_start()
}

/// A machine with nothing known, for fields while the list changes under them.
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

/// A machine's fields: its name, its ssh destination and the data on it, saved if they changed.
fn machine_fields(win: Shared, machine: MachineView, editing: Signal<bool>) -> impl View + use<> {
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
        field("Name", text_input().value(name).autofocus(true).on_key(enter(&save))),
        field("ssh destination", text_input().value(ssh).on_key(enter(&save))),
        field("Data on it", text_input().value(data).placeholder("default").on_key(enter(&save))),
        row((
            column(()).grow(1.0),
            button("Cancel").small().ghost().on_click(move || editing.set(false)),
            button("Save").small().primary().enabled(move || !name.get().trim().is_empty() && !ssh.get().trim().is_empty()).on_click(move || click()),
        ))
        .gap(space::S)
        .align_center(),
    ))
    .gap(space::M)
}

/// A card offering to add a machine over ssh, and its fields once asked; `none` says that there
/// is none yet.
fn add_machine<N: Fn() -> bool + 'static>(win: Shared, none: N) -> impl View + use<N> {
    let machines = win.shown.machines;
    let open = signal(false);
    let (name, ssh, data) = (signal(String::new()), signal(String::new()), signal(String::new()));
    let close = move || {
        open.set(false);
        name.set(String::new());
        ssh.set(String::new());
        data.set(String::new());
    };
    // The name of the machine being added: once it is there, the card is emptied.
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
    let add: Rc<dyn Fn()> = Rc::new(move || {
        let (new_name, new_ssh) = (name.get_untracked().trim().to_string(), ssh.get_untracked().trim().to_string());
        if new_name.is_empty() || new_ssh.is_empty() {
            return;
        }
        *adding.borrow_mut() = new_name.clone();
        win.send(Command::AddMachine { name: new_name, ssh: new_ssh, data: given(&data.get_untracked()) });
    });
    let none = Rc::new(none);
    switch(move || open.get(), move |is_open| {
        if !is_open {
            let none = none.clone();
            let about = move || {
                if none() {
                    "None yet. A computer you reach over ssh can hold projects of yours: their files and commands are there, their agents here."
                } else {
                    "Its projects' files and commands are there, their agents here."
                }
            };
            return AnyView::new(card((line(said("Add a computer over ssh", about), button("Add…").small().icon(Icon::Plus).on_click(move || open.set(true))),)));
        }
        let enter = |add: &Rc<dyn Fn()>| {
            let add = add.clone();
            on_enter(move || add())
        };
        let click = add.clone();
        AnyView::new(card((
            field("Name", text_input().value(name).autofocus(true).on_key(enter(&add))),
            below(field("ssh destination", text_input().value(ssh).placeholder("me@pc.lan, or a host of ~/.ssh/config").on_key(enter(&add)))),
            below(field("Data on it", text_input().value(data).placeholder("default").on_key(enter(&add)))),
            below(row((
                column(()).grow(1.0),
                button("Cancel").small().ghost().on_click(close),
                button("Add").small().primary().icon(Icon::Plus).enabled(move || !name.get().trim().is_empty() && !ssh.get().trim().is_empty()).on_click(move || click()),
            ))
            .gap(space::S)
            .align_center()),
        )))
    })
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
    let theme = super::theme_now();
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
        column((rows,)).gap(2.0).background(theme.sunken).radius(radius::MEDIUM)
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
    scroll(centred.padding_xy(space::L, space::M)).grow(1.0).min_width(0.0)
}

/// `view` as wide as it is given in a column, and no wider whatever its text: a page is laid
/// over the chat in a box that zax widens to its content's unwrapped width, past the window
/// (so `page_body`'s content has no width of its own either, only what it grows to).
fn fit(view: impl View + 'static) -> impl View {
    row((view.grow(1.0).min_width(0.0).layout(|s| s.size.width = zax::taffy::Dimension::length(0.0)),))
}

/// A section's heading over its cards.
fn heading(words: &'static str) -> impl View {
    let theme = super::theme_now();
    rich(vec![span(words).weight(600)]).color(theme.text_dim).padding_xy(space::XS, 0.0).layout(|s| s.margin.top = LengthPercentageAuto::length(space::M))
}

/// A raised card holding `children`, each after the first `below` the one before (a gap would
/// stand between children that show nothing too).
fn card<C: ViewSeq>(children: C) -> impl View + use<C> {
    let theme = super::theme_now();
    column(children).padding(space::L).background(theme.raised).border(1.0, theme.border).radius(radius::LARGE)
}

/// `view` a gap below what is over it, in a card.
fn below(view: impl View + 'static) -> impl View {
    column((view,)).layout(|s| s.padding.top = zax::taffy::LengthPercentage::length(space::M))
}

/// A title, and what it means under it, dimmer.
fn said(title: impl zax::IntoProp<String>, about: impl zax::IntoProp<String>) -> impl View {
    let small = super::theme_now().type_scale.small.size;
    column((text(title), text(about).dim().size(small))).gap(2.0)
}

/// `words` taking the room left by `end`, beside it.
fn line(words: impl View + 'static, end: impl View + 'static) -> impl View {
    row((column((words,)).grow(1.0).min_width(0.0), end)).gap(space::M).align_center()
}

/// A field with its label over it.
fn field(label: &'static str, input: impl View + 'static) -> impl View {
    let small = super::theme_now().type_scale.small.size;
    column((text(label).dim().size(small), input)).gap(space::XS)
}

/// A round mark of a machine's or a device's state.
fn dot(colour: impl zax::IntoProp<Color>) -> impl View {
    column(()).size(8.0, 8.0).radius(radius::FULL).background(colour)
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
