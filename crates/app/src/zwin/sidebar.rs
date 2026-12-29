//! The sidebar: the profile shown (and chats waiting in the others) when
//! there are several, a field narrowing the threads (by their titles, or by what was said in them
//! too: `search`), what is working, then the projects with
//! their threads, each project's settled ones folded away; at its foot the usage meter, Add
//! project and Settings. A row's menu opens on its ⋯ button or a right press.

use std::time::Duration;

use kapelle_core::model::Id;
use kapelle_core::protocol::Command;
use kapelle_core::window::computers::{Origin, Reach};
use kapelle_core::window::sidebar::{SideKind, SideRow};
use zax::reactive::{effect, signal, untrack};
use zax::{AnyView, Color, FieldControl, Icon, MenuItem, Signal, Theme, TypeSize, View, ViewExt, button, column, for_rows, icon, icon_button, item, radius, rich, row, scroll, separator, space, span, spinner, switch, text, text_input};

use super::dialogs::Ask;
use super::import::Tick;
use super::parts::{COLOUR_NAMES, FOOTER_HEIGHT, GRID, HEADER_HEIGHT, MORE, Pad, bar, compact_input, letter_tile, nothing, rename_field, status_pill, tile_colour, typo, when};
use super::state::{Page, Shared};
use crate::shared::threads::id;

/// The sidebar's width at first, logical pixels (16 grid units).
pub const WIDTH: f32 = 16.0 * GRID;
/// The narrowest it is dragged to (10 grid units).
pub const NARROWEST: f32 = 10.0 * GRID;
/// The rail for a project's threads, a pixel wide, down from the middle of its 12 px chevron.
const RAIL_X: f32 = space::S + 6.0 - 0.5;
/// Where the rows under a project begin: their text is under its tile.
const CHILD_X: f32 = 20.0;

/// How long after the last key the messages are searched, and how long an answer is waited for (an
/// older Kapelle on a paired computer gives none).
const SEARCH_REST: Duration = Duration::from_millis(200);
const SEARCH_WAIT: Duration = Duration::from_secs(3);

/// A compact square ghost icon button for dense sidebar rows so row actions never inflate line
/// height or waste horizontal room.
fn micro_button(glyph: Icon, theme: &Theme) -> impl View + use<> {
    let hovered = signal(false);
    let pressed = signal(false);
    let (hover, press, clear) = (theme.hover, theme.pressed, [0.0f32; 4]);
    row((icon(glyph).size(14.0).color(theme.text_dim),))
        .size(20.0, 20.0)
        .align_center()
        .justify_center()
        .radius(theme.radii.small)
        .background(move || if pressed.get() { press } else if hovered.get() { hover } else { clear })
        .hovered(hovered)
        .pressed(pressed)
        .cursor(zax::CursorShape::Pointer)
}

/// The field to rename a row in, as high as the row's tint.
fn row_field(s: &mut zax::taffy::Style) {
    compact_input(s);
    s.min_size.height = zax::taffy::LengthPercentageAuto::length(24.0);
    s.size.height = zax::taffy::Dimension::length(24.0);
}

pub fn sidebar(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let filter = win.shown.filter;
    {
        let win = win.clone();
        effect(move || {
            filter.with(|_| ());
            untrack(|| win.refresh_sidebar());
        });
    }
    // The messages are searched once the typing rests: another key ends the timers before it.
    {
        let (win, messages) = (win.clone(), win.shown.search_messages);
        effect(move || {
            filter.with(|_| ());
            messages.get();
            untrack(|| {
                if !win.searches_messages() {
                    return win.search_messages();
                }
                win.shown.searching.set(true);
                let searcher = win.clone();
                let _ = zax::reactive::timeout(SEARCH_REST, move || {
                    searcher.search_messages();
                    let ender = searcher.clone();
                    let _ = zax::reactive::timeout(SEARCH_WAIT, move || ender.search_is_over());
                });
            });
        });
    }
    let new_chat = {
        let win = win.clone();
        let hovered = signal(false);
        let pressed = signal(false);
        let (base, hover, press, border) = (theme.sunken, theme.hover, theme.pressed, theme.border);
        row((icon(Icon::Plus).size(14.0).color(theme.text),))
            .size(28.0, 28.0)
            .align_center()
            .justify_center()
            .radius(radius::SMALL)
            .background(move || {
                if pressed.get() {
                    zax::theme::over(base, press)
                } else if hovered.get() {
                    zax::theme::over(base, hover)
                } else {
                    base
                }
            })
            .border(1.0, border)
            .hovered(hovered)
            .pressed(pressed)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || win.new_scratch_chat())
            .tooltip("New scratch chat (Ctrl+Shift+N)")
    };
    // Ctrl+K: the field takes the keyboard, what was typed before selected.
    let control = FieldControl::new();
    {
        let asked = win.shown.filter_asked;
        let control = control.clone();
        let mut seen = asked.get_untracked();
        effect(move || {
            let now = asked.get();
            if now != seen {
                seen = now;
                untrack(|| {
                    control.focus();
                    control.select_all();
                });
            }
        });
    }
    let search_icon = row((icon(Icon::Search).size(14.0).color(theme.text_faint),))
        .align_center()
        .justify_center()
        .inert(true)
        .layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
            s.position = Position::Absolute;
            s.inset = Rect { left: L::length(space::S), right: L::auto(), top: L::length(0.0), bottom: L::length(0.0) };
        });
    let clear_btn = {
        let theme = theme.clone();
        when(move || !filter.get().is_empty(), move || {
            row((micro_button(Icon::X, &theme).on_click(move || filter.set(String::new())).tooltip("Clear"),)).align_center().justify_center()
        })
        .layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
            s.position = Position::Absolute;
            s.inset = Rect { left: L::auto(), right: L::length(space::XS), top: L::length(0.0), bottom: L::length(0.0) };
            s.justify_content = zax::taffy::JustifyContent::CENTER;
        })
    };
    let field = text_input()
        .value(filter)
        .placeholder("Filter threads…")
        .size(theme.type_scale.small)
        .control(control)
        // Escape clears it, and goes no further.
        .on_key(move |ev| {
            if ev.key == zax::Key::Escape && ev.mods == zax::Mods::NONE && !filter.with_untracked(String::is_empty) {
                filter.set(String::new());
                return true;
            }
            false
        })
        .radius(radius::SMALL)
        .layout(|s| {
            compact_input(s);
            // Room for the glass and the clear button.
            s.padding.left = zax::taffy::LengthPercentage::length(28.0);
            s.padding.right = zax::taffy::LengthPercentage::length(28.0);
        });
    let search = row((field, search_icon, clear_btn)).align_center().grow(1.0).min_width(0.0);
    // Whether the messages count too, while there is something to find in them.
    let include = {
        let (win, theme) = (win.clone(), theme.clone());
        when(move || !filter.with(|filter| filter.trim().is_empty()), move || {
            let on = win.shown.search_messages;
            let win = win.clone();
            let (hovered, body, calm) = (signal(false), theme.text, theme.text_dim);
            let label = rich(move || vec![span("Include message text")]).size(theme.type_scale.small).color(move || if hovered.get() || on.get() { body } else { calm });
            row((super::import::check_box(&theme, move || if on.get() { Tick::On } else { Tick::Off }, || true), label))
                .gap(space::S)
                .align_center()
                .padding_xy(space::M, space::S)
                .hovered(hovered)
                .cursor(zax::CursorShape::Pointer)
                .on_click(move || win.set_search_messages(!on.get_untracked()))
                .tooltip("Look in what you and the agents wrote, not only in titles")
        })
    };
    let head = column((bar(HEADER_HEIGHT, space::S, (search, new_chat)), separator(), include));
    let rows = win.shown.sidebar;
    let list = {
        let win = win.clone();
        let theme = theme.clone();
        scroll(for_rows(rows, move |row| side_row(win.clone(), &theme, row)).padding(space::S)).grow(1.0)
    };
    // Only while the list is empty: hidden, it would keep its room above the footer.
    let empty = {
        let win = win.clone();
        when(move || rows.len() == 0, move || {
            let win = win.clone();
            let searching = win.shown.searching;
            switch(move || (filter.get().trim().is_empty(), searching.get()), move |(unfiltered, searching)| {
                if !unfiltered {
                    let said = if searching { "Searching…" } else { "No threads match" };
                    return AnyView::new(column((text(said).dim(),)).padding(space::L).align_center());
                }
                let (add, import) = (win.clone(), win.clone());
                let theme = super::theme_now();
                AnyView::new(
                    column((
                        rich(vec![span("No projects yet").weight(600)]).size(theme.type_scale.title),
                        text("A project is a folder your agents work in.").dim(),
                        button("Add project").icon(Icon::Plus).primary().on_click(move || add.add_project()),
                        button("Import from T3 Code…").ghost().icon(Icon::Download).on_click(move || import.show_page(Page::Import)),
                    ))
                    .gap(space::M)
                    .align_center()
                    .padding(space::L),
                )
            })
        })
    };
    column((profiles(win.clone()), head, list, empty, footer(win.clone()))).grow(1.0).min_width(0.0).background(theme.surface)
}

/// The profile shown, with two or more: its name, a menu of them all (how many chats wait in
/// each), and a button saying how many wait in the others.
fn profiles(win: Shared) -> impl View + use<> {
    let listed = win.shown.profiles;
    let shown = win.shown.profile;
    switch(move || (listed.get(), shown.get()), move |(profiles, now)| {
        if profiles.len() < 2 {
            return nothing();
        }
        let theme = super::theme_now();
        let open = signal(false);
        let hovered = signal(false);
        let items = {
            let (win, profiles) = (win.clone(), profiles.clone());
            let warning = theme.warning;
            move || {
                profiles
                    .iter()
                    .map(|profile| {
                        let (win, id) = (win.clone(), profile.id);
                        let mut entry = item(profile.name.clone()).checked(Some(profile.id) == now);
                        if Some(profile.id) == now {
                            entry = entry.bold();
                        }
                        if profile.waiting > 0 {
                            entry = entry.detail_colored(format!("{} waiting", profile.waiting), warning);
                        }
                        entry.on_select(move || win.show_profile(id))
                    })
                    .collect()
            }
        };
        let name = profiles.iter().find(|profile| Some(profile.id) == now).map(|profile| profile.name.clone()).unwrap_or_default();
        let hover_bg = theme.hover;
        let picker = row((
            icon(Icon::Layers).size(14.0).color(theme.text_dim),
            rich(vec![span(name).weight(600)]).size(typo::UI).elide().grow(1.0).min_width(0.0),
            icon(Icon::ChevronDown).size(12.0).color(theme.text_faint),
        ))
        .gap(space::S)
        .align_center()
        .height(28.0)
        .padding_xy(space::S, 0.0)
        .radius(theme.radii.small)
        .background(move || if hovered.get() { hover_bg } else { [0.0; 4] })
        .hovered(hovered)
        .cursor(zax::CursorShape::Pointer)
        .on_click(move || open.set(true))
        .menu(open, items)
        .tooltip("The profile shown; it follows the Plasma activity it is tied to (Settings)")
        .grow(1.0)
        .min_width(0.0);
        // Chats waiting in the other profiles: one profile, by its name; more, together.
        let elsewhere: Vec<_> = profiles.iter().filter(|profile| Some(profile.id) != now && profile.waiting > 0).collect();
        let count: u32 = elsewhere.iter().map(|profile| profile.waiting).sum();
        let waiting: AnyView = if count == 0 {
            nothing()
        } else {
            let said = if elsewhere.len() == 1 { format!("{} · {count}", elsewhere[0].name) } else { format!("{count} elsewhere") };
            let tip = if count == 1 { "A chat in another profile waits for your answer".to_string() } else { format!("{count} chats in other profiles wait for your answer") };
            let [wr, wg, wb, _] = theme.warning;
            AnyView::new(
                row((
                    column(()).size(6.0, 6.0).radius(radius::FULL).background(theme.warning),
                    text(said).color(theme.warning).size(typo::META.size),
                ))
                .gap(space::XS)
                .align_center()
                .padding_xy(space::S, space::XS)
                .radius(theme.radii.small)
                .background([wr, wg, wb, 0.14])
                .cursor(zax::CursorShape::Pointer)
                .on_click(move || open.set(true))
                .tooltip(tip),
            )
        };
        AnyView::new(column((bar(HEADER_HEIGHT, space::S, (picker, waiting)), separator())))
    })
}

fn footer(win: Shared) -> impl View + use<> {
    let add = {
        let opener = win.clone();
        button("Add project").small().ghost().icon(Icon::Plus).on_click(move || opener.add_project())
    };
    let settings = {
        let win = win.clone();
        icon_button(Icon::Settings).small().on_click(move || win.show_page(Page::Settings)).tooltip("Settings (Ctrl+,)")
    };
    // The usage meter above the buttons, a hairline either side, matching the composer footer height.
    column((
        separator(),
        column((super::usage::meter(win.clone()),)).padding_xy(space::L, space::XS),
        separator(),
        // Add project's own padding brings its icon in line with the meter.
        bar(FOOTER_HEIGHT, space::S, (add, column(()).grow(1.0), settings)).pad(space::XS, space::S, 0.0, 0.0),
    ))
}

/// One row of the sidebar: a header, a project, or a thread.
fn side_row(win: Shared, theme: &Theme, side: Signal<SideRow>) -> impl View + use<> {
    let theme = theme.clone();
    switch(move || side.with(|row| row.kind), move |kind| match kind {
        SideKind::WorkingHeader => AnyView::new(header("ACTIVE", &theme)),
        SideKind::Computer => AnyView::new(computer_header(win.clone(), &theme, side)),
        SideKind::SettledHeader => AnyView::new(settled_header(win.clone(), &theme, side)),
        SideKind::Project => AnyView::new(project_row(win.clone(), &theme, side)),
        SideKind::Working | SideKind::Thread | SideKind::Settled => AnyView::new(thread_row(win.clone(), &theme, side, kind)),
    })
}

fn header(title: &'static str, theme: &Theme) -> impl View + use<> {
    column((rich(vec![span(title).weight(600)]).size(typo::OVERLINE).color(theme.text_faint),)).padding_xy(space::S, space::XS)
}

/// A computer's section begins: its name, and for a paired one whether it is reached, its usage
/// on hover, and a menu.
fn computer_header(win: Shared, theme: &Theme, side: Signal<SideRow>) -> impl View + use<> {
    let hovered = signal(false);
    let menu_open = signal(false);
    let name = rich(move || vec![span(side.with(|row| row.title.clone())).weight(600)]).size(typo::OVERLINE).color(theme.text_faint).elide().grow(1.0).min_width(0.0);
    let state = {
        let (win, theme) = (win.clone(), theme.clone());
        switch(move || side.with(|row| (row.computer.clone(), row.reach.clone())), move |(computer, reach)| {
            let (Some(key), Some(reach)) = (computer, reach) else { return nothing() };
            let small = typo::META.size;
            match reach {
                Reach::Connected => AnyView::new(row((text("●").size(8.0).color(theme.positive), text("connected").size(small).color(theme.text_faint))).gap(space::XS).align_center()),
                Reach::Connecting => AnyView::new(row((spinner().size(12.0, 12.0), text("connecting…").size(small).color(theme.text_faint))).gap(space::XS).align_center()),
                Reach::Unreachable(why) => {
                    let win = win.clone();
                    let hovered = signal(false);
                    let (link, brighter) = (theme.link, theme.text);
                    let retry = text("Retry").size(small).color(move || if hovered.get() { brighter } else { link }).hovered(hovered).cursor(zax::CursorShape::Pointer).on_click(move || win.retry_computer(&key));
                    AnyView::new(row((text("○").size(8.0).color(theme.text_faint), text("not reachable ·").size(small).color(theme.text_faint), retry)).gap(space::XS).align_center().tooltip(why))
                }
            }
        })
    };
    let items = {
        let win = win.clone();
        move || computer_menu(&win, side)
    };
    let more = {
        let (theme, items) = (theme.clone(), items.clone());
        when(move || (hovered.get() || menu_open.get()) && side.with(|row| row.computer.is_some()), move || {
            micro_button(MORE, &theme).on_click(move || menu_open.set(true)).menu(menu_open, items.clone()).tooltip("More")
        })
    };
    let usage = {
        let computers = win.shown.computers;
        move || {
            let key = side.with(|row| row.computer.clone());
            computers.with(|all| all.iter().find(|computer| Some(&computer.key) == key.as_ref()).and_then(|computer| computer.usage.as_ref()).map(super::usage::said).unwrap_or_default())
        }
    };
    let line = row((name.tooltip(usage), state, more)).gap(space::S).align_center().height(24.0).padding_xy(space::S, 0.0).hover_within(hovered).context_menu(items);
    divided(theme, side, line)
}

/// A paired computer's header's menu; this one's has none.
fn computer_menu(win: &Shared, side: Signal<SideRow>) -> Vec<MenuItem> {
    let Some(key) = side.with_untracked(|row| row.computer.clone()) else { return Vec::new() };
    let mut items = Vec::new();
    {
        let (win, computer) = (win.clone(), key.clone());
        items.push(item("Show projects…").icon(Icon::Folder).on_select(move || win.show_page(Page::ShowProjects { computer: computer.clone() })));
    }
    if side.with_untracked(|row| matches!(row.reach, Some(Reach::Unreachable(_)))) {
        let win = win.clone();
        items.push(item("Retry").icon(Icon::RefreshCw).on_select(move || win.retry_computer(&key)));
    }
    items
}

/// `line` with a hairline above it while its row says so (`SideRow::divided`).
fn divided<V: View + 'static>(theme: &Theme, side: Signal<SideRow>, line: V) -> impl View + use<V> {
    let border = theme.border;
    let divider = when(move || side.with(|row| row.divided), move || {
        column(()).height(1.0).background(border).opacity(0.65).layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Rect};
            s.margin = Rect { left: L::length(0.0), right: L::length(0.0), top: L::length(space::XS), bottom: L::length(space::XS) };
        })
    });
    column((divider, line))
}

/// How much a row shows: less in the section of a computer that can't be reached.
fn greyed(side: Signal<SideRow>) -> impl Fn() -> f32 + Copy {
    move || if side.with(|row| row.away && row.computer.is_some()) { 0.45 } else { 1.0 }
}

/// The continuous 1 px vertical guide rail running beneath a project's chevron.
fn guide_rail(theme: &Theme) -> impl View + use<> {
    let [r, g, b, _] = theme.text;
    let rail: Color = [r, g, b, if theme.dark { 0.09 } else { 0.10 }];
    column(()).width(1.0).background(rail).inert(true).layout(|s| {
        use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
        s.position = Position::Absolute;
        s.inset = Rect { left: L::length(RAIL_X), right: L::auto(), top: L::length(0.0), bottom: L::length(0.0) };
    })
}

fn settled_header(win: Shared, theme: &Theme, side: Signal<SideRow>) -> impl View + use<> {
    let open = move || side.with(|row| row.open);
    let hovered = signal(false);
    let hover_bg = theme.hover;
    let pill = row((
        icon(Icon::ChevronRight).size(12.0).color(theme.text_faint).rotation(move || if open() { 90.0f32 } else { 0.0f32 }),
        rich(move || vec![span(side.with(|row| format!("Settled · {}", row.count))).weight(500)]).size(typo::META).color(theme.text_faint),
    ))
    .gap(space::XS)
    .align_center()
    .height(24.0)
    .padding_xy(space::S, 0.0)
    .radius(theme.radii.small)
    .grow(1.0)
    .background(move || if hovered.get() { hover_bg } else { [0.0; 4] })
    .layout(|s| {
        use zax::taffy::{LengthPercentageAuto as L, Rect};
        s.margin = Rect { left: L::length(CHILD_X), right: L::length(0.0), top: L::length(2.0), bottom: L::length(2.0) };
    });
    row((guide_rail(theme), pill))
        .align_center()
        .hovered(hovered)
        .cursor(zax::CursorShape::Pointer)
        .on_click(move || win.toggle_fold(&side.with_untracked(|row| row.id.clone())))
        .opacity(greyed(side))
}

/// The text's colour at `share`, laid over the surface: a project's band.
fn band(theme: &Theme, share: f32) -> Color {
    let [r, g, b, _] = theme.text;
    [r, g, b, share]
}

/// "Move to <profile>" for each profile other than the one shown, with two or more.
fn move_items(win: &Shared, what: impl Fn(Id) -> Option<Command> + Clone + 'static) -> Vec<MenuItem> {
    let shown = win.shown.profile.get_untracked();
    let others: Vec<(Id, String)> = win.shown.profiles.with_untracked(|profiles| if profiles.len() < 2 { Vec::new() } else { profiles.iter().filter(|profile| Some(profile.id) != shown).map(|profile| (profile.id, profile.name.clone())).collect() });
    others
        .into_iter()
        .map(|(profile, name)| {
            let (win, what) = (win.clone(), what.clone());
            item(format!("Move to {name}")).icon(Icon::FolderInput).on_select(move || {
                if let Some(command) = what(profile) {
                    win.send(command);
                }
            })
        })
        .collect()
}

fn project_row(win: Shared, theme: &Theme, side: Signal<SideRow>) -> impl View + use<> {
    let hovered = signal(false);
    let pressed = signal(false);
    let menu_open = signal(false);
    let renaming = signal(false);
    let scratch = side.with_untracked(|row| row.scratch);
    let open = move || side.with(|row| row.open);
    let tile = letter_tile(theme, move || side.with(|row| row.title.clone()), move || side.with(|row| row.color), 16.0);
    let title = {
        let win = win.clone();
        let size = TypeSize { size: 13.0, line: 18.0 };
        switch(move || renaming.get(), move |editing| {
            if editing {
                let win = win.clone();
                let start = side.with_untracked(|row| row.title.clone());
                AnyView::new(
                    rename_field(start, move |title| {
                        renaming.set(false);
                        if let (Some(title), Some(project)) = (title.filter(|title| !title.trim().is_empty()), id(&side.with_untracked(|row| row.project.clone()))) {
                            win.send(Command::RenameProject { project, title });
                        }
                    })
                    .layout(row_field),
                )
            } else {
                AnyView::new(rich(move || vec![span(side.with(|row| row.title.clone())).weight(600)]).size(size).elide())
            }
        })
        .grow(1.0)
        .min_width(0.0)
    };
    // The other machine it is on: in red with a disconnected mark while it is away (hovered, why),
    // else dim; a long title gives way to it, and a long name of its own is cut.
    let machine = {
        let theme = theme.clone();
        switch(move || side.with(|row| (row.mark(), row.reason.clone())), move |(name, away)| {
            if name.is_empty() {
                return nothing();
            }
            let size = theme.type_scale.caption.size;
            if away.is_empty() {
                return AnyView::new(text(name).dim().size(size).elide().max_width(5.5 * GRID));
            }
            AnyView::new(row((icon(Icon::Unplug).size(14.0).color(theme.negative), text(name).color(theme.negative).size(size).elide().max_width(5.5 * GRID))).gap(space::XS).align_center().tooltip(away))
        })
    };
    let items = {
        let win = win.clone();
        move || project_menu(&win, side, renaming)
    };
    // Hover-only overflow action placed LEFT of `+` so `+` stays anchored flush right and never
    // jumps when hovered, while taking zero width at rest.
    let more = {
        let theme = theme.clone();
        let items = items.clone();
        when(move || hovered.get() || menu_open.get(), move || {
            micro_button(MORE, &theme).on_click(move || menu_open.set(true)).menu(menu_open, items.clone()).tooltip("More")
        })
    };
    let new_thread = {
        let win = win.clone();
        let tip = if scratch { "New scratch chat" } else { "New thread" };
        micro_button(Icon::Plus, theme)
            .opacity(move || if hovered.get() || menu_open.get() { 1.0f32 } else { 0.45f32 })
            .on_click(move || {
                if scratch {
                    win.new_scratch_chat();
                } else if let Some(project) = id(&side.with_untracked(|row| row.project.clone())) {
                    win.new_thread(project);
                }
            })
            .tooltip(tip)
    };
    let chevron = icon(Icon::ChevronRight).size(12.0).color(theme.text_faint).rotation(move || if open() { 90.0f32 } else { 0.0f32 });
    let toggle = win.clone();
    // Clean architectural project heading: calm at rest, crisp hover tint under pointer.
    let (rest, over, down) = ([0.0f32; 4], band(theme, 0.06), band(theme, 0.11));
    let inner = row((chevron, tile, title, machine, more, new_thread))
        .gap(space::S)
        .align_center()
        .pad(space::S, space::XS, 0.0, 0.0)
        .height(28.0)
        .radius(theme.radii.small)
        .background(move || if pressed.get() { down } else if hovered.get() { over } else { rest })
        // Within, not only on the row itself: the pointer on its ⋯ or + keeps them shown.
        .hover_within(hovered)
        .pressed(pressed)
        .cursor(zax::CursorShape::Pointer)
        .on_click(move || toggle.toggle_fold(&side.with_untracked(|row| row.id.clone())))
        .context_menu(items);
    divided(theme, side, inner.opacity(greyed(side)))
}

/// A project's menu: Scratch has only "New scratch chat".
fn project_menu(win: &Shared, side: Signal<SideRow>, renaming: Signal<bool>) -> Vec<MenuItem> {
    let (scratch, project, colour_now, title) = side.with_untracked(|row| (row.scratch, id(&row.project), row.color, row.title.clone()));
    let (computer, computer_name, away) = side.with_untracked(|row| (row.computer.clone(), row.computer_name.clone(), row.away && row.computer.is_some()));
    let known = project.and_then(|project| win.project(project));
    let mut items: Vec<MenuItem> = Vec::new();
    if scratch {
        let w = win.clone();
        items.push(item("New scratch chat").icon(Icon::Plus).on_select(move || w.new_scratch_chat()));
        return items;
    }
    let w = win.clone();
    items.push(item("New thread").icon(Icon::Plus).on_select(move || {
        if let Some(project) = project {
            w.new_thread(project);
        }
    }));
    // Its computer does all this: away, it can't be asked.
    items.push(item("Rename").icon(Icon::Pencil).enabled(!away).on_select(move || renaming.set(true)));
    // Where its folder is on its agent's own computer.
    if let Some(known) = known.clone().filter(|_| side.with_untracked(|row| row.machine.is_empty())) {
        let w = win.clone();
        items.push(item("Open its programs on an invisible screen").checked(known.screen).enabled(!away).on_select(move || w.send(Command::SetProjectScreen { project: known.id, on: !known.screen })));
    }
    if let Some(known) = known.clone().filter(|_| computer.is_some() || win.other_computers()) {
        let w = win.clone();
        items.push(item("Where it runs…").icon(Icon::Monitor).enabled(!away).on_select(move || w.where_it_runs(known.id)));
    }
    items.push(MenuItem::separator());
    // Its colours, each a swatch; the one it has checked.
    let theme = super::theme_now();
    for (index, name) in COLOUR_NAMES.iter().enumerate() {
        let w = win.clone();
        let mut entry = item(*name).icon_colored(zax::filled(SWATCH), tile_colour(&theme, index as i32)).checked(colour_now == index as i32);
        if colour_now == index as i32 {
            entry = entry.bold();
        }
        items.push(entry.enabled(!away).on_select(move || {
            if let Some(project) = project {
                w.send(Command::SetProjectColor { project, color: index as u8 });
            }
        }));
    }
    let moves = move_items(win, move |profile| project.map(|project| Command::MoveProject { project, profile }));
    if !moves.is_empty() {
        items.push(MenuItem::separator());
        items.extend(moves);
    }
    items.push(MenuItem::separator());
    if let (Some(key), Some(known)) = (computer, known) {
        let w = win.clone();
        items.push(item("Don't show here").icon(Icon::EyeOff).on_select(move || w.show_project(&key, &known, false)));
    }
    let w = win.clone();
    items.push(item("Remove").icon(Icon::Trash).enabled(!away).on_select(move || {
        let Some(project) = project else { return };
        let threads = w.threads_in(project);
        let what = if threads == 1 { "its thread".to_string() } else { format!("its {threads} threads") };
        let doer = w.clone();
        w.ask(Ask::new(format!("Remove \u{201c}{title}\u{201d}?"), format!("This project and {what} are removed from Kapelle{}. Nothing in the folder is touched.", if computer_name.is_empty() { String::new() } else { format!(" on {computer_name}") }), "Remove", move || doer.remove_project(project)));
    }));
    items
}

/// A colour's swatch in a menu: a rounded square.
const SWATCH: &str = "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z";

fn thread_row(win: Shared, theme: &Theme, side: Signal<SideRow>, kind: SideKind) -> impl View + use<> {
    let hovered = signal(false);
    let menu_open = signal(false);
    let renaming = signal(false);
    let selected = {
        let thread = win.shown.thread;
        move || {
            let open = thread.with(|shown| shown.id);
            side.with(|row| open.is_some_and(|open| open.to_string() == row.thread))
        }
    };
    // A working row shows its project's tile.
    let tile: AnyView = if kind == SideKind::Working { AnyView::new(letter_tile(theme, move || side.with(|row| row.project_title.clone()), move || side.with(|row| row.color), 16.0)) } else { nothing() };
    let title = {
        let win = win.clone();
        let dim = theme.text_dim;
        let body = theme.text;
        let [tr, tg, tb, _] = theme.text;
        let calm: Color = [tr, tg, tb, if theme.dark { 0.80 } else { 0.82 }];
        let text_size = if kind == SideKind::Settled { TypeSize { size: 12.5, line: 17.0 } } else { TypeSize { size: 13.0, line: 18.0 } };
        switch(move || renaming.get(), move |editing| {
            if editing {
                let win = win.clone();
                let start = side.with_untracked(|row| row.title.clone());
                AnyView::new(
                    rename_field(start, move |title| {
                        renaming.set(false);
                        if let (Some(title), Some(thread)) = (title.filter(|title| !title.trim().is_empty()), id(&side.with_untracked(|row| row.thread.clone()))) {
                            win.send_as(row_origin(side), Command::RenameThread { thread, title });
                        }
                    })
                    .layout(row_field),
                )
            } else {
                let line = rich(move || {
                    let weight = if selected() { 500 } else { 400 };
                    vec![span(side.with(|row| row.title.clone())).weight(weight)]
                })
                .size(text_size)
                .elide()
                .color(move || if selected() || kind == SideKind::Working { body } else if kind == SideKind::Settled { dim } else { calm });
                // What was said in it that the filter found.
                let found = when(move || side.with(|row| !row.found.is_empty()), move || {
                    rich(move || vec![span(side.with(|row| row.found.clone()))]).elide().size(TypeSize { size: 11.5, line: 15.0 }).color(dim)
                });
                if kind != SideKind::Working {
                    return AnyView::new(column((line, found)).min_width(0.0));
                }
                let under = rich(move || vec![span(side.with(SideRow::second_line))])
                .elide()
                .size(TypeSize { size: 11.5, line: 15.0 })
                .color(dim);
                AnyView::new(column((line, under, found)).min_width(0.0))
            }
        })
        .grow(1.0)
        .min_width(0.0)
    };
    // On the right: a crisp ASK pill while waiting, failed mark, disconnected machine, or spinner.
    // Returns `nothing()` when empty so idle threads keep full title width with zero dead gap.
    let marks = {
        let theme = theme.clone();
        switch(move || side.with(|row| (row.needs_user, row.failed, row.reason.clone())),move |(waiting, failed, away)| {
            let mut parts: Vec<AnyView> = Vec::new();
            if waiting {
                parts.push(AnyView::new(status_pill("ASK", theme.warning, 0.16).tooltip("Waiting for you")));
            }
            if failed {
                parts.push(AnyView::new(icon(Icon::TriangleAlert).size(14.0).color(theme.negative)));
            }
            if kind == SideKind::Working && !away.is_empty() {
                parts.push(AnyView::new(icon(Icon::Unplug).size(14.0).color(theme.negative).tooltip(away)));
            }
            if kind == SideKind::Working && !waiting {
                parts.push(AnyView::new(spinner().size(14.0, 14.0)));
            }
            if parts.is_empty() {
                return nothing();
            }
            AnyView::new(row(parts).gap(space::XS).align_center())
        })
    };
    let items = {
        let win = win.clone();
        move || thread_menu(&win, side, renaming)
    };
    // Hover-only compact overflow button: takes zero layout space at rest so titles use the full
    // sidebar width instead of truncating early.
    let more = {
        let theme = theme.clone();
        let items = items.clone();
        when(move || hovered.get() || menu_open.get(), move || {
            micro_button(MORE, &theme).on_click(move || menu_open.set(true)).menu(menu_open, items.clone()).tooltip("More")
        })
    };
    let opener = win.clone();
    if kind == SideKind::Working {
        let [wr, wg, wb, _] = theme.warning;
        let waiting_bg = zax::theme::over(theme.surface, [wr, wg, wb, if theme.dark { 0.09 } else { 0.12 }]);
        let waiting_border: Color = [wr, wg, wb, 0.45];
        let idle_bg = theme.canvas;
        let idle_border = theme.border;
        let hover = theme.hover;
        let [tr, tg, tb, _] = theme.text;
        let picked = zax::theme::over(theme.surface, [tr, tg, tb, 0.08]);
        let bg = move || {
            let waiting = side.with(|row| row.needs_user);
            let base = if waiting { waiting_bg } else if selected() { picked } else { idle_bg };
            if hovered.get() { zax::theme::over(base, hover) } else { base }
        };
        let border = move || if side.with(|row| row.needs_user) { waiting_border } else { idle_border };
        let inner = row((tile, title, marks, more))
            .gap(space::S)
            .align_center()
            .padding_xy(space::S, space::XS)
            // Within, not only on the row itself: the pointer on its ⋯ keeps it shown.
            .hover_within(hovered)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || {
                if let Some(thread) = id(&side.with_untracked(|row| row.thread.clone())) {
                    opener.pick_row(row_origin(side), thread);
                }
            })
            .context_menu(items);
        let card = column((inner,))
            .background(bg)
            .border(1.0, border)
            .radius(radius::SMALL)
            .layout(|s| s.margin.bottom = zax::taffy::LengthPercentageAuto::length(4.0));
        return AnyView::new(card);
    }
    let hover = theme.hover;
    let [tr, tg, tb, _] = theme.text;
    let picked: Color = [tr, tg, tb, if theme.dark { 0.09 } else { 0.075 }];
    let clear: Color = [hover[0], hover[1], hover[2], 0.0];
    let bg = zax::motion::animated(
        zax::Prop::Dyn(std::rc::Rc::new(move || if selected() { picked } else if hovered.get() { hover } else { clear })),
        theme.motion.quick,
    );
    let accent = theme.accent;
    // Active thread lights up its segment of the left architectural rail in International Vermilion.
    let active_bar = column(())
        .width(2.0)
        .radius(1.0)
        .background(move || if selected() { accent } else { [0.0; 4] })
        .inert(true)
        .layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
            s.position = Position::Absolute;
            s.inset = Rect { left: L::length(RAIL_X - 0.5), right: L::auto(), top: L::length(space::XS), bottom: L::length(space::XS) };
        });
    // A settled one's title is under the word "Settled", past its arrow.
    let text_x = if kind == SideKind::Settled { space::S + 12.0 + space::XS } else { space::S };
    let pill = row((title, marks, more))
        .gap(space::XS)
        .align_center()
        .height(move || if side.with(|row| row.found.is_empty()) { 24.0f32 } else { 40.0f32 })
        .radius(theme.radii.small)
        .background(bg)
        .grow(1.0)
        .min_width(0.0)
        .pad(text_x, space::XS, 0.0, 0.0)
        .layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Rect};
            s.margin = Rect { left: L::length(CHILD_X), right: L::length(0.0), top: L::length(2.0), bottom: L::length(2.0) };
        });
    AnyView::new(
        row((guide_rail(theme), active_bar, pill))
            .align_center()
            .opacity(greyed(side))
            // Within, not only on the row itself: the pointer on its ⋯ keeps it shown.
            .hover_within(hovered)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || {
                if let Some(thread) = id(&side.with_untracked(|row| row.thread.clone())) {
                    opener.pick_row(row_origin(side), thread);
                }
            })
            .context_menu(items),
    )
}

/// Whose the row's thread is: a thread cut on its way between two computers has a row in each
/// one's section, and each acts on its own.
fn row_origin(side: Signal<SideRow>) -> Origin {
    side.with_untracked(|row| row.computer.clone().map_or(Origin::Here, Origin::Computer))
}

/// A thread's menu.
fn thread_menu(win: &Shared, side: Signal<SideRow>, renaming: Signal<bool>) -> Vec<MenuItem> {
    let (thread, settled, working, scratch, title) = side.with_untracked(|row| (id(&row.thread), row.kind == SideKind::Settled, row.kind == SideKind::Working, row.scratch, row.title.clone()));
    // Its computer does all this: away, it can't be asked.
    let away = side.with_untracked(|row| row.away && row.computer.is_some());
    let (w1, w2, w3) = (win.clone(), win.clone(), win.clone());
    let mut items = vec![
        item("Rename").icon(Icon::Pencil).enabled(!away).on_select(move || renaming.set(true)),
        item("Regenerate title").icon(Icon::Sparkles).enabled(!away).on_select(move || {
            if let Some(thread) = thread {
                w1.send_as(row_origin(side), Command::RegenerateTitle { thread });
            }
        }),
        // A working thread isn't settled.
        item(if settled { "Un-settle" } else { "Settle" }).icon(if settled { Icon::ArchiveRestore } else { Icon::Archive }).enabled(!away && (settled || !working)).on_select(move || {
            if let Some(thread) = thread {
                w2.send_as(row_origin(side), if settled { Command::Unsettle { thread } } else { Command::Settle { thread } });
            }
        }),
    ];
    if scratch {
        let moves = move_items(win, move |profile| thread.map(|thread| Command::MoveThread { thread, profile }));
        if !moves.is_empty() {
            items.push(MenuItem::separator());
            items.extend(moves);
        }
    }
    items.push(MenuItem::separator());
    items.push(item("Delete").icon(Icon::Trash).enabled(!away).on_select(move || {
        let Some(thread) = thread else { return };
        let (doer, origin) = (w3.clone(), row_origin(side));
        w3.ask(Ask::new(format!("Delete \u{201c}{title}\u{201d}?"), "Its conversation is gone for good.", "Delete", move || doer.delete_thread(&origin, thread)));
    }));
    items
}
