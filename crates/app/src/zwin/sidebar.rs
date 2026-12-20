//! The sidebar: what is working, then the projects with their threads, each project's settled
//! ones folded away; a field narrowing them, and a profile picker when there are several.

use kapelle_core::protocol::Command;
use kapelle_core::window::sidebar::{SideKind, SideRow};
use zax::reactive::{signal, untrack};
use zax::{AnyView, Icon, MenuItem, Signal, Status, Theme, View, ViewExt, button, column, for_rows, icon, icon_button, item, radius, rich, row, scroll, select, space, span, state_mark, switch, text, text_input};

use super::parts::{COLOUR_NAMES, MORE, confirm, letter_tile, nothing, rename_field, tinted, when};
use super::state::{Page, Shared};
use crate::ui::id;

/// The sidebar's width, logical pixels.
const WIDTH: f32 = 288.0;

pub fn sidebar(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let filter = win.shown.filter;
    {
        let win = win.clone();
        zax::reactive::effect(move || {
            filter.with(|_| ());
            untrack(|| win.refresh_sidebar());
        });
    }
    let new_chat = {
        let win = win.clone();
        icon_button(Icon::Plus).small().on_click(move || win.new_scratch_chat()).tooltip("New scratch chat (Ctrl+Shift+N)")
    };
    let hide = {
        let win = win.clone();
        icon_button(Icon::PanelLeft).small().on_click(move || win.set_sidebar_hidden(true)).tooltip("Hide the sidebar (Ctrl+B)")
    };
    let asked = win.shown.filter_asked;
    let search = text_input().value(filter).placeholder("Filter threads (Ctrl+K)").autofocus(move || asked.get() > 0).grow(1.0).min_width(0.0);
    let head = row((search, new_chat, hide)).gap(space::XS).align_center().padding_xy(space::S, space::S);
    let rows = win.shown.sidebar;
    let list = {
        let win = win.clone();
        let theme = theme.clone();
        scroll(for_rows(rows, move |row| side_row(win.clone(), &theme, row)).padding_xy(space::S, space::XS).gap(2.0)).grow(1.0)
    };
    // Only while the list is empty: hidden, it would keep its room above the footer.
    let empty = {
        let filter = win.shown.filter;
        when(move || rows.len() == 0, move || {
            column((text(move || if filter.get().trim().is_empty() { "No projects yet: add one below." } else { "No threads match" }).dim(),)).padding(space::L)
        })
    };
    column((head, profiles(win.clone()), list, empty, footer(win.clone()))).width(WIDTH).grow(1.0).background(theme.surface).border(1.0, theme.border)
}

/// The profile shown, picked from those there are: only with two or more.
fn profiles(win: Shared) -> impl View + use<> {
    let listed = win.shown.profiles;
    let names = move || listed.with(|profiles| profiles.iter().map(|profile| if profile.waiting > 0 { format!("{} · {} waiting", profile.name, profile.waiting) } else { profile.name.clone() }).collect::<Vec<_>>());
    switch(names, move |names| {
        if names.len() < 2 {
            return nothing();
        }
        let shown = win.shown.profile.get_untracked();
        let at = listed.with_untracked(|profiles| profiles.iter().position(|profile| Some(profile.id) == shown)).unwrap_or(0);
        let index = signal(at);
        let win = win.clone();
        zax::reactive::effect(move || {
            let at = index.get();
            let wanted = listed.with_untracked(|profiles| profiles.get(at).map(|profile| profile.id));
            if let Some(profile) = wanted {
                untrack(|| win.show_profile(profile));
            }
        });
        AnyView::new(column((select(names, index).small(),)).padding_xy(space::S, 0.0))
    })
}

fn footer(win: Shared) -> impl View + use<> {
    let counts = win.shown.counts;
    let said = move || match counts.get() {
        (0, 0) => String::new(),
        (working, 0) => format!("{working} working"),
        (0, waiting) => format!("{waiting} waiting for you"),
        (working, waiting) => format!("{working} working · {waiting} waiting for you"),
    };
    let adding = signal(false);
    let add = {
        let win = win.clone();
        let items = move || {
            let mut items = Vec::new();
            let here = win.clone();
            items.push(item("On this computer…").on_select(move || here.pick_local_folder()));
            for machine in win.shown.machines.get_untracked() {
                let there = win.clone();
                let name = machine.name.clone();
                items.push(item(format!("On {}…", machine.name)).on_select(move || there.show_page(Page::RemoteFolder { machine: name.clone() })));
            }
            items.push(MenuItem::separator());
            let import = win.clone();
            items.push(item("Import from T3 Code…").on_select(move || import.show_page(Page::Import)));
            items
        };
        button("Add project").small().ghost().icon(Icon::Plus).on_click(move || adding.set(true)).menu(adding, items)
    };
    let settings = {
        let win = win.clone();
        icon_button(Icon::Settings).small().on_click(move || win.show_page(Page::Settings)).tooltip("Settings (Ctrl+,)")
    };
    column((
        row((add, column(()).grow(1.0), settings)).gap(space::XS).align_center(),
        super::usage::meter(win.clone()),
        text(said).dim().size(12.0),
    ))
    .gap(space::XS)
    .padding_xy(space::S, space::S)
}

/// One row of the sidebar: a header, a project, or a thread.
fn side_row(win: Shared, theme: &Theme, side: Signal<SideRow>) -> impl View + use<> {
    let theme = theme.clone();
    switch(move || side.with(|row| row.kind), move |kind| match kind {
        SideKind::WorkingHeader => AnyView::new(header("Working", &theme)),
        SideKind::SettledHeader => AnyView::new(settled_header(win.clone(), &theme, side)),
        SideKind::Project => AnyView::new(project_row(win.clone(), &theme, side)),
        SideKind::Working | SideKind::Thread | SideKind::Settled => AnyView::new(thread_row(win.clone(), &theme, side, kind)),
    })
}

fn header(title: &'static str, theme: &Theme) -> impl View + use<> {
    column((rich(vec![span(title).weight(600)]).size(theme.type_scale.caption).color(theme.text_dim),)).padding_xy(space::S, space::S)
}

fn settled_header(win: Shared, theme: &Theme, side: Signal<SideRow>) -> impl View + use<> {
    let open = move || side.with(|row| row.open);
    let hovered = signal(false);
    let inner = row((
        icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).rotation(move || if open() { 90.0f32 } else { 0.0f32 }),
        text(move || side.with(|row| format!("Settled ({})", row.count))).dim().size(theme.type_scale.small.size),
    ))
    .gap(space::XS)
    .align_center()
    .padding_xy(space::L + space::S, space::XS)
    .on_click(move || win.toggle_fold(&side.with_untracked(|row| row.id.clone())));
    tinted(theme, inner, || false, hovered)
}

fn project_row(win: Shared, theme: &Theme, side: Signal<SideRow>) -> impl View + use<> {
    let hovered = signal(false);
    let menu_open = signal(false);
    let renaming = signal(false);
    let removing = signal(false);
    let open = move || side.with(|row| row.open);
    let tile = letter_tile(theme, move || side.with(|row| row.title.clone()), move || side.with(|row| row.color), 18.0);
    let title = {
        let win = win.clone();
        switch(move || renaming.get(), move |editing| {
            if editing {
                let win = win.clone();
                let start = side.with_untracked(|row| row.title.clone());
                AnyView::new(rename_field(start, move |title| {
                    renaming.set(false);
                    if let (Some(title), Some(project)) = (title.filter(|title| !title.trim().is_empty()), id(&side.with_untracked(|row| row.project.clone()))) {
                        win.send(Command::RenameProject { project, title });
                    }
                }))
            } else {
                AnyView::new(rich(move || vec![span(side.with(|row| row.title.clone())).weight(600)]).elide())
            }
        })
        .grow(1.0)
        .min_width(0.0)
    };
    let machine = text(move || side.with(|row| if row.machine.is_empty() { String::new() } else if row.away { format!("{} · away", row.machine) } else { row.machine.clone() }))
        .dim()
        .size(theme.type_scale.caption.size);
    let new_thread = {
        let win = win.clone();
        icon_button(Icon::Plus)
            .small()
            .on_click(move || {
                if let Some(project) = id(&side.with_untracked(|row| row.project.clone())) {
                    win.new_thread(project);
                }
            })
            .tooltip("New thread")
            .visible(move || hovered.get() || menu_open.get())
    };
    let more = {
        let menu_win = win.clone();
        let items = move || {
            let win = menu_win.clone();
            let project = id(&side.with_untracked(|row| row.project.clone()));
            let colour_now = side.with_untracked(|row| row.color);
            let mut items: Vec<MenuItem> = Vec::new();
            let w = win.clone();
            items.push(item("New thread").icon(Icon::Plus).on_select(move || {
                if let Some(project) = project {
                    w.new_thread(project);
                }
            }));
            items.push(item("Rename").on_select(move || renaming.set(true)));
            items.push(MenuItem::separator());
            for (index, name) in COLOUR_NAMES.iter().enumerate() {
                let w = win.clone();
                items.push(item(*name).checked(colour_now == index as i32).on_select(move || {
                    if let Some(project) = project {
                        w.send(Command::SetProjectColor { project, color: index as u8 });
                    }
                }));
            }
            items.push(MenuItem::separator());
            items.push(item("Remove…").on_select(move || removing.set(true)));
            items
        };
        let button = icon_button(MORE).small().on_click(move || menu_open.set(true)).menu(menu_open, items).visible(move || hovered.get() || menu_open.get() || removing.get());
        let win = win.clone();
        let question = move || side.with(|row| format!("Remove {} from Kapelle? Its threads go with it; nothing in its folder is touched.", row.title));
        confirm(button, removing, question, "Remove", move || {
            if let Some(project) = id(&side.with_untracked(|row| row.project.clone())) {
                win.send(Command::RemoveProject { project });
            }
        })
    };
    let chevron = icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).rotation(move || if open() { 90.0f32 } else { 0.0f32 });
    let inner = row((chevron, tile, title, machine, new_thread, more)).gap(space::S).align_center().padding_xy(space::XS, 2.0).height(32.0);
    let toggle = win.clone();
    let inner = inner.on_click(move || toggle.toggle_fold(&side.with_untracked(|row| row.id.clone())));
    column((tinted(theme, inner, || false, hovered),)).padding_xy(0.0, 0.0)
}

fn thread_row(win: Shared, theme: &Theme, side: Signal<SideRow>, kind: SideKind) -> impl View + use<> {
    let hovered = signal(false);
    let menu_open = signal(false);
    let renaming = signal(false);
    let deleting = signal(false);
    let selected = {
        let thread = win.shown.thread;
        move || {
            let open = thread.with(|shown| shown.id);
            side.with(|row| open.is_some_and(|open| open.to_string() == row.thread))
        }
    };
    let status = move || {
        side.with(|row| match (row.kind, row.needs_user, row.failed) {
            (_, true, _) => Status::NeedsYou,
            (_, _, true) => Status::Failed,
            (SideKind::Working, ..) => Status::Running,
            _ => Status::Done,
        })
    };
    let shows_mark = move || side.with(|row| row.kind == SideKind::Working || row.needs_user || row.failed);
    let mark = column((state_mark(status),)).width(16.0).visible(shows_mark).align_center();
    let title = {
        let win = win.clone();
        let dim = theme.text_dim;
        let body = theme.text;
        switch(move || renaming.get(), move |editing| {
            if editing {
                let win = win.clone();
                let start = side.with_untracked(|row| row.title.clone());
                AnyView::new(rename_field(start, move |title| {
                    renaming.set(false);
                    if let (Some(title), Some(thread)) = (title.filter(|title| !title.trim().is_empty()), id(&side.with_untracked(|row| row.thread.clone()))) {
                        win.send(Command::RenameThread { thread, title });
                    }
                }))
            } else {
                let line = rich(move || vec![span(side.with(|row| row.title.clone()))]).elide().color(move || if kind == SideKind::Settled { dim } else { body });
                let under = rich(move || {
                    side.with(|row| {
                        let said = if row.detail.is_empty() { row.project_title.clone() } else { format!("{} · {}", row.project_title, row.detail) };
                        vec![span(said)]
                    })
                })
                .elide()
                .size(zax::TypeSize { size: 12.0, line: 16.0 })
                .color(dim)
                .visible(move || kind == SideKind::Working);
                if kind == SideKind::Working { AnyView::new(column((line, under)).min_width(0.0)) } else { AnyView::new(column((line,)).min_width(0.0)) }
            }
        })
        .grow(1.0)
        .min_width(0.0)
    };
    let more = {
        let menu_win = win.clone();
        let items = move || {
            let win = menu_win.clone();
            let thread = id(&side.with_untracked(|row| row.thread.clone()));
            let settled = side.with_untracked(|row| row.kind == SideKind::Settled);
            let (w1, w2) = (win.clone(), win.clone());
            vec![
                item("Rename").on_select(move || renaming.set(true)),
                item("Regenerate title").icon(Icon::Sparkles).on_select(move || {
                    if let Some(thread) = thread {
                        w1.send(Command::RegenerateTitle { thread });
                    }
                }),
                item(if settled { "Un-settle" } else { "Settle" }).on_select(move || {
                    if let Some(thread) = thread {
                        w2.send(if settled { Command::Unsettle { thread } } else { Command::Settle { thread } });
                    }
                }),
                MenuItem::separator(),
                item("Delete…").on_select(move || deleting.set(true)),
            ]
        };
        let button = icon_button(MORE).small().on_click(move || menu_open.set(true)).menu(menu_open, items).visible(move || hovered.get() || menu_open.get() || deleting.get());
        let win = win.clone();
        let question = move || side.with(|row| format!("Delete “{}”? Its conversation is gone for good.", row.title));
        confirm(button, deleting, question, "Delete", move || {
            if let Some(thread) = id(&side.with_untracked(|row| row.thread.clone())) {
                win.delete_thread(thread);
            }
        })
    };
    let indent = if kind == SideKind::Working { space::XS } else { space::L + space::S };
    let opener = win.clone();
    let inner = row((mark, title, more))
        .gap(space::S)
        .align_center()
        .padding_xy(indent, space::XS)
        .on_click(move || {
            if let Some(thread) = id(&side.with_untracked(|row| row.thread.clone())) {
                opener.pick_thread(thread);
            }
        });
    tinted(theme, inner, selected, hovered).radius(radius::SMALL)
}

/// A button that does nothing yet, saying where the Qt window has it.
#[allow(dead_code)]
fn later(label: &'static str) -> impl View {
    button(label).ghost().small().enabled(false)
}
