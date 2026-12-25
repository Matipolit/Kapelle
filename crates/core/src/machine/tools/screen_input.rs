//! ScreenInput: clicks, keys and text for the apps on the project's invisible screen on the PC. The
//! service finds the screen and sends them (`machine::server::input`); this is the call's input,
//! checked whole before any of it is done, and the answer's words.

use serde_json::Value;

use super::{Args, tool_use_error};
use crate::machine::output::ToolOutput;
use crate::machine::server::screen::Shot;

/// The most one call may ask for.
const MAX_ACTIONS: usize = 100;
const MAX_TEXT: usize = 20_000;
const MAX_NOTCHES: i64 = 100;
/// How long one `wait` may be, and all of a call's.
const MAX_WAIT_MS: u64 = 10_000;
const MAX_WAITS_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// A place on the screen, in its pixels.
pub type Point = (f64, f64);

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Move(Point),
    /// `at`: `None` where the pointer is. `keys`: held meanwhile.
    Click { button: Button, times: u8, at: Option<Point>, keys: Vec<Key> },
    Drag { from: Point, to: Point, keys: Vec<Key> },
    /// By notches of the wheel: down, or to the right, is positive.
    Scroll { at: Option<Point>, notches: i64, sideways: bool },
    Type(String),
    /// Pressed in order, and released in the opposite one.
    Keys(Vec<Key>),
    Wait(u64),
}

/// A key of a US keyboard, by its evdev code, and whether it takes Shift to have its character; or
/// a character it doesn't have.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Code(u32),
    Char(char),
}

pub const SHIFT: u32 = 42;

/// The keys that have a name: their evdev codes.
const NAMED: &[(&str, u32)] = &[
    ("ctrl", 29), ("control", 29), ("shift", SHIFT), ("alt", 56), ("altgr", 100), ("super", 125), ("meta", 125), ("win", 125), ("cmd", 125),
    ("enter", 28), ("return", 28), ("escape", 1), ("esc", 1), ("tab", 15), ("backspace", 14), ("delete", 111), ("del", 111), ("insert", 110),
    ("space", 57), ("home", 102), ("end", 107), ("pageup", 104), ("pagedown", 109), ("up", 103), ("down", 108), ("left", 105), ("right", 106),
    ("arrowup", 103), ("arrowdown", 108), ("arrowleft", 105), ("arrowright", 106), ("capslock", 58), ("menu", 127), ("print", 99), ("printscreen", 99),
    ("f1", 59), ("f2", 60), ("f3", 61), ("f4", 62), ("f5", 63), ("f6", 64), ("f7", 65), ("f8", 66), ("f9", 67), ("f10", 68),
    ("f11", 87), ("f12", 88),
];

/// The US keyboard's characters: each row's first code, without Shift and with it.
const ROWS: &[(u32, &str, &str)] = &[
    (2, "1234567890-=", "!@#$%^&*()_+"),
    (16, "qwertyuiop[]", "QWERTYUIOP{}"),
    (30, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
    (43, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
];

/// The key with the character `c` on a US keyboard, and whether it takes Shift.
pub fn us_key(c: char) -> Option<(u32, bool)> {
    match c {
        '\n' => return Some((28, false)),
        '\t' => return Some((15, false)),
        ' ' => return Some((57, false)),
        _ => {}
    }
    ROWS.iter().find_map(|(first, plain, shifted)| {
        let at = |row: &str| row.chars().position(|known| known == c).map(|at| first + at as u32);
        at(plain).map(|code| (code, false)).or_else(|| at(shifted).map(|code| (code, true)))
    })
}

/// `ctrl+shift+s`, `Return`, `alt+F4`, `ctrl++`, as the keys to hold, in order.
fn keys(text: &str) -> Result<Vec<Key>, String> {
    let text = text.trim();
    // A `+` at the end, or alone, is the key itself.
    let (names, plus) = match text.strip_suffix('+') {
        Some(rest) if rest.is_empty() || rest.ends_with('+') => (rest.trim_end_matches('+'), true),
        _ => (text, false),
    };
    let mut found = Vec::new();
    for name in names.split('+').map(str::trim).filter(|_| !names.is_empty()) {
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            add_char(&mut found, c);
            continue;
        }
        let plain = name.to_lowercase().replace([' ', '_', '-'], "");
        if let Some(c) = match plain.as_str() { "plus" => Some('+'), "minus" => Some('-'), _ => None } {
            add_char(&mut found, c);
            continue;
        }
        let code = NAMED.iter().find(|(known, _)| *known == plain).map(|(_, code)| *code);
        found.push(Key::Code(code.ok_or_else(|| format!("no key is called \"{name}\""))?));
    }
    if plus {
        add_char(&mut found, '+');
    }
    if found.is_empty() {
        return Err("no key is named".into());
    }
    Ok(found)
}

/// The key of `c`, after Shift if it takes that and nothing holds it yet. A letter with others held
/// is the key: `ctrl+S` is Ctrl and S.
fn add_char(found: &mut Vec<Key>, c: char) {
    let alone = found.is_empty();
    match us_key(c) {
        Some((code, shifted)) => {
            if shifted && !found.contains(&Key::Code(SHIFT)) && (alone || !c.is_ascii_uppercase()) {
                found.push(Key::Code(SHIFT));
            }
            found.push(Key::Code(code));
        }
        None => found.push(Key::Char(c)),
    }
}

/// The call's input: what to do, in order, and the picture to take after.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub actions: Vec<Action>,
    pub shot: Option<Shot>,
}

/// Reads the call's input for a screen of `width` by `height` pixels. Anything wrong in any of the
/// actions refuses them all: none is done.
pub fn parse(input: &Value, width: u32, height: u32) -> Result<Input, ToolOutput> {
    let args = Args::new("ScreenInput", input, &["actions", "screenshot"])?;
    let shot = match args.opt_string("screenshot")? {
        None | Some("screen") => Some(Shot::Screen),
        Some("active") => Some(Shot::ActiveWindow),
        Some("none") => None,
        Some(other) => return Err(args.invalid(format!("The parameter `screenshot` is \"{other}\"; it is \"screen\", \"active\" or \"none\""))),
    };
    let listed = args.get("actions").and_then(Value::as_array).filter(|listed| !listed.is_empty());
    let Some(listed) = listed else { return Err(args.invalid("The required parameter `actions` is a list of at least one action".into())) };
    if listed.len() > MAX_ACTIONS {
        return Err(args.invalid(format!("`actions` has {} actions; one call takes {MAX_ACTIONS} at most", listed.len())));
    }
    let mut actions = Vec::new();
    for (at, given) in listed.iter().enumerate() {
        actions.push(action(given, width, height).map_err(|why| args.invalid(format!("Action {} (nothing was done): {why}", at + 1)))?);
    }
    let waits: u64 = actions.iter().map(|action| if let Action::Wait(ms) = action { *ms } else { 0 }).sum();
    if waits > MAX_WAITS_MS {
        return Err(args.invalid(format!("The waits are {waits} ms together; one call takes {MAX_WAITS_MS} at most")));
    }
    Ok(Input { actions, shot })
}

const FIELDS: [&str; 10] = ["action", "x", "y", "to_x", "to_y", "text", "keys", "amount", "sideways", "ms"];

fn action(given: &Value, width: u32, height: u32) -> Result<Action, String> {
    let fields = given.as_object().ok_or("it isn't an object")?;
    if let Some(extra) = fields.keys().find(|key| !FIELDS.contains(&key.as_str())) {
        return Err(format!("it has an unexpected `{extra}`"));
    }
    let name = given["action"].as_str().ok_or("it has no `action`")?;
    let point = |x: &str, y: &str| -> Result<Option<Point>, String> {
        match (&given[x], &given[y]) {
            (Value::Null, Value::Null) => Ok(None),
            (at_x, at_y) => {
                let (Some(at_x), Some(at_y)) = (at_x.as_f64(), at_y.as_f64()) else { return Err(format!("`{x}` and `{y}` are both numbers, or neither is given")) };
                if !(0.0..f64::from(width)).contains(&at_x) || !(0.0..f64::from(height)).contains(&at_y) {
                    return Err(format!("{at_x},{at_y} isn't on the screen, which is {width}x{height}"));
                }
                Ok(Some((at_x, at_y)))
            }
        }
    };
    let at = || point("x", "y");
    let there = || at()?.ok_or_else(|| format!("`{name}` needs `x` and `y`"));
    let held = || given["keys"].as_str().map_or(Ok(Vec::new()), keys);
    let click = |button, times| Ok(Action::Click { button, times, at: at()?, keys: held()? });
    match name {
        "move" => Ok(Action::Move(there()?)),
        "click" => click(Button::Left, 1),
        "double_click" => click(Button::Left, 2),
        "triple_click" => click(Button::Left, 3),
        "right_click" => click(Button::Right, 1),
        "middle_click" => click(Button::Middle, 1),
        "drag" => Ok(Action::Drag { from: there()?, to: point("to_x", "to_y")?.ok_or("`drag` needs `to_x` and `to_y`")?, keys: held()? }),
        "scroll" => {
            let notches = given["amount"].as_i64().filter(|notches| *notches != 0 && notches.abs() <= MAX_NOTCHES);
            let notches = notches.ok_or_else(|| format!("`scroll` needs an `amount`: notches of the wheel, down positive and up negative, {MAX_NOTCHES} at most"))?;
            Ok(Action::Scroll { at: at()?, notches, sideways: given["sideways"].as_bool() == Some(true) })
        }
        "type" => {
            let text = given["text"].as_str().filter(|text| !text.is_empty()).ok_or("`type` needs a `text`")?.replace("\r\n", "\n");
            if text.chars().count() > MAX_TEXT {
                return Err(format!("its text is over {MAX_TEXT} characters"));
            }
            if let Some(c) = text.chars().find(|c| c.is_control() && !matches!(c, '\n' | '\t')) {
                return Err(format!("its text has a control character ({}); use `key` for keys", c.escape_unicode()));
            }
            Ok(Action::Type(text))
        }
        "key" => Ok(Action::Keys(given["keys"].as_str().ok_or("`key` needs `keys`, such as \"ctrl+s\" or \"Return\"".into()).and_then(keys)?)),
        "wait" => {
            let ms = given["ms"].as_u64().filter(|ms| *ms <= MAX_WAIT_MS);
            Ok(Action::Wait(ms.ok_or_else(|| format!("`wait` needs `ms`, {MAX_WAIT_MS} at most"))?))
        }
        other => Err(format!("`{other}` isn't an action")),
    }
}

/// How much of a typed text a step shows in a row.
const SHOWN_TEXT: usize = 60;

/// What the call does, a line for each action, as the user reads it: in full, what they are asked
/// about; `short`: for its row. As much as `input` says, whatever is wrong with it.
pub fn steps(input: &Value, short: bool) -> Vec<String> {
    let said = |given: &Value| {
        let number = |key: &str| given[key].as_f64().map(|n| n.to_string()).unwrap_or_default();
        let at = |x: &str, y: &str| if given[x].is_null() { String::new() } else { format!(" {},{}", number(x), number(y)) };
        let held = given["keys"].as_str().map(|keys| format!(" with {keys}")).unwrap_or_default();
        let name = given["action"].as_str().unwrap_or("?").replace('_', " ");
        match name.as_str() {
            "type" => {
                let text = given["text"].as_str().unwrap_or_default();
                let cut = short && text.chars().count() > SHOWN_TEXT;
                let shown: String = if cut { text.chars().take(SHOWN_TEXT).chain(['…']).collect() } else { text.to_owned() };
                format!("type “{}”", if short { shown.replace('\n', "⏎") } else { shown })
            }
            "key" => format!("press {}", given["keys"].as_str().unwrap_or("?")),
            "drag" => format!("drag{} to{}{held}", at("x", "y"), at("to_x", "to_y")),
            "scroll" => format!("scroll{} by {}{}", at("x", "y"), number("amount"), if given["sideways"] == true { " sideways" } else { "" }),
            "wait" => format!("wait {} ms", number("ms")),
            _ => format!("{name}{}{held}", at("x", "y")),
        }
    };
    input["actions"].as_array().map(|listed| listed.iter().map(said).collect()).unwrap_or_default()
}

/// What the answer adds when `actions` typed something a US keyboard doesn't have, which an app may
/// not have taken: KWin gives it as an input method does, and X11 has none here (tried with Kate).
pub fn strange_text(actions: &[Action]) -> Option<String> {
    let strange = actions.iter().find_map(|action| if let Action::Type(text) = action { text.chars().find(|c| us_key(*c).is_none()) } else { None })?;
    Some(format!(" “{strange}” isn't on a US keyboard: an X11 app, and some others, won't have taken it; check, and paste it if so."))
}

/// The answer where there is no invisible screen: the desktop there is a person's.
pub fn no_screen(missing: &[String]) -> ToolOutput {
    ToolOutput::error(format!(
        "There is no invisible screen on this PC ({} not installed), and Kapelle never clicks or types on its desktop.",
        missing.join(", ")
    ))
}

/// The answer when the input itself isn't as it should be for the screen's KWin.
pub fn refused(message: &str) -> ToolOutput {
    tool_use_error(message)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::machine::output::Block;

    fn parsed(actions: Value) -> Result<Vec<Action>, String> {
        parse(&json!({ "actions": actions }), 1920, 1080).map(|input| input.actions).map_err(|out| match &out.blocks[0] {
            Block::Text(text) => text.clone(),
            other => panic!("{other:?}"),
        })
    }

    #[test]
    fn each_action_is_read() {
        let code = Key::Code;
        assert_eq!(
            parsed(json!([
                { "action": "move", "x": 1, "y": 2.5 },
                { "action": "click", "x": 10, "y": 20 },
                { "action": "click", "keys": "ctrl+shift" },
                { "action": "double_click", "x": 10, "y": 20 },
                { "action": "right_click" },
                { "action": "drag", "x": 1, "y": 1, "to_x": 5, "to_y": 6 },
                { "action": "scroll", "x": 3, "y": 4, "amount": -2 },
                { "action": "scroll", "amount": 1, "sideways": true },
                { "action": "type", "text": "é\r\n" },
                { "action": "key", "keys": "ctrl+S" },
                { "action": "wait", "ms": 100 },
            ]))
            .unwrap(),
            [
                Action::Move((1.0, 2.5)),
                Action::Click { button: Button::Left, times: 1, at: Some((10.0, 20.0)), keys: vec![] },
                Action::Click { button: Button::Left, times: 1, at: None, keys: vec![code(29), code(SHIFT)] },
                Action::Click { button: Button::Left, times: 2, at: Some((10.0, 20.0)), keys: vec![] },
                Action::Click { button: Button::Right, times: 1, at: None, keys: vec![] },
                Action::Drag { from: (1.0, 1.0), to: (5.0, 6.0), keys: vec![] },
                Action::Scroll { at: Some((3.0, 4.0)), notches: -2, sideways: false },
                Action::Scroll { at: None, notches: 1, sideways: true },
                Action::Type("é\n".into()),
                Action::Keys(vec![code(29), code(31)]),
                Action::Wait(100),
            ]
        );
    }

    #[test]
    fn keys_by_name_and_character() {
        let codes = |text: &str| keys(text).unwrap();
        let code = Key::Code;
        assert_eq!(codes("Return"), [code(28)]);
        assert_eq!(codes("Page_Down"), codes("pagedown"));
        assert_eq!(codes("alt+F4"), [code(56), code(62)]);
        // A character that takes Shift gets it, unless it is there; a capital with others is its key.
        assert_eq!(codes("?"), [code(SHIFT), code(53)]);
        assert_eq!(codes("ctrl+shift+?"), [code(29), code(SHIFT), code(53)]);
        assert_eq!(codes("A"), [code(SHIFT), code(30)]);
        assert_eq!(codes("ctrl+A"), [code(29), code(30)]);
        assert_eq!(codes("+"), [code(SHIFT), code(13)]);
        assert_eq!(codes("ctrl++"), [code(29), code(SHIFT), code(13)]);
        assert_eq!((codes("ctrl+plus"), codes("minus")), (codes("ctrl++"), codes("-")));
        assert_eq!(codes("ctrl+ł"), [code(29), Key::Char('ł')]);
        for wrong in ["", "ctrl+", "hyper+x", "ctrl+nokey"] {
            assert!(keys(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_us_keyboard() {
        for (c, code, shifted) in [('a', 30, false), ('Z', 44, true), ('0', 11, false), (')', 11, true), ('=', 13, false), ('\\', 43, false), ('/', 53, false), ('~', 41, true), (' ', 57, false), ('\n', 28, false)] {
            assert_eq!(us_key(c), Some((code, shifted)), "{c}");
        }
        assert_eq!(us_key('é'), None);
        let printable = (0x20..0x7f_u8).map(char::from).filter(|c| us_key(*c).is_none()).collect::<Vec<_>>();
        assert!(printable.is_empty(), "{printable:?}");
    }

    #[test]
    fn one_wrong_action_refuses_them_all() {
        let wrong = |action: Value| parsed(json!([{ "action": "click" }, action])).unwrap_err();
        for (action, why) in [
            (json!({ "action": "click", "x": 1920, "y": 5 }), "1920,5 isn't on the screen, which is 1920x1080"),
            (json!({ "action": "click", "x": 5 }), "`x` and `y` are both numbers"),
            (json!({ "action": "move" }), "`move` needs `x` and `y`"),
            (json!({ "action": "drag", "x": 1, "y": 1 }), "`drag` needs `to_x` and `to_y`"),
            (json!({ "action": "scroll", "amount": 0 }), "`scroll` needs an `amount`"),
            (json!({ "action": "type", "text": "" }), "`type` needs a `text`"),
            (json!({ "action": "type", "text": "a\u{1b}" }), "control character"),
            (json!({ "action": "key" }), "`key` needs `keys`"),
            (json!({ "action": "key", "keys": "hyper+x" }), "no key is called \"hyper\""),
            (json!({ "action": "wait", "ms": 60000 }), "`wait` needs `ms`"),
            (json!({ "action": "press" }), "`press` isn't an action"),
            (json!({ "action": "click", "button": 2 }), "unexpected `button`"),
            (json!("click"), "it isn't an object"),
        ] {
            let said = wrong(action);
            assert!(said.contains("Action 2 (nothing was done)") && said.contains(why), "{said}");
        }
        assert!(parsed(json!([])).is_err());
        assert!(parsed(json!(vec![json!({ "action": "wait", "ms": 9000 }); 4])).unwrap_err().contains("36000 ms together"));
        assert!(parsed(json!(vec![json!({ "action": "click" }); 101])).is_err());
        assert!(parse(&json!({ "actions": [{ "action": "click" }], "screenshot": "all" }), 9, 9).is_err());
    }

    #[test]
    fn the_picture_after() {
        let shot = |screenshot: Value| parse(&json!({ "actions": [{ "action": "click" }], "screenshot": screenshot }), 9, 9).unwrap().shot;
        assert_eq!([shot(Value::Null), shot(json!("screen")), shot(json!("active")), shot(json!("none"))], [Some(Shot::Screen), Some(Shot::Screen), Some(Shot::ActiveWindow), None]);
    }

    #[test]
    fn text_an_x11_app_may_not_take_is_said() {
        assert!(strange_text(&[Action::Type("plain ~\n".into()), Action::Wait(1)]).is_none());
        assert!(strange_text(&[Action::Type("a".into()), Action::Type("zażółć".into())]).unwrap().contains("“ż”"));
    }

    #[test]
    fn steps_are_said_for_the_user() {
        let long = "x".repeat(80);
        let input = json!({ "actions": [
            { "action": "double_click", "x": 10, "y": 20.5 },
            { "action": "click", "x": 1, "y": 2, "keys": "ctrl" },
            { "action": "drag", "x": 1, "y": 2, "to_x": 3, "to_y": 4 },
            { "action": "scroll", "amount": -3 },
            { "action": "type", "text": format!("a\n{long}") },
            { "action": "key", "keys": "ctrl+s" },
            { "action": "wait", "ms": 200 },
        ] });
        let all = steps(&input, false);
        assert_eq!(all, ["double click 10,20.5".to_string(), "click 1,2 with ctrl".into(), "drag 1,2 to 3,4".into(), "scroll by -3".into(), format!("type “a\n{long}”"), "press ctrl+s".into(), "wait 200 ms".into()]);
        assert_eq!(steps(&input, true)[4], format!("type “a⏎{}…”", "x".repeat(58)));
        assert!(steps(&json!({}), true).is_empty());
    }
}
