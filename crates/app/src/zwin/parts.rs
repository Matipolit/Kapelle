//! Small parts the window's views share: a project's letter tile, a row that tints under the
//! pointer, a question before something that can't be undone, a field to rename in place.

use std::rc::Rc;

use zax::reactive::signal;
use zax::{AnyView, Color, Icon, Key, Mods, Signal, Theme, View, ViewExt, ViewSeq, column, rich, row, space, span, text_input};

/// Unified Swiss Signal typography tokens shared across the desktop chrome (outside the chat's
/// user-scalable body text): only 4 crisp sizes across the entire window.
pub mod typo {
    use zax::TypeSize;
    /// Section overlines, uppercase mono badges, column headers (`ACTIVE`, `PROFILES`, `ASK`, `SETTLED · 8`).
    pub const OVERLINE: TypeSize = TypeSize { size: 10.0, line: 14.0 };
    /// Mono metadata, timestamps, usage limits, context gauge (`PHONE · CONNECTED`, `173k / 1.0M`).
    pub const META: TypeSize = TypeSize { size: 11.5, line: 16.0 };
    /// Standard UI labels, sidebar rows, settings rows, buttons, helper copy.
    pub const UI: TypeSize = TypeSize { size: 13.0, line: 18.0 };
    /// Page titles, thread header title, modal titles.
    pub const TITLE: TypeSize = TypeSize { size: 15.0, line: 20.0 };
}

/// Exact height of the top bar on the sidebar, the chat and every page, so their hairlines are one
/// line across the window. It fits the thread's title with a line under it.
pub const HEADER_HEIGHT: f32 = 44.0;

/// How far everything in the chat's column is from its sides, the text being written included.
pub const CHAT_INSET: f32 = space::XL;

/// Exact height of the bottom bar on both the sidebar (`Add project`) and the composer toolbar,
/// so their top hairlines align cleanly into one unbroken horizontal line across the window.
pub const FOOTER_HEIGHT: f32 = 40.0;

/// A crisp hairline panel on `surface` using the theme's `medium` corner radius (6 px default).
pub fn hairline_panel<C: ViewSeq + 'static>(children: C) -> impl View + use<C> {
    let theme = super::theme_now();
    column(children).background(theme.surface).border(theme.controls.border, theme.border).radius(theme.radii.medium).clip()
}

/// A crisp UI section overline (`Appearance`, `Profiles`, `This computer`, `Active`).
pub fn section_overline(title: &'static str) -> impl View {
    let theme = super::theme_now();
    rich(vec![span(title).weight(600)]).size(typo::OVERLINE).color(theme.text_faint)
}

/// `section_overline` over a panel, set in to clear the panel's rounded corner.
pub fn section_title(title: &'static str) -> impl View {
    section_overline(title).padding_xy(2.0, 0.0)
}

/// `body` under its title.
pub fn section<V: View + 'static>(title: &'static str, body: V) -> impl View + use<V> {
    column((section_title(title), body)).gap(space::S)
}

/// A bar across a column, `height` high and `inset` from its sides.
pub fn bar<C: ViewSeq + 'static>(height: f32, inset: f32, children: C) -> impl View + use<C> {
    row(children).gap(space::S).align_center().height(height).padding_xy(inset, 0.0)
}

/// A row of a panel: what it is, then what can be done with it.
pub fn panel_row<C: ViewSeq + 'static>(children: C) -> impl View + use<C> {
    row(children).gap(space::S).align_center().padding_xy(space::M, space::S)
}

/// Padding on each side, for any view.
pub trait Pad: ViewExt {
    fn pad(self, left: f32, right: f32, top: f32, bottom: f32) -> zax::Styled {
        let l = |v: f32| zax::taffy::LengthPercentage::length(v);
        self.layout(move |s| s.padding = zax::taffy::Rect { left: l(left), right: l(right), top: l(top), bottom: l(bottom) })
    }
}

impl<V: ViewExt> Pad for V {}

/// A compact 28 px hairline input layout shared across Settings forms and filters.
pub fn compact_input(s: &mut zax::taffy::Style) {
    use zax::taffy::{Dimension, LengthPercentage as LP, LengthPercentageAuto as L};
    s.min_size.width = L::length(0.0);
    s.min_size.height = L::length(28.0);
    s.size.height = Dimension::length(28.0);
    s.padding.left = LP::length(space::S);
    s.padding.right = LP::length(space::S);
    s.flex_grow = 1.0;
}

/// A small crisp UI status pill (`ASK`, `WAITING`, `RELAY OK`, `STEER`).
pub fn status_pill(label: impl Into<String>, colour: Color, fill_alpha: f32) -> impl View {
    let [r, g, b, _] = colour;
    let theme = super::theme_now();
    column((rich(vec![span(label.into()).weight(600)]).size(typo::OVERLINE).color(colour),))
        .padding_xy(space::S, 2.0)
        .radius(theme.radii.small)
        .background([r, g, b, fill_alpha])
}

/// The hues of a project's tile colours, as Kapelle's settings number them (0 to 7).
const HUES: [f32; 8] = [0.0, 25.0, 48.0, 110.0, 172.0, 212.0, 272.0, 328.0];

/// The names of the tile colours, in their order.
pub const COLOUR_NAMES: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Teal", "Blue", "Purple", "Pink"];

/// The colour of a tile with colour `index`; -1 (or any other) for none.
pub fn tile_colour(theme: &Theme, index: i32) -> Color {
    // These hues, in HSL, lighter on a dark theme.
    match HUES.get(usize::try_from(index).unwrap_or(usize::MAX)) {
        Some(&hue) if theme.dark => hsl(hue, 0.62, 0.62),
        Some(&hue) => hsl(hue, 0.55, 0.42),
        None => theme.text_faint,
    }
}

/// A colour from its hue (degrees), saturation and lightness.
fn hsl(hue: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h = (hue / 60.0).rem_euclid(6.0);
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r + m, g + m, b + m, 1.0]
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
pub fn tinted<V: View + 'static, S: Fn() -> bool + 'static>(theme: &Theme, inner: V, selected: S, hovered: Signal<bool>) -> impl View + use<V, S> {
    let hover = theme.hover;
    let [tr, tg, tb, _] = theme.text;
    let picked: Color = [tr, tg, tb, if theme.dark { 0.085 } else { 0.075 }];
    let clear: Color = [hover[0], hover[1], hover[2], 0.0];
    let quick = theme.motion.quick;
    let tint = zax::motion::animated(
        zax::Prop::Dyn(Rc::new(move || if selected() { picked } else if hovered.get() { hover } else { clear })),
        quick,
    );
    inner.hovered(hovered).background(tint).radius(zax::radius::SMALL)
}

/// A field holding `start`, focused: Enter gives its text to `done`, Escape gives up (`None`).
pub fn rename_field(start: String, done: impl Fn(Option<String>) + 'static) -> impl View {
    let value = signal(start);
    // Said once: Enter, Escape, or the keyboard going elsewhere (a click away cancels).
    let said = Rc::new(std::cell::Cell::new(false));
    let done: Rc<dyn Fn(Option<String>)> = {
        let said = said.clone();
        Rc::new(move |title| {
            if !said.replace(true) {
                done(title);
            }
        })
    };
    let (on_key, on_blur) = (done.clone(), done);
    text_input()
        .value(value)
        .autofocus(true)
        // The old title selected, to type over.
        .select_on_focus()
        .on_blur(move || on_blur(None))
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

/// What `build` makes while `on` holds, and nothing (no space) otherwise.
pub fn when<C: Fn() -> bool + 'static, V: View + 'static, B: Fn() -> V + 'static>(on: C, build: B) -> impl View + use<C, V, B> {
    zax::switch(on, move |on| if on { AnyView::new(build()) } else { nothing() })
}

/// The head of a page shown in place of the chat: its title, and the way back to the chat.
pub fn page_head(win: super::state::Shared, title: impl Fn() -> String + 'static) -> impl View {
    page_head_with(win, title, nothing())
}

/// `page_head` with the page's own buttons at its end.
pub fn page_head_with(win: super::state::Shared, title: impl Fn() -> String + 'static, actions: impl View + 'static) -> impl View {
    let theme = super::theme_now();
    let back = zax::icon_button(Icon::CornerDownLeft).small().on_click(move || win.leave_page()).tooltip("Back (Esc)");
    let title = rich(move || vec![span(title()).weight(600)]).size(typo::TITLE).elide().grow(1.0).min_width(0.0);
    column((bar(HEADER_HEIGHT, space::M, (back, title, actions)).background(theme.surface), zax::separator()))
}

/// `view` at the end of a column `width` wide.
pub fn end<V: View + 'static>(view: V, width: f32) -> impl View {
    row((view,)).width(width).layout(|s| s.justify_content = zax::taffy::JustifyContent::END)
}

/// `mark` in the middle of the first line, `line` high, of the text that wraps beside it.
pub fn on_first_line<V: View + 'static>(mark: V, line: f32) -> impl View {
    row((mark,)).align_center().height(line).layout(|s| s.flex_shrink = 0.0)
}

/// A view of nothing, taking no space and no gap.
pub fn nothing() -> AnyView {
    AnyView::new(zax::empty())
}

/// A view built by `build` with the `Cx` (its clipboard, its window), where a view function has
/// none at hand.
pub fn with_cx<V: View + 'static, F: FnOnce(&mut zax::Cx) -> V + 'static>(build: F) -> WithCx<F> {
    WithCx(build)
}

pub struct WithCx<F>(F);

impl<V: View + 'static, F: FnOnce(&mut zax::Cx) -> V + 'static> View for WithCx<F> {
    fn build(self, cx: &mut zax::Cx) -> zax::NodeId {
        (self.0)(cx).build(cx)
    }
}

/// An icon for a button that opens a menu.
pub const MORE: Icon = Icon::Ellipsis;

/// Kirigami's grid unit, logical pixels: the window measures widths in it.
pub const GRID: f32 = 18.0;

/// `n` with its thousands apart, as this computer's locale writes numbers (`62,400`).
pub fn thousands(n: u64) -> String {
    let separator = locale_item(libc::LC_NUMERIC_MASK, libc::THOUSEP).filter(|sep| !sep.is_empty()).unwrap_or_else(|| ",".into());
    grouped(n, &separator)
}

fn grouped(n: u64, separator: &str) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push_str(separator);
        }
        out.push(digit);
    }
    out
}

/// A day, from unix seconds, as this computer's locale writes a short date (`18.12.2026`,
/// `12/18/2026`), in its time zone.
pub fn short_date(secs: i64) -> String {
    let at = secs as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`; the locale is made, used and freed here, and
    // strftime_l writes at most `out.len()` bytes.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&at, &mut tm);
        let locale = libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), std::ptr::null_mut());
        if !locale.is_null() {
            let mut out = [0u8; 64];
            let n = libc::strftime_l(out.as_mut_ptr().cast(), out.len(), c"%x".as_ptr(), &tm, locale);
            libc::freelocale(locale);
            if n > 0 {
                return String::from_utf8_lossy(&out[..n]).into_owned();
            }
        }
        format!("{}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
    }
}

/// What the locale of the categories `mask` (from the environment) says for `item`.
fn locale_item(mask: libc::c_int, item: libc::nl_item) -> Option<String> {
    // SAFETY: the locale is made, read and freed here; nl_langinfo_l's string is copied before.
    unsafe {
        let locale = libc::newlocale(mask, c"".as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return None;
        }
        let said = libc::nl_langinfo_l(item, locale);
        let out = (!said.is_null()).then(|| std::ffi::CStr::from_ptr(said).to_string_lossy().into_owned());
        libc::freelocale(locale);
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn thousands_are_grouped_by_three() {
        assert_eq!(super::grouped(950, ","), "950");
        assert_eq!(super::grouped(62_400, ","), "62,400");
        assert_eq!(super::grouped(1_234_567, "."), "1.234.567");
    }
}
