//! Writing to the open thread: the composer on its raised card, the images (a thumbnail each)
//! and files it holds above the text, the paperclip and the model picker under it, Stop while
//! the agent works and Send (Queue while it works), and above the card the secrets the agent
//! waits for and what it runs in the background. Enter sends (with any modifier but Shift),
//! Shift+Enter breaks the line, `/` offers the agent's commands, `@` the project's files. A picture pasted (Ctrl+V) or a
//! file dropped on the chat joins the message. What was typed and attached is kept per thread
//! until it is sent, on the disk too (`shared::drafts`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use kapelle_core::attachments::attached;
use kapelle_core::model::{AttachedFile, Id, ModelChoice, PastedImage, PermissionMode};
use kapelle_core::protocol::SecretAsk;
use kapelle_core::window::mention;
use zax::reactive::{effect, signal, untrack};
use zax::style::StyleRun;
use zax::{AnyView, FieldControl, Fit, Icon, ImageData, Key, MenuItem, Signal, Suggestions, Theme, View, ViewExt, button, chip, column, elapsed, icon, icon_button, image, item, radius, rich, row, space, span, spinner, suggestion, switch, text, text_area, text_input};

use super::parts::{CHAT_INSET, FOOTER_HEIGHT, GRID, bar, thousands, typo, when};
use super::state::{Page, Shared, ToComposer};

/// The most base64 one message holds, images and files together, so that it fits in one frame
/// to a remote Kapelle (16 MiB) with one file of the 10 MiB a file may have.
const MAX_ATTACHED_DATA: usize = 14 * 1024 * 1024;

/// The most files offered for a word that begins with `@`.
const MOST_FILES: usize = 50;

/// How long after the last change a draft is written to the disk.
const DRAFT_REST: Duration = Duration::from_secs(1);

/// The composer; `text_focus` says whether a field has the keyboard (`Cx::text_focus`), for a
/// secret asked whether it may take it.
pub fn composer(win: Shared, text_focus: Signal<bool>) -> impl View + use<> {
    let theme = super::theme_now();
    let control = FieldControl::new();
    let first_secret = FieldControl::new();
    // The composer's width: narrow, the bar gives up what it can do without.
    let size = signal((0.0f32, 0.0f32));
    let tight = move || size.with(|s| s.0 > 0.0 && s.0 < 36.0 * GRID);
    // Below this the review's toggle is its icon alone, not to cut the mode's name short.
    let short = move || size.with(|s| s.0 > 0.0 && s.0 < 900.0);
    let thread = win.shown.thread;
    let draft = signal(String::new());
    let message = signal(String::new());
    let images = signal(Vec::<PastedImage>::new());
    let files = signal(Vec::<AttachedFile>::new());

    // Images and files join the message, as many as it takes; what doesn't is said.
    let hold = Rc::new(move |more_images: Vec<PastedImage>, more_files: Vec<AttachedFile>, problem: String| {
        let mut problems: Vec<String> = if problem.is_empty() { Vec::new() } else { vec![problem] };
        let mut size = images.with_untracked(|held| held.iter().map(|image| image.data.len()).sum::<usize>()) + files.with_untracked(|held| held.iter().map(|file| file.data.len()).sum::<usize>());
        let (wanted, mut fits) = (more_images.len() + more_files.len(), 0);
        let mut fit = |data: &str| {
            let ok = size + data.len() <= MAX_ATTACHED_DATA;
            if ok {
                size += data.len();
                fits += 1;
            }
            ok
        };
        let more_images: Vec<PastedImage> = more_images.into_iter().filter(|image| fit(&image.data)).collect();
        let more_files: Vec<AttachedFile> = more_files.into_iter().filter(|file| fit(&file.data)).collect();
        if fits < wanted {
            problems.push("That's as many images and files as one message can take: not all of them were attached.".into());
        }
        if !more_images.is_empty() {
            images.update(|held| held.extend(more_images));
        }
        if !more_files.is_empty() {
            files.update(|held| held.extend(more_files));
        }
        if !problems.is_empty() {
            message.set(problems.join("\n"));
        } else if fits > 0 {
            // A good attach puts away what went wrong before.
            message.set(String::new());
        }
    });

    // Each thread keeps what was typed and attached for it.
    {
        let hold = hold.clone();
        // The thread whose draft the fields hold; none while they are filled with another's.
        let last: Rc<Cell<Option<Id>>> = Rc::default();
        // On the disk once nothing changed for a moment: a change ends the timer before it.
        let soon = |win: &Shared| {
            let win = win.clone();
            let _ = zax::reactive::timeout(DRAFT_REST, move || win.save_drafts());
        };
        {
            let (win, last) = (win.clone(), last.clone());
            effect(move || {
                draft.with(|text| {
                    if let Some(thread) = last.get() {
                        win.keep_draft_text(thread, text);
                    }
                });
                soon(&win);
            });
        }
        {
            let (win, last) = (win.clone(), last.clone());
            effect(move || {
                let (images, files) = (images.get(), files.get());
                if let Some(thread) = last.get() {
                    win.keep_draft_held(thread, images, files);
                }
                soon(&win);
            });
        }
        let win = win.clone();
        effect(move || {
            let now = thread.with(|shown| shown.id);
            untrack(|| {
                if last.get() == now {
                    return;
                }
                last.set(None);
                win.save_drafts();
                let kept = now.map(|id| win.draft(id)).unwrap_or_default();
                draft.set(kept.text);
                images.set(kept.images);
                files.set(kept.files);
                message.set(String::new());
                last.set(now);
                // The files Kapelle was started to attach (`--attach`), in the first thread shown.
                if now.is_some() {
                    let first = std::mem::take(&mut *win.attach_first.borrow_mut());
                    if !first.is_empty() {
                        let (images, files, problem) = read_paths(first.into_iter().map(PathBuf::from).collect());
                        hold(images, files, problem);
                    }
                }
            });
        });
    }
    // Files picked, and those of a message that wasn't taken, join the message.
    {
        let attached = win.shown.attached;
        let hold = hold.clone();
        effect(move || {
            let now = attached.get();
            if now.n == 0 {
                return;
            }
            untrack(|| hold(now.images, now.files, now.problem));
        });
    }
    // What comes from elsewhere in the window: a message refused, text to add, a secret to answer.
    {
        let (control, first_secret, hold) = (control.clone(), first_secret.clone(), hold.clone());
        let secrets = win.shown.secrets;
        *win.to_composer.borrow_mut() = Some(Rc::new(move |what: ToComposer| match what {
            ToComposer::Refused { text, message: said, images: back_images, files: back_files } => {
                if !text.is_empty() {
                    draft.update(|now| *now = if now.is_empty() { text } else { format!("{text}\n{now}") });
                }
                // Its images and files before those held now.
                let (now_images, now_files) = (images.get_untracked(), files.get_untracked());
                images.set(Vec::new());
                files.set(Vec::new());
                hold(back_images.into_iter().chain(now_images).collect(), back_files.into_iter().chain(now_files).collect(), String::new());
                message.set(said);
                control.focus();
                control.caret_to_end();
            }
            ToComposer::Append(text) => {
                draft.update(|now| *now = if now.is_empty() { text } else if now.ends_with('\n') { format!("{now}{text}") } else { format!("{now}\n{text}") });
                control.focus();
                control.caret_to_end();
            }
            ToComposer::Quote(quote) => {
                draft.update(|now| {
                    let before = if now.is_empty() || now.ends_with("\n\n") { now.clone() } else if now.ends_with('\n') { format!("{now}\n") } else { format!("{now}\n\n") };
                    *now = before + &quote;
                });
                control.caret_to_end();
            }
            ToComposer::AnswerSecret => {
                if secrets.with_untracked(|asks| !asks.is_empty()) {
                    first_secret.focus();
                }
            }
        }));
    }

    let send = {
        let win = win.clone();
        let control = control.clone();
        Rc::new(move || {
            let text = draft.get_untracked();
            let (held_images, held_files) = (images.get_untracked(), files.get_untracked());
            if text.trim().is_empty() && held_images.is_empty() && held_files.is_empty() {
                return;
            }
            let thread = win.open();
            match win.send_message(text, held_images, held_files) {
                Ok(()) => {
                    control.focus();
                    // `/clear` led to another thread, which has a draft of its own.
                    if win.open() == thread {
                        draft.set(String::new());
                        images.set(Vec::new());
                        files.set(Vec::new());
                        message.set(String::new());
                    }
                    if let Some(thread) = thread {
                        win.forget_draft(thread);
                    }
                }
                Err(said) => message.set(said),
            }
        })
    };

    let suggest = {
        let (win, commands) = (win.clone(), win.shown.commands);
        move |text: &str, caret: usize| {
            let commands = || commands.with_untracked(|commands| commands.iter().map(|c| (c.name.clone(), c.argument_hint.clone(), c.description.clone())).collect());
            slash(commands(), text, caret).or_else(|| mention(&win, text, caret))
        }
    };
    let enter = send.clone();
    // The keyboard comes to it, the caret at the end, when another thread opens and when the chat
    // is back from a page: to the first secret asked instead, if nothing is written. Not on each change of the thread's state (it would take the keyboard
    // from elsewhere).
    {
        let (control, first_secret) = (control.clone(), first_secret.clone());
        let page = win.shown.page;
        let secrets = win.shown.secrets;
        let mut was: (Option<Id>, bool) = (None, false);
        effect(move || {
            let now = (thread.with(|shown| shown.id), page.with(|page| *page == Page::Chat));
            if now == was {
                return;
            }
            was = now;
            if now.0.is_none() || !now.1 {
                return;
            }
            untrack(|| {
                if draft.with_untracked(String::is_empty) && secrets.with_untracked(|asks| !asks.is_empty()) {
                    first_secret.focus();
                } else {
                    control.focus();
                    // Once the field has the text of the thread now open.
                    let control = control.clone();
                    let _ = zax::reactive::timeout(Duration::ZERO, move || control.caret_to_end());
                }
            });
        });
    }
    // How many quotes of a file the draft holds: their first lines, "> path, lines a–b".
    {
        let quotes = win.shown.quotes;
        effect(move || {
            let n = draft.with(|text| text.lines().filter(|line| is_quote_head(line)).count());
            if quotes.get_untracked() != n {
                quotes.set(n);
            }
        });
    }
    let size_now = win.shown.text_size;
    let field_size = move || super::chat::body_size(&super::theme_now(), size_now.get_untracked());
    let field = text_area()
        .value(draft)
        .placeholder("Write in Markdown (/ for commands, @ for files)")
        .control(control.clone())
        .size(field_size())
        .max_lines(10)
        .styling(styling)
        .suggest(suggest)
        .bare()
        .on_key(move |ev| {
            // Enter sends, with any modifier but Shift (which breaks the line).
            if ev.key == Key::Enter && !ev.mods.shift {
                enter();
                return true;
            }
            false
        })
        .on_paste_image({
            let win = win.clone();
            move |_, bytes| paste_image(&win, bytes)
        })
        .min_width(0.0)
        .padding_xy(CHAT_INSET, space::S);

    let working = move || thread.with(|shown| shown.state == "working");
    // Stop while the agent works; Send, or Queue while it works (the message waits its turn).
    let stop_button = {
        let win = win.clone();
        when(working, move || {
            let win = win.clone();
            button("Stop").small().ghost().icon(Icon::Square).on_click(move || win.stop()).tooltip("Stop (the agent's turn ends)")
        })
    };
    let send_button = {
        let send = send.clone();
        let theme = theme.clone();
        let something = move || !draft.with(|text| text.trim().is_empty()) || !images.with(Vec::is_empty) || !files.with(Vec::is_empty);
        let hovered = signal(false);
        let pressed = signal(false);
        let (accent, on_accent, idle_bg, idle_border, idle_fg, hover, press) =
            (theme.accent, theme.on_accent, theme.surface, theme.border_strong, theme.text_dim, theme.hover, theme.pressed);
        let bg = move || {
            if !something() {
                idle_bg
            } else if pressed.get() {
                zax::theme::over(accent, press)
            } else if hovered.get() {
                zax::theme::over(accent, hover)
            } else {
                accent
            }
        };
        let border = move || if something() { accent } else { idle_border };
        let fg = move || if something() { on_accent } else { idle_fg };
        row((
            icon(Icon::Send).size(14.0).color(fg),
            rich(move || vec![span(if working() { "Queue" } else { "Send" }).weight(600)])
                .size(typo::UI)
                .color(fg),
        ))
        .gap(space::XS)
        .align_center()
        .justify_center()
        .height(28.0)
        .padding_xy(space::M, 0.0)
        .radius(theme.radii.small)
        .background(bg)
        .border(1.0, border)
        .hovered(hovered)
        .pressed(pressed)
        .cursor(zax::CursorShape::Pointer)
        .on_click(move || send())
        .tooltip(move || if working() { "Queue: sent when the agent's turn ends (Enter)".to_string() } else { "Send (Enter)".to_string() })
    };
    // `/model` alone opens the models' menu.
    let models_open = signal(false);
    {
        let asked = win.shown.picker_asked;
        effect(move || {
            if asked.get() > 0 {
                untrack(|| models_open.set(true));
            }
        });
    }
    let attach = {
        let win = win.clone();
        let hovered = signal(false);
        let pressed = signal(false);
        let (hover, press) = (theme.hover, theme.pressed);
        row((icon(Icon::Paperclip).size(14.0).color(theme.text),))
            .size(28.0, 28.0)
            .align_center()
            .justify_center()
            .radius(theme.radii.small)
            .background(move || if pressed.get() { press } else if hovered.get() { hover } else { [0.0; 4] })
            .hovered(hovered)
            .pressed(pressed)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || pick_files(&win))
            .tooltip("Attach files (or drop them on the chat)")
    };
    let vsep = || column(()).size(1.0, 16.0).background(theme.border_strong).layout(|s| {
        s.margin.left = zax::taffy::LengthPercentageAuto::length(space::XS);
        s.margin.right = zax::taffy::LengthPercentageAuto::length(space::XS);
    });
    // Short of room, the picker gives way (its labels cut short); the meter, Stop and Send keep
    // their size.
    let tools = (attach, vsep(), picker(win.clone(), &theme, models_open, tight).min_width(0.0), super::review::toggle(win.clone(), &theme, short), column(()).grow(1.0), context_meter(win.clone(), &theme, tight).layout(|s| s.flex_shrink = 0.0), stop_button, send_button);
    let foot = bar(FOOTER_HEIGHT, space::M, tools).gap(space::XS).background(theme.raised);
    let focused = control.focused();
    let (accent, rest) = (theme.accent, theme.border_strong);
    let frame_border = zax::motion::animated(
        zax::Prop::Dyn(Rc::new(move || if focused.get() { accent } else { rest })),
        theme.motion.quick,
    );
    let top_rule = column(()).height(1.0).background(move || frame_border.get());
    let card = column((top_rule, held(images, files), field, zax::separator(), foot))
        .background(theme.sunken)
        .measure(size);

    let read_only = move || thread.with(|shown| shown.read_only.clone());
    let body = switch(move || (thread.with(|shown| shown.id.is_some()), read_only()), move |(open, reason)| {
        if !open {
            return super::parts::nothing();
        }
        if !reason.is_empty() {
            return AnyView::new(column((zax::separator(), column((text(reason).dim().size(typo::UI.size),)).padding_xy(CHAT_INSET, space::M).background(super::theme_now().sunken))));
        }
        super::parts::nothing()
    });
    // Why a message wasn't sent or a file wasn't attached: an error line, closed with its button.
    let said = {
        let theme = theme.clone();
        when(move || !message.get().is_empty(), move || {
            let [r, g, b, _] = theme.negative;
            column((
                row((
                    icon(Icon::CircleAlert).size(16.0).color(theme.negative),
                    text(move || message.get()).size(typo::UI.size).grow(1.0).min_width(0.0),
                    icon_button(Icon::X).small().on_click(move || message.set(String::new())).tooltip("Close"),
                ))
                .gap(space::S)
                .align_center()
                .padding_xy(space::M, space::XS)
                .background([r, g, b, 0.12])
                .border(1.0, [r, g, b, 0.5])
                .radius(theme.radii.small),
            ))
            .padding_xy(CHAT_INSET, space::XS)
        })
    };
    let shows_card = move || thread.with(|shown| shown.id.is_some() && shown.read_only.is_empty());
    let free = {
        let (control, first_secret) = (control.clone(), first_secret.clone());
        // A new secret asked may take the keyboard from the composer, from a card, or from
        // nothing; never from another field (a rename, the filter).
        move || !text_focus.get_untracked() || control.focused().get_untracked() || first_secret.focused().get_untracked()
    };
    let above = column((
        secrets(win.clone(), draft, first_secret, free),
        super::machines::jobs_strip(win.clone()),
        background(win.clone(), &theme),
        said,
    ));
    column((above, body, column((card,)).visible(shows_card))).background(theme.canvas)
}

/// How much of the model's context the thread fills: a bar and `62k / 200k`, amber from 70%,
/// red from 90%; nothing until it is known.
fn context_meter<T: Fn() -> bool + Copy + 'static>(win: Shared, theme: &Theme, tight: T) -> impl View + use<T> {
    let thread = win.shown.thread;
    let theme = theme.clone();
    // Narrow, the bar goes; the numbers say it too.
    switch(move || (thread.with(|shown| shown.context), tight()), move |(context, tight)| {
        let Some((used, window)) = context else { return super::parts::nothing() };
        let share = (used as f32 / window as f32).min(1.0);
        let [tr, tg, tb, _] = theme.text;
        let calm = [tr, tg, tb, if theme.dark { 0.78 } else { 0.72 }];
        let tint = if share >= 0.9 { theme.negative } else if share >= 0.7 { theme.warning } else { calm };
        let bar = column((column(()).layout(move |s| s.size.width = zax::taffy::Dimension::percent(share)).height(4.0).radius(2.0).background(tint),))
            .width(40.0)
            .height(4.0)
            .radius(2.0)
            .background([tr, tg, tb, 0.2]);
        let said = format!("Context: {} of {} tokens ({}%)", thousands(used), thousands(window), (share * 100.0).round());
        // On one line, whatever room the bar leaves.
        let numbers = rich(vec![span(format!("{} / {}", tokens(used), tokens(window))).mono()]).size(typo::META).color(tint).layout(|s| s.flex_shrink = 0.0);
        let parts: AnyView = if tight { AnyView::new(row((numbers,))) } else { AnyView::new(row((bar, numbers)).gap(space::S).align_center()) };
        AnyView::new(row((parts,)).align_center().padding_xy(space::S, 0.0).layout(|s| s.flex_shrink = 0.0).tooltip(said))
    })
}

/// Whether a line is a quote's first, as the reader's Mention writes it: `> path, line 4` or
/// `> path, lines 4–9`.
fn is_quote_head(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("> ") else { return false };
    let Some((path, lines)) = rest.rsplit_once(", ") else { return false };
    let numbers = lines.strip_prefix("lines ").or_else(|| lines.strip_prefix("line "));
    !path.is_empty() && numbers.is_some_and(|numbers| !numbers.is_empty() && numbers.split('–').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

/// A count of tokens, short: `950`, `62k`, `1.2M`.
fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{}k", (n as f64 / 1000.0).round()),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// The composer's Markdown, styled as it is typed (`kapelle_core::composer_style`).
/// Uses UTF-8 byte ranges directly so multi-byte characters (e.g. Polish diacritics) never drift.
fn styling(text: &str) -> Vec<StyleRun> {
    kapelle_core::composer_style::byte_runs(text).into_iter().map(|(range, flags)| StyleRun { range, flags }).collect()
}

/// While the caret is in a first word that starts with `/`, the agent's commands (name, argument
/// hint, description) that match what follows it: those that begin
/// with it, then those that hold it, each by name. One that takes no argument is sent by Enter.
fn slash(commands: Vec<(String, String, String)>, text: &str, caret: usize) -> Option<Suggestions> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    if !text.starts_with('/') || caret < 1 || caret > end {
        return None;
    }
    let query = text[1..end].to_lowercase();
    let mut seen = std::collections::HashSet::new();
    let commands: Vec<_> = commands.into_iter().filter(|(name, ..)| seen.insert(name.clone())).collect();
    let by_name = |a: &(String, String, String), b: &(String, String, String)| a.0.cmp(&b.0);
    let mut starting: Vec<_> = commands.iter().filter(|(name, ..)| name.to_lowercase().starts_with(&query)).cloned().collect();
    let mut inside: Vec<_> = commands.iter().filter(|(name, ..)| !name.to_lowercase().starts_with(&query) && name.to_lowercase().contains(&query)).cloned().collect();
    starting.sort_by(by_name);
    inside.sort_by(by_name);
    let rest = text[end..].trim_start().to_string();
    let items = starting
        .into_iter()
        .chain(inside)
        .map(|(name, hint, said)| {
            let offered = suggestion(format!("/{name}")).hint(hint.clone()).detail(said);
            if hint.is_empty() && rest.is_empty() { offered.insert(format!("/{name}")).acts() } else { offered.insert(format!("/{name} ")) }
        })
        .collect();
    Some(Suggestions { range: 0..end, items })
}

/// While the caret is in a word that begins with `@`, the project's files and folders it may mean:
/// one taken is put in as `@path`, a space after it.
fn mention(win: &Shared, text: &str, caret: usize) -> Option<Suggestions> {
    let range = mention::word(text, caret)?;
    let query = &text[range.start + 1..range.end];
    let paths = win.files(query.is_empty())?;
    let space = if text[range.end..].starts_with(char::is_whitespace) { "" } else { " " };
    let offered = |path: &str| {
        // A folder typed whole, what is in it offered after it: Enter sends the message.
        if path == query {
            return suggestion(path).insert(mention::written(path)).acts();
        }
        suggestion(path).insert(format!("{}{space}", mention::written(path)))
    };
    let items = mention::matching(&paths, query, MOST_FILES).into_iter().map(offered).collect();
    Some(Suggestions { range, items })
}

/// The images and files the message holds: compact horizontal chips in a single hairline strip
/// at the top of the composer, taking zero space when empty.
fn held(images: Signal<Vec<PastedImage>>, files: Signal<Vec<AttachedFile>>) -> impl View + use<> {
    // Each image's pixels, decoded once while it is held.
    let decoded: Rc<RefCell<HashMap<String, Option<ImageData>>>> = Rc::default();
    let any = move || !images.with(Vec::is_empty) || !files.with(Vec::is_empty);
    when(any, move || {
        let decoded = decoded.clone();
        let chips = switch(move || (images.get(), files.get()), move |(held_images, held_files)| {
            let theme = super::theme_now();
            let mut cache = decoded.borrow_mut();
            cache.retain(|data, _| held_images.iter().any(|image| image.data == *data));
            let mut views: Vec<AnyView> = Vec::new();
            for (n, pasted) in held_images.iter().enumerate() {
                let data = cache.entry(pasted.data.clone()).or_insert_with(|| thumbnail(&pasted.data)).clone();
                let thumb: AnyView = match data {
                    Some(data) => AnyView::new(image(data).fit(Fit::Cover).size(24.0, 24.0).radius(radius::SMALL).clip()),
                    None => AnyView::new(column((icon(Icon::Image).size(14.0).color(theme.text_dim),)).size(24.0, 24.0).align_center().justify_center().background(theme.sunken).radius(radius::SMALL)),
                };
                let kind = pasted.media_type.rsplit('/').next().unwrap_or("IMG").to_uppercase();
                let meta = format!("{kind} · {}", attached::size_text(decoded_size(&pasted.data)));
                let label = column((
                    rich(vec![span("Image").weight(500)]).size(typo::META),
                    text(meta).size(typo::OVERLINE.size).color(theme.text_faint),
                ));
                let hovered = signal(false);
                let hover_bg = theme.hover;
                let remove = row((icon(Icon::X).size(12.0).color(theme.text_dim),))
                    .size(20.0, 20.0)
                    .align_center()
                    .justify_center()
                    .radius(radius::SMALL)
                    .background(move || if hovered.get() { hover_bg } else { [0.0; 4] })
                    .hovered(hovered)
                    .cursor(zax::CursorShape::Pointer)
                    .on_click(move || images.update(|held| drop(held.remove(n))))
                    .tooltip("Remove");
                views.push(AnyView::new(
                    row((thumb, label, remove))
                        .gap(space::S)
                        .align_center()
                        .padding(space::XS)
                        .background(theme.surface)
                        .border(1.0, theme.border)
                        .radius(radius::SMALL),
                ));
            }
            for (n, file) in held_files.iter().enumerate() {
                let label = format!("{} · {}", file.name, attached::size_text(decoded_size(&file.data)));
                views.push(AnyView::new(chip(label).icon(Icon::Paperclip).on_remove(move || files.update(|held| drop(held.remove(n))))));
            }
            AnyView::new(row(views).gap(space::S).wrap().padding_xy(CHAT_INSET, space::S))
        });
        column((chips, zax::separator()))
    })
}

/// An image held, base64, as a thumbnail's pixels (shrunk to 256 pixels a side).
fn thumbnail(data: &str) -> Option<ImageData> {
    let bytes = kapelle_core::files::base64_decode(data)?;
    let (w, h, pixels) = crate::images::decode(&bytes, 256)?;
    Some(ImageData::from_premultiplied(w, h, pixels))
}

/// How many bytes `data`, in base64, holds.
fn decoded_size(data: &str) -> u64 {
    let padding = data.bytes().rev().take_while(|byte| *byte == b'=').count();
    (data.len() / 4 * 3).saturating_sub(padding) as u64
}

/// Files read for a message (`shared::held::attach_paths`'s rules): images as if pasted, other files
/// whole; and what couldn't be, a line each.
pub fn read_paths(paths: Vec<PathBuf>) -> (Vec<PastedImage>, Vec<AttachedFile>, String) {
    let mut read = crate::shared::held::attach_paths(paths, crate::images::image_file);
    let problem = read["problem"].as_str().unwrap_or_default().to_string();
    (crate::shared::held::pasted_images(read["images"].take()), crate::shared::held::attached_files(read["files"].take()), problem)
}

/// Asks for files on this computer (Plasma's dialog, else GTK's) and reads them, away from the
/// window's thread; they join the message (`Win::attach`).
/// An image pasted (Ctrl+V on a clipboard holding a screenshot, say) joins the message, encoded
/// as an attached image file is: scaled to 2000 pixels at most, a PNG, or a JPEG when that's too
/// heavy. Encoding a large one takes a moment, so it is done on a thread of its own.
fn paste_image(win: &Shared, bytes: Vec<u8>) {
    let Some(sender) = win.files_picked.borrow().clone() else { return };
    std::thread::spawn(move || {
        let held = match crate::images::image_bytes(&bytes) {
            Some(encoded) => (vec![PastedImage { media_type: encoded.media_type, data: kapelle_core::files::base64(&encoded.bytes) }], Vec::new(), String::new()),
            None => (Vec::new(), Vec::new(), "Kapelle couldn't read the image pasted.".to_string()),
        };
        sender.send(held);
    });
}

fn pick_files(win: &Shared) {
    let Some(sender) = win.files_picked.borrow().clone() else { return };
    std::thread::spawn(move || {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
        let asked = std::process::Command::new("kdialog")
            .args(["--title", "Attach files", "--getopenfilename", &home, "--multiple", "--separate-output"])
            .output()
            .or_else(|_| std::process::Command::new("zenity").args(["--file-selection", "--multiple", "--separator=\n", "--title=Attach files"]).output());
        match asked {
            Ok(out) if out.status.success() => {
                let paths: Vec<PathBuf> = String::from_utf8_lossy(&out.stdout).lines().filter(|line| !line.is_empty()).map(PathBuf::from).collect();
                if !paths.is_empty() {
                    sender.send(read_paths(paths));
                }
            }
            Ok(_) => {}
            Err(err) => log::warn!("couldn't ask for files (neither kdialog nor zenity ran): {err}"),
        }
    });
}

/// The secrets the agent waits for: a card each, with a hidden field to type it in. Give sends it
/// and Refuse tells the agent the user won't. The cards are made anew when the asks change, so a
/// half-typed secret isn't kept. A thread opened with asks, or a new ask, takes the focus to its
/// field, so that the secret isn't typed into the message; never from a message being written.
fn secrets<F: Fn() -> bool + 'static>(win: Shared, draft: Signal<String>, first: FieldControl, free_keys: F) -> impl View + use<F> {
    let asks = win.shown.secrets;
    let thread = win.shown.thread;
    let page = win.shown.page;
    // The thread and the asks the cards were last made for.
    let seen: Rc<RefCell<(Option<Id>, Vec<Id>)>> = Rc::default();
    switch(move || asks.get(), move |asks: Vec<SecretAsk>| {
        let now = thread.with_untracked(|shown| shown.id);
        let free = draft.with_untracked(String::is_empty) && page.with_untracked(|page| *page == Page::Chat) && free_keys();
        let focus = {
            let mut seen = seen.borrow_mut();
            let focus = if !free {
                None
            } else if seen.0 != now {
                (!asks.is_empty()).then_some(0)
            } else {
                asks.iter().rposition(|ask| !seen.1.contains(&ask.id))
            };
            *seen = (now, asks.iter().map(|ask| ask.id).collect());
            focus
        };
        if asks.is_empty() {
            return super::parts::nothing();
        }
        let theme = super::theme_now();
        let cards: Vec<AnyView> = asks.into_iter().enumerate().map(|(n, ask)| AnyView::new(secret_card(&win, &theme, ask, focus == Some(n), (n == 0).then(|| first.clone())))).collect();
        AnyView::new(column(cards).gap(space::S).padding_xy(CHAT_INSET, space::S))
    })
}

fn secret_card(win: &Shared, theme: &Theme, ask: SecretAsk, focus: bool, control: Option<FieldControl>) -> impl View + use<> {
    let value = signal(String::new());
    let id = ask.id.to_string();
    let give = {
        let (win, id) = (win.clone(), id.clone());
        Rc::new(move || {
            let secret = value.get_untracked();
            if secret.is_empty() {
                return;
            }
            win.give_secret(&id, secret);
            value.set(String::new());
        })
    };
    let reason = ask.reason.clone();
    let field = {
        let give = give.clone();
        let input = text_input();
        let input = match control {
            Some(control) => input.control(control),
            None => input,
        };
        input
            .password()
            .value(value)
            .placeholder(ask.placeholder.clone().unwrap_or_default())
            .autofocus(focus)
            .on_key(move |ev| {
                if ev.key == Key::Enter && ev.mods == zax::Mods::NONE {
                    give();
                    return true;
                }
                false
            })
    };
    let refuse = {
        let win = win.clone();
        button("Refuse").small().ghost().on_click(move || win.refuse_secret(&id))
    };
    let give = button("Give").small().primary().enabled(move || !value.get().is_empty()).on_click(move || give());
    column((
        rich(vec![span(ask.label.clone()).weight(600)]),
        when(move || !reason.is_empty(), {
            let reason = ask.reason.clone();
            move || text(reason.clone()).dim()
        }),
        field,
        row((column(()).grow(1.0), refuse, give)).gap(space::S).align_center(),
    ))
    .gap(space::S)
    .padding(space::M)
    .background(theme.surface)
    .radius(radius::MEDIUM)
    .border(1.0, theme.border)
}

/// What the agent runs in the background: a line each, how long it has run, and for a Kapelle
/// task a button that stops it. A task or a subagent opens its view; a command only says it runs.
fn background(win: Shared, theme: &Theme) -> impl View + use<> {
    let tasks = win.shown.background;
    let theme = theme.clone();
    switch(move || tasks.get(), move |tasks| {
        let small = theme.type_scale.small;
        let lines: Vec<AnyView> = tasks
            .iter()
            .map(|task| {
                let waiting = task.state == "needs the user";
                let mark: AnyView = if waiting { AnyView::new(zax::state_mark(zax::Status::NeedsYou)) } else { AnyView::new(spinner()) };
                let kind = icon(if task.kind == "command" { Icon::Terminal } else { Icon::Users }).size(14.0).color(theme.text_dim);
                let said = if task.description.is_empty() { "Working…".to_string() } else { task.description.clone() };
                let mut words = Vec::new();
                if !task.agent.is_empty() {
                    words.push(span(task.agent.clone()).weight(600));
                    words.push(span(" · "));
                }
                words.push(span(said));
                let label = rich(words).size(small).elide().grow(1.0).min_width(0.0);
                // Elided as the description is, sharing the room: a long command never takes it all.
                let tool: AnyView = if task.last_tool.is_empty() { super::parts::nothing() } else { AnyView::new(rich(vec![span(kapelle_core::title::alone(&task.last_tool)).mono()]).size(small).color(theme.text_dim).elide().min_width(0.0)) };
                let since = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(task.started_at).unwrap_or(0));
                let stop: AnyView = if task.kind == "task" {
                    let (win, id) = (win.clone(), task.id.clone());
                    AnyView::new(icon_button(Icon::Square).small().on_click(move || win.stop_task(&id)).tooltip("Stop the task"))
                } else {
                    super::parts::nothing()
                };
                let win = win.clone();
                let (kind_name, id, item) = (task.kind.clone(), task.id.clone(), task.item);
                // A task opens its thread, a subagent its view; a command shows its row.
                let opens = kind_name == "task" || item.is_some();
                // As wide as the composer, its content in line with the message's text.
                let line = row((mark, kind, label, tool, elapsed(since, true).size(small), stop)).gap(space::S).align_center().padding_xy(CHAT_INSET, space::XS);
                if !opens {
                    return AnyView::new(line);
                }
                let tip = if kind_name == "command" { "Show it in the thread" } else if kind_name == "task" { "Show what the task did" } else { "Show what the subagent did" };
                let (hovered, hover) = (signal(false), theme.hover);
                AnyView::new(
                    line.background(move || if hovered.get() { hover } else { [0.0; 4] })
                        .hover_within(hovered)
                        .cursor(zax::CursorShape::Pointer)
                        .on_click(move || match (kind_name.as_str(), item) {
                            ("subagent", Some(item)) => win.open_subagent(&item.to_string()),
                            ("task", _) => win.open_task(&id),
                            (_, Some(item)) => win.reveal(&item.to_string()),
                            _ => {}
                        })
                        .tooltip(tip),
                )
            })
            .collect();
        if tasks.is_empty() {
            return super::parts::nothing();
        }
        // Full width under a hairline, not a box of its own inset in it.
        AnyView::new(column((zax::separator(), column(lines))))
    })
}

/// The model picker: the agent (its logo and name), then its model, each of
/// the model's options (its effort), and how much it may do without asking, each a button
/// opening a menu. Another agent picked takes the model last picked for it here, else its first.
fn picker<T: Fn() -> bool + 'static>(win: Shared, theme: &Theme, models_open: Signal<bool>, tight: T) -> impl View + use<T> {
    let picked = win.shown.picked;
    let providers = win.shown.thread_providers;
    let theme = theme.clone();
    // The model last picked per agent, while the window is open.
    let last: Rc<std::cell::RefCell<std::collections::HashMap<String, String>>> = Rc::default();
    switch(move || (picked.get(), providers.get(), tight()), move |(choice, providers, compact)| {
        let Some((choice, mode)) = choice else { return super::parts::nothing() };
        let provider = providers.iter().find(|p| p.id == choice.provider).cloned();
        let model = provider.as_ref().and_then(|p| p.models.iter().find(|m| m.id == choice.model).cloned());
        let mut parts: Vec<AnyView> = Vec::new();

        // The agent.
        let agent_items = {
            let (win, providers, choice, last) = (win.clone(), providers.clone(), choice.clone(), last.clone());
            move || {
                providers
                    .iter()
                    .map(|each| {
                        let label = if each.available { each.name.clone() } else { format!("{} (not available)", each.name) };
                        let mut entry = item(label).checked(each.id == choice.provider).enabled(each.available && !each.models.is_empty());
                        if let Some((glyph, colour)) = super::logos::logo(&each.id) {
                            entry = entry.icon_colored(glyph, colour);
                        }
                        let (win, each, choice, last) = (win.clone(), each.clone(), choice.clone(), last.clone());
                        entry.on_select(move || {
                            if each.id == choice.provider {
                                return;
                            }
                            let remembered = last.borrow().get(&each.id).cloned();
                            let Some(next) = remembered.and_then(|id| each.models.iter().find(|m| m.id == id)).or(each.models.first()) else { return };
                            let mode = if each.permission_modes.contains(&mode) { mode } else { each.permission_modes.first().copied().unwrap_or(mode) };
                            win.pick(ModelChoice { provider: each.id.clone(), model: next.id.clone(), options: options_for(next, &choice) }, mode);
                        })
                    })
                    .collect()
            }
        };
        let name = provider.as_ref().map_or_else(|| choice.provider.clone(), |p| p.name.clone());
        let account = provider.as_ref().filter(|p| !p.account.is_empty()).map_or_else(|| "The agent".to_string(), |p| format!("{} · {}", p.name, p.account));
        parts.push(AnyView::new(agent_button(&theme, &choice.provider, name, compact, agent_items).tooltip(account)));

        // Its model.
        let model_items = {
            let (win, provider, choice, last) = (win.clone(), provider.clone(), choice.clone(), last.clone());
            move || {
                let Some(provider) = &provider else { return Vec::new() };
                provider
                    .models
                    .iter()
                    .map(|each| {
                        let next = ModelChoice { provider: provider.id.clone(), model: each.id.clone(), options: options_for(each, &choice) };
                        let (win, last) = (win.clone(), last.clone());
                        let entry = item(each.name.clone()).checked(each.id == choice.model).enabled(provider.available);
                        let entry = if each.description.is_empty() { entry } else { entry.tooltip(each.description.clone()) };
                        // The model picked for an agent is the one it comes back with.
                        entry.on_select(move || {
                            last.borrow_mut().insert(next.provider.clone(), next.model.clone());
                            win.pick(next.clone(), mode)
                        })
                    })
                    .collect()
            }
        };
        let label = model.as_ref().map_or_else(|| choice.model.clone(), |m| m.name.clone());
        let about = model.as_ref().map(|m| m.description.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| "The model".to_string());
        parts.push(AnyView::new(menu_button(&theme, label, true, models_open, model_items).tooltip(about)));

        // The model's options, each by its value.
        if let Some(model) = &model {
            for option in &model.options {
                let now = choice.options.get(&option.id).cloned().or_else(|| option.default.clone()).unwrap_or_default();
                let (win, choice, option) = (win.clone(), choice.clone(), option.clone());
                let label = if now.is_empty() { option.name.clone() } else { now.clone() };
                let name = option.name.clone();
                parts.push(AnyView::new(
                    menu_button(&theme, label, false, signal(false), move || {
                        option
                            .values
                            .iter()
                            .map(|value| {
                                let win = win.clone();
                                let mut next = choice.clone();
                                next.options.insert(option.id.clone(), value.clone());
                                item(value.clone()).checked(*value == now).on_select(move || win.pick(next.clone(), mode))
                            })
                            .collect()
                    })
                    .tooltip(name),
                ));
            }
        }

        // What it may do without asking.
        let modes = provider.as_ref().map(|p| p.permission_modes.clone()).unwrap_or_default();
        if !modes.is_empty() {
            let (win, choice) = (win.clone(), choice.clone());
            let open = signal(false);
            let shield = if mode == PermissionMode::FullAccess { Icon::ShieldAlert } else { Icon::ShieldCheck };
            // Narrow, the mode is its icon alone.
            let mode_button = if compact { button("").small().ghost().icon(shield) } else { button(mode_name(mode)).small().ghost().icon(shield).icon_end(Icon::ChevronDown).elide() };
            parts.push(AnyView::new(
                mode_button
                    .on_click(move || open.set(true))
                    .menu(open, move || {
                        modes
                            .iter()
                            .map(|&each| {
                                let (win, choice) = (win.clone(), choice.clone());
                                item(mode_name(each)).checked(each == mode).on_select(move || win.pick(choice.clone(), each))
                            })
                            .collect()
                    })
                    .tooltip("What the agent may do without asking"),
            ));
        }
        AnyView::new(row(parts).gap(space::XS).align_center().min_width(0.0))
    })
}

/// The options a model is picked with: what is picked now where the model has it, else its
/// default or first value.
pub(super) fn options_for(model: &kapelle_core::model::ModelInfo, now: &ModelChoice) -> std::collections::BTreeMap<String, String> {
    model
        .options
        .iter()
        .filter_map(|option| {
            let kept = now.options.get(&option.id).filter(|value| option.values.contains(value));
            kept.or(option.default.as_ref()).or(option.values.first()).map(|value| (option.id.clone(), value.clone()))
        })
        .collect()
}

/// The agent's button: its logo in its colour, its name, and a chevron; a menu of the agents.
fn agent_button<I: Fn() -> Vec<MenuItem> + 'static>(theme: &Theme, provider: &str, name: String, compact: bool, items: I) -> impl View + use<I> {
    let open = signal(false);
    let hovered = signal(false);
    let logo: AnyView = match super::logos::logo(provider) {
        Some((glyph, colour)) => AnyView::new(icon(glyph).size(16.0).color(colour)),
        None => AnyView::new(icon(Icon::Sparkles).size(16.0).color(theme.text_dim)),
    };
    let (hover, clear) = (theme.hover, [0.0; 4]);
    // Narrow, the agent is its logo alone.
    let name: AnyView = if compact { super::parts::nothing() } else { AnyView::new(row((text(name).size(theme.type_scale.small.size), icon(Icon::ChevronDown).size(14.0).color(theme.text_dim))).gap(space::S).align_center()) };
    row((logo, name))
        .gap(space::S)
        .align_center()
        .padding_xy(space::S, space::XS)
        .height(28.0)
        .radius(radius::SMALL)
        .background(move || if hovered.get() || open.get() { hover } else { clear })
        .hovered(hovered)
        .cursor(zax::CursorShape::Pointer)
        .on_click(move || open.set(true))
        .menu(open, items)
}

fn mode_name(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::FullAccess => "Full access",
        PermissionMode::AcceptEdits => "Accept edits",
        PermissionMode::Ask => "Ask",
    }
}

/// A quiet button that opens a menu of what `items` makes, while `open` holds.
/// A button opening a menu of `items`, `label` and a chevron; `elide`: short of room, it gives
/// way, its label cut short (a model's long name).
fn menu_button<I: Fn() -> Vec<MenuItem> + 'static>(theme: &Theme, label: String, elide: bool, open: Signal<bool>, items: I) -> impl View + use<I> {
    let _ = theme;
    let button = button(label).small().ghost().icon_end(Icon::ChevronDown);
    let button = if elide { button.elide() } else { button };
    button.on_click(move || open.set(true)).menu(open, items)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use kapelle_core::model::Project;
    use kapelle_core::protocol::{Command, Event, ThreadView};
    use zax::{KeyEvent, Mods};

    use super::*;
    use crate::shared::threads::UiEvent;

    /// A window on the state kept in a folder, a project with one thread in it.
    struct Window {
        d: zax::Driver,
        win: Shared,
        commands: tokio::sync::mpsc::UnboundedReceiver<Command>,
        thread: Id,
        project: Id,
    }

    impl Window {
        fn open(dir: &Path, project: &Project, thread: &ThreadView) -> Window {
            let (d, win, commands) = super::super::bench::driver_with_commands(dir);
            let mut w = Window { d, win, commands, thread: thread.thread.id, project: project.id };
            let settings = serde_json::json!({"titleModel": null, "defaultModel": {"provider": "claude", "model": "haiku", "options": {}}, "defaultPermissionMode": "ask"});
            w.says(Event::Settings { settings: serde_json::from_value(settings).unwrap() });
            w.says(Event::Sidebar { projects: vec![project.clone()], threads: vec![thread.clone()], scratch: None, here: Some(project.machine) });
            w
        }

        fn says(&mut self, event: Event) {
            self.win.handle(UiEvent::Service(event));
            self.update();
        }

        fn update(&mut self) {
            self.d.update();
            self.d.run_timers(std::time::Instant::now());
            self.d.update();
            self.d.paint();
        }

        /// A second and more goes by.
        fn rests(&mut self) {
            self.d.run_timers(std::time::Instant::now() + Duration::from_millis(1500));
            self.update();
        }

        fn shows(&mut self, thread: Id) {
            self.win.open_thread(thread);
            self.update();
        }

        fn types(&mut self, words: &str) {
            for c in words.chars() {
                self.d.key(&KeyEvent::typed(&c.to_string()));
            }
            self.update();
        }

        fn enter(&mut self) {
            self.d.key(&KeyEvent { key: Key::Enter, mods: Mods::NONE, text: None, repeat: false });
            self.update();
        }

        /// The message sent last, if one was since the last asking.
        fn sent(&mut self) -> Option<(String, usize, usize)> {
            std::iter::from_fn(|| self.commands.try_recv().ok()).filter_map(|command| match command {
                Command::Send { text, images, files, .. } => Some((text, images.len(), files.len())),
                _ => None,
            }).last()
        }
    }

    fn place() -> (tempfile::TempDir, Project, ThreadView) {
        let project: Project = serde_json::from_value(serde_json::json!({"id": Id::new(), "machine": Id::new(), "title": "Kapelle", "path": "/w", "createdAt": 0, "lastUsedAt": 0})).unwrap();
        let thread = super::super::bench::thread_in(project.id, "Fix");
        (tempfile::tempdir().unwrap(), project, thread)
    }

    fn drafts_in(dir: &Path) -> usize {
        std::fs::read_dir(dir.join("drafts")).map_or(0, |files| files.count())
    }

    #[test]
    fn what_was_typed_and_attached_is_there_in_the_next_window() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        w.shows(w.thread);
        w.types("half a");
        w.win.attach(vec![PastedImage { media_type: "image/png".into(), data: "iVBO".into() }], vec![AttachedFile { name: "a.txt".into(), data: "aGk=".into() }], String::new());
        w.update();
        // On the disk a second later, whatever becomes of this window.
        w.rests();
        drop(w);
        let mut w = Window::open(dir.path(), &project, &thread);
        w.shows(w.thread);
        w.types(" thought");
        w.enter();
        assert_eq!(w.sent(), Some(("half a thought".into(), 1, 1)));
        assert_eq!(drafts_in(dir.path()), 0, "sent, it is no draft");
        // Nor does it come back.
        w.rests();
        drop(w);
        assert_eq!(drafts_in(dir.path()), 0);
    }

    #[test]
    fn a_new_threads_draft_is_there_in_the_next_window_too() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        w.win.new_thread(w.project);
        w.update();
        let new = w.win.open().unwrap();
        w.types("an idea");
        // Another thread shown: kept at once.
        w.shows(w.thread);
        w.types("else");
        // Closed before a second went by.
        w.win.save_drafts();
        drop(w);
        let mut w = Window::open(dir.path(), &project, &thread);
        w.shows(w.thread);
        w.enter();
        assert_eq!(w.sent(), Some(("else".into(), 0, 0)));
        w.win.new_thread(w.project);
        w.update();
        assert_eq!(w.win.open(), Some(new));
        w.enter();
        assert_eq!(w.sent(), Some(("an idea".into(), 0, 0)));
    }

    #[test]
    fn a_refused_message_is_a_draft_again() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        w.shows(w.thread);
        w.types("hi");
        w.enter();
        assert!(w.sent().is_some());
        w.says(Event::SendFailed { thread: w.thread, text: "hi".into(), message: "no".into(), images: Vec::new(), files: Vec::new() });
        w.rests();
        drop(w);
        let w = Window::open(dir.path(), &project, &thread);
        assert_eq!(w.win.draft(w.thread).text, "hi");
    }

    #[test]
    fn a_thread_or_project_deleted_takes_its_drafts_along() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        for remove_project in [false, true] {
            w.shows(w.thread);
            w.types("old");
            w.win.new_thread(w.project);
            w.update();
            w.types("new");
            w.rests();
            assert_eq!(drafts_in(dir.path()), 2);
            let gone = |projects: &[&Project]| Event::Sidebar { projects: projects.iter().map(|project| (*project).clone()).collect(), threads: Vec::new(), scratch: None, here: Some(project.machine) };
            if remove_project {
                w.win.remove_project(w.project);
                w.says(gone(&[]));
                assert_eq!(drafts_in(dir.path()), 0);
                assert_eq!(w.win.open(), None, "nor is its new thread shown");
            } else {
                w.win.delete_thread(&kapelle_core::window::computers::Origin::Here, w.thread);
                w.says(gone(&[&project]));
                assert_eq!(drafts_in(dir.path()), 1, "the new thread's is its own");
                w.says(Event::Sidebar { projects: vec![project.clone()], threads: vec![thread.clone()], scratch: None, here: Some(project.machine) });
            }
        }
    }

    #[test]
    fn a_removal_that_is_refused_keeps_the_drafts() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        w.shows(w.thread);
        w.types("old");
        w.win.new_thread(w.project);
        w.update();
        w.types("new");
        w.rests();
        let still = Event::Sidebar { projects: vec![project.clone()], threads: vec![thread.clone()], scratch: None, here: Some(project.machine) };
        w.win.remove_project(w.project);
        w.win.delete_thread(&kapelle_core::window::computers::Origin::Here, w.thread);
        w.says(Event::Problem { message: "It can't be removed.".into() });
        w.says(still.clone());
        assert_eq!(drafts_in(dir.path()), 2);
        // Refused, it isn't waited for: the thread may go another way, its draft with it.
        w.says(Event::Sidebar { projects: vec![project.clone()], threads: Vec::new(), scratch: None, here: Some(project.machine) });
        assert_eq!(drafts_in(dir.path()), 2);
        w.says(still);
        w.shows(w.thread);
        assert_eq!(w.text(), "old");
    }

    #[test]
    fn a_message_refused_while_another_thread_is_shown_is_its_threads_draft() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        w.shows(w.thread);
        w.types("hi");
        w.enter();
        w.types("more");
        w.win.new_thread(w.project);
        w.update();
        let image = PastedImage { media_type: "image/png".into(), data: "iVBO".into() };
        w.says(Event::SendFailed { thread: w.thread, text: "hi".into(), message: "Not connected to PC.".into(), images: vec![image.clone()], files: Vec::new() });
        assert_eq!(w.win.shown.problem.get_untracked(), "Not connected to PC.");
        assert_eq!(w.text(), "", "not in the thread shown");
        // Before what was typed since, and on the disk.
        drop(w);
        let w = Window::open(dir.path(), &project, &thread);
        assert_eq!(w.win.draft(w.thread), crate::shared::drafts::Draft { text: "hi\nmore".into(), images: vec![image], files: Vec::new() });
    }

    impl Window {
        /// The listing asked for since the last asking: its request, and the thread it names.
        fn asked_files(&mut self) -> Vec<(Id, Option<Id>)> {
            std::iter::from_fn(|| self.commands.try_recv().ok()).filter_map(|command| match command {
                Command::ListFiles { request, thread, .. } => Some((request, thread)),
                _ => None,
            }).collect()
        }

        fn files(&mut self, request: Id, paths: &[&str]) {
            self.says(Event::FilesListed { request, paths: paths.iter().map(|path| path.to_string()).collect(), more: false, problem: None });
        }

        fn offers(&self, words: &str) -> bool {
            self.d.ui.borrow().find_text(words).is_some()
        }

        fn key(&mut self, key: Key) {
            self.d.key(&KeyEvent { key, mods: Mods::NONE, text: None, repeat: false });
            self.update();
        }

        fn text(&self) -> String {
            self.win.draft(self.win.open().unwrap()).text
        }
    }

    #[test]
    fn an_at_sign_names_a_file_of_the_project() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        w.shows(w.thread);
        w.types("mail me@example.com");
        assert_eq!(w.asked_files(), [], "an address is none");
        w.types(" see @");
        let asked = w.asked_files();
        assert_eq!(asked.len(), 1);
        w.files(asked[0].0, &["my notes.md", "src/", "src/main.rs"]);
        assert!(w.offers("src/") && !w.offers("src/main.rs"));
        w.types("mai");
        assert!(w.offers("src/main.rs"));
        w.key(Key::Tab);
        assert_eq!(w.text(), "mail me@example.com see @src/main.rs ");
        w.types("and @not");
        w.key(Key::Enter);
        assert_eq!(w.text(), "mail me@example.com see @src/main.rs and @\"my notes.md\" ");
        // One list serves them all, for a while.
        assert_eq!(w.asked_files(), []);
        // A path typed whole, and what is no file, leave Enter to the message.
        w.types("@src/main.rs");
        w.enter();
        assert!(w.sent().is_some());
        w.types("@Override");
        w.enter();
        assert_eq!(w.sent(), Some(("@Override".into(), 0, 0)));
        // So does a folder, with its slash: what is in it is offered after it.
        w.types("look in @src/");
        assert!(w.offers("src/main.rs"));
        w.key(Key::Enter);
        assert_eq!(w.sent(), Some(("look in @src/".into(), 0, 0)));
        w.types("@src/");
        w.key(Key::Down);
        w.key(Key::Enter);
        assert_eq!(w.text(), "@src/main.rs ");
    }

    #[test]
    fn another_projects_files_arent_offered() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        let other = Project { id: Id::new(), title: "Other".into(), ..project.clone() };
        w.says(Event::Sidebar { projects: vec![project.clone(), other.clone()], threads: vec![thread.clone()], scratch: None, here: Some(project.machine) });
        w.shows(w.thread);
        w.types("@");
        let late = w.asked_files()[0].0;
        // The other project is asked about for itself; what comes late for the first is dropped.
        w.win.new_thread(other.id);
        w.update();
        w.types("@");
        let asked = w.asked_files();
        assert_eq!((asked.len(), asked[0].1), (1, None));
        w.files(late, &["old.rs"]);
        assert!(!w.offers("old.rs"));
        w.files(asked[0].0, &["new.rs"]);
        assert!(w.offers("new.rs"));
    }

    #[test]
    fn a_scratch_chat_not_begun_has_no_files() {
        // Its folder isn't made yet: the one above holds the other chats'.
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        let scratch: Project = Project { id: Id::new(), scratch: true, ..project.clone() };
        w.says(Event::Sidebar { projects: vec![project.clone(), scratch.clone()], threads: Vec::new(), scratch: Some(scratch.id), here: Some(project.machine) });
        w.win.new_scratch_chat();
        w.update();
        w.types("@");
        assert_eq!(w.asked_files(), []);
    }

    #[test]
    fn clear_leaves_the_new_threads_draft_alone() {
        let (dir, project, thread) = place();
        let mut w = Window::open(dir.path(), &project, &thread);
        w.win.new_thread(w.project);
        w.update();
        w.types("an idea");
        w.shows(w.thread);
        w.types("/clear");
        w.enter();
        // It leads to the new thread, whose draft is still there; the command isn't one.
        w.enter();
        assert_eq!(w.sent(), Some(("an idea".into(), 0, 0)));
        assert_eq!(w.win.draft(w.thread).text, "");
    }

    #[test]
    fn tokens_are_said_short() {
        assert_eq!(tokens(950), "950");
        assert_eq!(tokens(62_400), "62k");
        assert_eq!(tokens(1_234_567), "1.2M");
    }

    #[test]
    fn slash_offers_what_begins_with_what_is_typed() {
        let command = |name: &str, hint: &str| (name.to_string(), hint.to_string(), "does a thing".to_string());
        let commands = vec![command("compact", ""), command("recompile", "<what>"), command("config", ""), command("compact", "")];
        let offered = slash(commands.clone(), "/co", 3).unwrap();
        assert_eq!(offered.range, 0..3);
        let labels: Vec<&str> = offered.items.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["/compact", "/config", "/recompile"], "beginning with it by name, then holding it; once each");
        assert!(offered.items[0].acts, "no argument: Enter sends it");
        assert!(!offered.items[2].acts && offered.items[2].hint == "<what>");
        assert!(slash(commands.clone(), "hello /co", 9).is_none(), "only a first word");
        assert!(slash(commands, "/compact more", 12).is_none(), "the caret past the first word");
    }
}
