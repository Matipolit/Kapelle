//! Small parts the window's views share: a project's letter tile, a row that tints under the
//! pointer, a question before something that can't be undone, a field to rename in place.

use std::rc::Rc;

use zax::reactive::signal;
use zax::{AnyView, Color, Icon, Key, Mods, Popup, Signal, Theme, Transition, View, ViewExt, button, column, oklch, rich, row, span, text, text_input};

/// The hues of a project's tile colours, as Kapelle's settings number them (0 to 7).
const HUES: [f32; 8] = [25.0, 55.0, 90.0, 145.0, 190.0, 250.0, 300.0, 350.0];

/// The names of the tile colours, in their order.
pub const COLOUR_NAMES: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Teal", "Blue", "Purple", "Pink"];

/// The colour of a tile with colour `index`; -1 (or any other) for none.
pub fn tile_colour(theme: &Theme, index: i32) -> Color {
    match HUES.get(usize::try_from(index).unwrap_or(usize::MAX)) {
        Some(&hue) if theme.dark => oklch(0.74, 0.12, hue),
        Some(&hue) => oklch(0.56, 0.14, hue),
        None => theme.text_faint,
    }
}

/// A project's tile: the first letter of its title on a square of its colour.
pub fn letter_tile<T: Fn() -> String + 'static, C: Fn() -> i32 + 'static>(theme: &Theme, title: T, colour: C, size: f32) -> impl View + use<T, C> {
    let theme2 = theme.clone();
    let letter = move || title().trim().chars().next().map_or("?".to_string(), |c| c.to_uppercase().collect());
    let ink: Color = if theme.dark { [0.0, 0.0, 0.0, 0.82] } else { [1.0, 1.0, 1.0, 1.0] };
    let small = zax::TypeSize { size: (size * 0.62).round(), line: size };
    column((rich(move || vec![span(letter()).weight(700)]).size(small).color(ink),))
        .size(size, size)
        .radius((size / 5.0).max(2.0))
        .background(move || tile_colour(&theme2, colour()))
        .align_center()
        .justify_center()
}

/// A row that tints under the pointer and while `selected` holds, easing between them; `hovered`
/// says whether the pointer is over it (for showing its buttons).
pub fn tinted<V: View, S: Fn() -> bool + 'static>(theme: &Theme, inner: V, selected: S, hovered: Signal<bool>) -> impl View + use<V, S> {
    let (hover, picked) = (theme.hover, theme.accent_soft);
    let clear: Color = [hover[0], hover[1], hover[2], 0.0];
    let quick = theme.motion.quick;
    let tint = zax::motion::animated(
        zax::Prop::Dyn(Rc::new(move || if selected() { picked } else if hovered.get() { hover } else { clear })),
        quick,
    );
    inner.hovered(hovered).background(tint).radius(zax::radius::SMALL)
}

/// A popup below `anchor`'s view asking whether to go on: `question`, then Cancel and the
/// action, `label`, which runs `act`.
pub fn confirm<V: View + 'static, Q: Fn() -> String + 'static, A: Fn() + 'static>(anchor: V, open: Signal<bool>, question: Q, label: &'static str, act: A) -> impl View + use<V, Q, A> {
    let question = Rc::new(question);
    let act = Rc::new(act);
    anchor.popup(open, Popup::below().grab(), move || {
        let act = act.clone();
        let question = question.clone();
        column((
            text(move || question()).max_width(320.0),
            row((
                button("Cancel").small().ghost().on_click(move || open.set(false)),
                button(label).small().danger().on_click(move || {
                    open.set(false);
                    act();
                }),
            ))
            .gap(zax::space::S),
        ))
        .gap(zax::space::M)
        .padding(zax::space::M)
        .align_start()
    })
}

/// A field holding `start`, focused: Enter gives its text to `done`, Escape gives up (`None`).
pub fn rename_field(start: String, done: impl Fn(Option<String>) + 'static) -> impl View {
    let value = signal(start);
    let done = Rc::new(done);
    let on_key = done.clone();
    text_input()
        .value(value)
        .autofocus(true)
        .on_key(move |ev| match (&ev.key, ev.mods) {
            (Key::Enter, m) if m == Mods::NONE => {
                on_key(Some(value.get_untracked()));
                true
            }
            (Key::Escape, _) => {
                on_key(None);
                true
            }
            _ => false,
        })
}

/// A spring for things that appear.
pub fn appear() -> Transition {
    Transition::spring()
}

/// What `build` makes while `on` holds, and nothing (no space) otherwise.
pub fn when<C: Fn() -> bool + 'static, V: View + 'static, B: Fn() -> V + 'static>(on: C, build: B) -> impl View + use<C, V, B> {
    zax::switch(on, move |on| if on { AnyView::new(build()) } else { nothing() })
}

/// The head of a page shown in place of the chat: its title, and the way back to the chat.
pub fn page_head(win: super::state::Shared, title: impl Fn() -> String + 'static) -> impl View {
    let theme = super::theme_now();
    row((
        zax::icon_button(Icon::CornerDownLeft).small().on_click(move || win.show_page(super::state::Page::Chat)).tooltip("Back to the chat (Esc)"),
        rich(move || vec![span(title()).weight(600)]).size(theme.type_scale.title).elide().grow(1.0).min_width(0.0),
    ))
    .gap(zax::space::S)
    .align_center()
    .padding_xy(zax::space::L, zax::space::S)
}

/// A view of nothing, taking no space.
pub fn nothing() -> AnyView {
    AnyView::new(column(()))
}

/// An icon for a button that opens a menu.
pub const MORE: Icon = Icon::Ellipsis;
