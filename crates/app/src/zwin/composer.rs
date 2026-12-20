//! Writing to the open thread: the composer on its raised card, the files it holds above the
//! text, the paperclip and the model picker under it, the send button (a stop button while the
//! agent works and nothing is typed), and above the card the secrets the agent waits for and what
//! it runs in the background. Enter sends, Shift+Enter breaks the line, `/` offers commands. What
//! was typed and attached is kept per thread while Kapelle runs.
//!
//! zax pastes text only: an image on the clipboard isn't pasted (attach it as a file instead).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use kapelle_core::attachments::attached;
use kapelle_core::model::{AttachedFile, Id, ModelChoice, PastedImage, PermissionMode};
use kapelle_core::protocol::SecretAsk;
use zax::reactive::{effect, signal, untrack};
use zax::style::StyleRun;
use zax::{AnyView, Color, Icon, Key, MenuItem, Mods, Signal, Suggestions, Theme, View, ViewExt, button, chip, column, elapsed, icon, icon_button, item, radius, rich, row, space, span, spinner, suggestion, switch, text, text_area, text_input};

use super::parts::when;
use super::state::{Page, Shared};

/// The most base64 one message holds, images and files together, so that it fits in one frame
/// to a remote Kapelle (16 MiB) with one file of the 10 MiB a file may have.
const MAX_ATTACHED_DATA: usize = 14 * 1024 * 1024;

/// What the composer holds besides its text: images and files.
type Held = (Vec<PastedImage>, Vec<AttachedFile>);

pub fn composer(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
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
        }
    });

    // Each thread keeps what was typed and attached for it.
    {
        let win = win.clone();
        let hold = hold.clone();
        let last: Rc<Cell<Option<Id>>> = Rc::default();
        let held: Rc<RefCell<HashMap<Id, Held>>> = Rc::default();
        effect(move || {
            let now = thread.with(|shown| shown.id);
            untrack(|| {
                if last.get() == now {
                    return;
                }
                if let Some(old) = last.get() {
                    win.keep_draft(old, draft.get_untracked());
                    let kept = (images.get_untracked(), files.get_untracked());
                    if kept.0.is_empty() && kept.1.is_empty() {
                        held.borrow_mut().remove(&old);
                    } else {
                        held.borrow_mut().insert(old, kept);
                    }
                }
                draft.set(now.map(|id| win.draft(id)).unwrap_or_default());
                let (kept_images, kept_files) = now.and_then(|id| held.borrow_mut().remove(&id)).unwrap_or_default();
                images.set(kept_images);
                files.set(kept_files);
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
    // A message that wasn't taken comes back.
    {
        let refill = win.shown.refill;
        effect(move || {
            let (n, text, said) = refill.get();
            if n == 0 {
                return;
            }
            untrack(|| {
                if !text.is_empty() {
                    draft.set(text);
                }
                message.set(said);
            });
        });
    }

    let send = {
        let win = win.clone();
        Rc::new(move || {
            let text = draft.get_untracked();
            let (held_images, held_files) = (images.get_untracked(), files.get_untracked());
            if text.trim().is_empty() && held_images.is_empty() && held_files.is_empty() {
                return;
            }
            match win.send_message(text, held_images, held_files) {
                Ok(()) => {
                    draft.set(String::new());
                    images.set(Vec::new());
                    files.set(Vec::new());
                    message.set(String::new());
                    if let Some(thread) = win.open() {
                        win.keep_draft(thread, String::new());
                    }
                }
                Err(said) => message.set(said),
            }
        })
    };

    let placeholder = {
        let win = win.clone();
        move || {
            let picked = win.shown.picked.get();
            let providers = win.shown.providers.get();
            let name = picked.and_then(|(model, _)| providers.iter().find(|p| p.id == model.provider).map(|p| p.name.clone())).unwrap_or_else(|| "the agent".into());
            format!("Message {name}… (/ for commands)")
        }
    };
    let suggest = {
        let commands = win.shown.commands;
        move |text: &str, caret: usize| slash(commands.with_untracked(|commands| commands.iter().map(|c| (c.name.clone(), c.description.clone())).collect()), text, caret)
    };
    let enter = send.clone();
    // The keyboard comes to it when another thread opens, and when the chat is back from a page;
    // not on each change of the thread's state (it would take the keyboard from elsewhere).
    let opened = signal(None);
    effect(move || opened.set(thread.with(|shown| shown.id)));
    let page = win.shown.page;
    let take_keys = move || {
        opened.get();
        page.with(|page| *page == super::state::Page::Chat)
    };
    let field = text_area()
        .value(draft)
        .placeholder(placeholder)
        .autofocus(take_keys)
        .max_lines(12)
        .styling(styling)
        .suggest(suggest)
        .on_key(move |ev| {
            if ev.key == Key::Enter && ev.mods == Mods::NONE {
                enter();
                return true;
            }
            false
        })
        .on_paste_image({
            let win = win.clone();
            move |_, bytes| paste_image(&win, bytes)
        })
        .min_width(0.0);

    let working = move || thread.with(|shown| shown.state == "working");
    let send_button = {
        let win = win.clone();
        let send = send.clone();
        let theme = theme.clone();
        let empty = move || draft.with(|text| text.trim().is_empty()) && images.with(Vec::is_empty) && files.with(Vec::is_empty);
        let stop = move || working() && empty();
        let hovered = signal(false);
        let (accent, on_accent, faint) = (theme.accent, theme.on_accent, theme.text_faint);
        let glyph = switch(stop, move |stop| icon(if stop { Icon::Square } else { Icon::ArrowUp }).size(16.0).color(on_accent));
        column((glyph,))
            .size(32.0, 32.0)
            .radius(radius::FULL)
            .align_center()
            .justify_center()
            .background(move || if !stop() && empty() { faint } else { brighten(accent, hovered.get()) })
            .hovered(hovered)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || if stop() { win.stop() } else { send() })
            .tooltip(move || if stop() { "Stop (the agent's turn ends)".to_string() } else { "Send (Enter)".to_string() })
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
        icon_button(Icon::Paperclip).small().on_click(move || pick_files(&win)).tooltip("Attach files")
    };
    let bar = row((attach, picker(win.clone(), &theme, models_open), column(()).grow(1.0), context_meter(win.clone(), &theme), send_button)).gap(space::XS).align_center();
    let card = column((held(images, files), field, bar)).gap(space::XS).padding(space::S).background(theme.raised).radius(radius::LARGE).shadow(theme.shadow_rest).border(1.0, theme.border);

    let read_only = move || thread.with(|shown| shown.read_only.clone());
    let body = switch(move || (thread.with(|shown| shown.id.is_some()), read_only()), move |(open, reason)| {
        if !open {
            return AnyView::new(column(()));
        }
        if !reason.is_empty() {
            return AnyView::new(column((text(reason).dim(),)).padding(space::M).background(super::theme_now().sunken).radius(radius::MEDIUM));
        }
        AnyView::new(column(()))
    });
    let negative = theme.negative;
    let small = theme.type_scale.small.size;
    let said = when(move || !message.get().is_empty(), move || column((text(move || message.get()).color(negative).size(small),)).padding_xy(space::XS, space::XS));
    let shows_card = move || thread.with(|shown| shown.id.is_some() && shown.read_only.is_empty());
    column((secrets(win.clone(), draft), super::machines::jobs_strip(win.clone()), background(win.clone(), &theme), said, body, column((card,)).visible(shows_card)))
        .padding_xy(space::XL, space::M)
}

/// How much of the model's context the thread fills: a bar and `62k / 200k`, amber from 70%,
/// red from 90%; nothing until it is known.
fn context_meter(win: Shared, theme: &Theme) -> impl View + use<> {
    let thread = win.shown.thread;
    let theme = theme.clone();
    switch(move || thread.with(|shown| shown.context), move |context| {
        let Some((used, window)) = context else { return AnyView::new(column(())) };
        let share = (used as f32 / window as f32).min(1.0);
        let tint = if share >= 0.9 { theme.negative } else if share >= 0.7 { theme.warning } else { theme.text_faint };
        let [r, g, b, _] = theme.text_faint;
        let bar = column((column(()).layout(move |s| s.size.width = zax::taffy::Dimension::percent(share)).height(6.0).radius(3.0).background(tint),))
            .width(48.0)
            .height(6.0)
            .radius(3.0)
            .background([r, g, b, 0.3]);
        let said = format!("Context: {used} of {window} tokens ({}%)", (share * 100.0).round());
        AnyView::new(row((bar, text(format!("{} / {}", tokens(used), tokens(window))).size(theme.type_scale.small.size).color(tint))).gap(space::S).align_center().padding_xy(space::S, 0.0).tooltip(said))
    })
}

/// A count of tokens, short: `950`, `62k`, `1.2M`.
fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{}k", (n as f64 / 1000.0).round()),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// The accent, lighter under the pointer.
fn brighten(colour: Color, on: bool) -> Color {
    if !on {
        return colour;
    }
    let [r, g, b, a] = colour;
    [r + (1.0 - r) * 0.12, g + (1.0 - g) * 0.12, b + (1.0 - b) * 0.12, a]
}

/// The composer's Markdown, styled as it is typed (`kapelle_core::composer_style`).
fn styling(text: &str) -> Vec<StyleRun> {
    kapelle_core::composer_style::runs(text).into_iter().map(|run| StyleRun { range: run.start as usize..run.end as usize, flags: run.flags }).collect()
}

/// The commands Kapelle carries out itself, beside the agent's.
const OWN: [(&str, &str); 4] = [("model", "pick another model"), ("effort", "set the model's effort"), ("clear", "start a new thread in this project"), ("rename", "rename this thread")];

/// While the caret is in a first word that starts with `/`, the commands that begin with what
/// follows it.
fn slash(commands: Vec<(String, String)>, text: &str, caret: usize) -> Option<Suggestions> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    if !text.starts_with('/') || caret < 1 || caret > end {
        return None;
    }
    let query = text[1..end].to_lowercase();
    let own = OWN.iter().map(|(name, said)| (name.to_string(), said.to_string()));
    let mut items: Vec<(String, String)> = own.chain(commands).filter(|(name, _)| name.to_lowercase().starts_with(&query)).collect();
    items.dedup_by(|a, b| a.0 == b.0);
    let items = items.into_iter().map(|(name, said)| suggestion(format!("/{name}")).detail(said).insert(format!("/{name} "))).collect();
    Some(Suggestions { range: 0..end, items })
}

/// The images and files the message holds, a chip each, above its text.
fn held(images: Signal<Vec<PastedImage>>, files: Signal<Vec<AttachedFile>>) -> impl View + use<> {
    let names = move || {
        let mut chips: Vec<(bool, usize, String)> = Vec::new();
        images.with(|images| {
            for (n, image) in images.iter().enumerate() {
                let kind = image.media_type.strip_prefix("image/").unwrap_or(&image.media_type).to_uppercase();
                chips.push((true, n, format!("Image {} · {kind} · {}", n + 1, attached::size_text(decoded_size(&image.data)))));
            }
        });
        files.with(|files| {
            for (n, file) in files.iter().enumerate() {
                chips.push((false, n, format!("{} · {}", file.name, attached::size_text(decoded_size(&file.data)))));
            }
        });
        chips
    };
    switch(names, move |chips| {
        if chips.is_empty() {
            return AnyView::new(column(()));
        }
        let chips: Vec<AnyView> = chips
            .into_iter()
            .map(|(image, n, label)| {
                let remove = move || {
                    if image {
                        images.update(|held| drop(held.remove(n)));
                    } else {
                        files.update(|held| drop(held.remove(n)));
                    }
                };
                AnyView::new(chip(label).icon(if image { Icon::File } else { Icon::Paperclip }).on_remove(remove))
            })
            .collect();
        AnyView::new(row(chips).gap(space::XS).padding_xy(space::XS, space::XS).layout(|s| s.flex_wrap = zax::taffy::FlexWrap::Wrap))
    })
}

/// How many bytes `data`, in base64, holds.
fn decoded_size(data: &str) -> u64 {
    let padding = data.bytes().rev().take_while(|byte| *byte == b'=').count();
    (data.len() / 4 * 3).saturating_sub(padding) as u64
}

/// Files read for a message (`ui::attach_paths`'s rules): images as if pasted, other files
/// whole; and what couldn't be, a line each.
fn read_paths(paths: Vec<PathBuf>) -> (Vec<PastedImage>, Vec<AttachedFile>, String) {
    let mut read = crate::ui::attach_paths(paths, crate::clipboard::image_file);
    let problem = read["problem"].as_str().unwrap_or_default().to_string();
    (crate::ui::pasted_images(read["images"].take()), crate::ui::attached_files(read["files"].take()), problem)
}

/// Asks for files on this computer (Plasma's dialog, else GTK's) and reads them, away from the
/// window's thread; they join the message (`Win::attach`).
/// An image pasted (Ctrl+V on a clipboard holding a screenshot, say) joins the message, encoded
/// as an attached image file is: scaled to 2000 pixels at most, a PNG, or a JPEG when that's too
/// heavy. Encoding a large one takes a moment, so it is done on a thread of its own.
fn paste_image(win: &Shared, bytes: Vec<u8>) {
    let Some(sender) = win.files_picked.borrow().clone() else { return };
    std::thread::spawn(move || {
        let held = match crate::clipboard::image_bytes(&bytes) {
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
fn secrets(win: Shared, draft: Signal<String>) -> impl View + use<> {
    let asks = win.shown.secrets;
    let thread = win.shown.thread;
    let page = win.shown.page;
    // The thread and the asks the cards were last made for.
    let seen: Rc<RefCell<(Option<Id>, Vec<Id>)>> = Rc::default();
    switch(move || asks.get(), move |asks: Vec<SecretAsk>| {
        let now = thread.with_untracked(|shown| shown.id);
        let free = draft.with_untracked(String::is_empty) && page.with_untracked(|page| *page == Page::Chat);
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
            return AnyView::new(column(()));
        }
        let theme = super::theme_now();
        let cards: Vec<AnyView> = asks.into_iter().enumerate().map(|(n, ask)| AnyView::new(secret_card(&win, &theme, ask, focus == Some(n)))).collect();
        AnyView::new(column(cards).gap(space::S).padding_xy(0.0, space::XS))
    })
}

fn secret_card(win: &Shared, theme: &Theme, ask: SecretAsk, focus: bool) -> impl View + use<> {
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
        text_input()
            .password()
            .value(value)
            .placeholder(ask.placeholder.clone().unwrap_or_default())
            .autofocus(focus)
            .on_key(move |ev| {
                if ev.key == Key::Enter && ev.mods == Mods::NONE {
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
    .background(theme.raised)
    .radius(radius::LARGE)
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
                let tool: AnyView = if task.last_tool.is_empty() { AnyView::new(column(())) } else { AnyView::new(rich(vec![span(task.last_tool.clone()).mono()]).size(small).color(theme.text_dim).elide()) };
                let since = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(task.started_at).unwrap_or(0));
                let stop: AnyView = if task.kind == "task" {
                    let (win, id) = (win.clone(), task.id.clone());
                    AnyView::new(icon_button(Icon::Square).small().on_click(move || win.stop_task(&id)).tooltip("Stop the task"))
                } else {
                    AnyView::new(column(()))
                };
                let win = win.clone();
                let (kind_name, id, item) = (task.kind.clone(), task.id.clone(), task.item);
                let opens = kind_name == "task" || (kind_name == "subagent" && item.is_some());
                let line = row((mark, kind, label, tool, elapsed(since, true).size(small), stop)).gap(space::S).align_center().padding_xy(space::S, space::XS);
                if !opens {
                    return AnyView::new(line);
                }
                AnyView::new(
                    line.cursor(zax::CursorShape::Pointer)
                        .on_click(move || match (kind_name.as_str(), item) {
                            ("subagent", Some(item)) => win.open_subagent(&item.to_string()),
                            ("task", _) => {
                                if let Some(task) = crate::ui::id(&id) {
                                    win.pick_thread(task);
                                }
                            }
                            _ => {}
                        })
                        .tooltip("Show what the subagent did"),
                )
            })
            .collect();
        if tasks.is_empty() {
            return AnyView::new(column(()));
        }
        AnyView::new(column((column(lines).gap(2.0).background(theme.sunken).radius(radius::MEDIUM),)).padding_xy(0.0, space::XS))
    })
}

/// The model picker, as the Qt window's: the agent (its logo and name), then its model, each of
/// the model's options (its effort), and how much it may do without asking, each a button
/// opening a menu. Another agent picked takes the model last picked for it here, else its first.
fn picker(win: Shared, theme: &Theme, models_open: Signal<bool>) -> impl View + use<> {
    let picked = win.shown.picked;
    let providers = win.shown.providers;
    let theme = theme.clone();
    // The model last picked per agent, while the window is open.
    let last: Rc<std::cell::RefCell<std::collections::HashMap<String, String>>> = Rc::default();
    switch(move || (picked.get(), providers.get()), move |(choice, providers)| {
        let Some((choice, mode)) = choice else { return AnyView::new(column(())) };
        last.borrow_mut().insert(choice.provider.clone(), choice.model.clone());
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
        parts.push(AnyView::new(agent_button(&theme, &choice.provider, name, agent_items).tooltip(account)));

        // Its model.
        let model_items = {
            let (win, provider, choice) = (win.clone(), provider.clone(), choice.clone());
            move || {
                let Some(provider) = &provider else { return Vec::new() };
                provider
                    .models
                    .iter()
                    .map(|each| {
                        let next = ModelChoice { provider: provider.id.clone(), model: each.id.clone(), options: options_for(each, &choice) };
                        let win = win.clone();
                        item(each.name.clone()).checked(each.id == choice.model).enabled(provider.available).on_select(move || win.pick(next.clone(), mode))
                    })
                    .collect()
            }
        };
        let label = model.as_ref().map_or_else(|| choice.model.clone(), |m| m.name.clone());
        let about = model.as_ref().map(|m| m.description.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| "The model".to_string());
        parts.push(AnyView::new(menu_button(&theme, label, models_open, model_items).tooltip(about)));

        // The model's options, each by its value.
        if let Some(model) = &model {
            for option in &model.options {
                let now = choice.options.get(&option.id).cloned().or_else(|| option.default.clone()).unwrap_or_default();
                let (win, choice, option) = (win.clone(), choice.clone(), option.clone());
                let label = if now.is_empty() { option.name.clone() } else { now.clone() };
                let name = option.name.clone();
                parts.push(AnyView::new(
                    menu_button(&theme, label, signal(false), move || {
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
            parts.push(AnyView::new(
                button(mode_name(mode))
                    .small()
                    .ghost()
                    .icon(Icon::Shield)
                    .icon_end(Icon::ChevronDown)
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
        AnyView::new(row(parts).gap(space::XS).align_center())
    })
}

/// The options a model is picked with: what is picked now where the model has it, else its
/// default or first value.
fn options_for(model: &kapelle_core::model::ModelInfo, now: &ModelChoice) -> std::collections::BTreeMap<String, String> {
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
fn agent_button<I: Fn() -> Vec<MenuItem> + 'static>(theme: &Theme, provider: &str, name: String, items: I) -> impl View + use<I> {
    let open = signal(false);
    let hovered = signal(false);
    let logo: AnyView = match super::logos::logo(provider) {
        Some((glyph, colour)) => AnyView::new(icon(glyph).size(16.0).color(colour)),
        None => AnyView::new(icon(Icon::Sparkles).size(16.0).color(theme.text_dim)),
    };
    let (hover, clear) = (theme.hover, [0.0; 4]);
    row((logo, text(name).size(theme.type_scale.small.size), icon(Icon::ChevronDown).size(14.0).color(theme.text_dim)))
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
fn menu_button<I: Fn() -> Vec<MenuItem> + 'static>(theme: &Theme, label: String, open: Signal<bool>, items: I) -> impl View + use<I> {
    let _ = theme;
    button(label).small().ghost().icon_end(Icon::ChevronDown).on_click(move || open.set(true)).menu(open, items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_said_short() {
        assert_eq!(tokens(950), "950");
        assert_eq!(tokens(62_400), "62k");
        assert_eq!(tokens(1_234_567), "1.2M");
    }

    #[test]
    fn slash_offers_what_begins_with_what_is_typed() {
        let commands = vec![("compact".to_string(), "summarize".to_string())];
        let offered = slash(commands.clone(), "/co", 3).unwrap();
        assert_eq!(offered.range, 0..3);
        assert_eq!(offered.items.len(), 1);
        assert!(slash(commands.clone(), "hello /co", 9).is_none(), "only a first word");
        assert!(slash(commands, "/compact more", 12).is_none(), "the caret past the first word");
    }
}
