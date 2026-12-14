//! Screenshot: an image of the project's invisible screen on the PC, or of its active window. The
//! service finds the screen and takes the picture (`remote::server::screen`); this is the call's
//! input and the answer's words.

use minicbor::bytes::ByteVec;
use serde_json::Value;

use super::Args;
use crate::remote::server::screen::Shot;
use crate::remote::wire::{Block, ToolOutput};

/// The call's input: `window` is `screen` (the default) or `active`.
pub fn parse(input: &Value) -> Result<Shot, ToolOutput> {
    let args = Args::new("Screenshot", input, &["window"])?;
    match args.opt_string("window")? {
        None | Some("screen") => Ok(Shot::Screen),
        Some("active") => Ok(Shot::ActiveWindow),
        Some(other) => Err(args.invalid(format!("The parameter `window` is \"{other}\"; it is \"screen\" or \"active\""))),
    }
}

/// Where the project's screen is, as jobs find it.
fn variables(name: &str, display: Option<&str>) -> String {
    match display {
        Some(display) => format!("WAYLAND_DISPLAY={name} and DISPLAY={display}"),
        None => format!("WAYLAND_DISPLAY={name} (no DISPLAY: Xwayland isn't installed, so X11 apps can't open)"),
    }
}

/// The answer while no app has connected to the screen: nothing runs there to be seen.
pub fn nothing_yet(name: &str, display: Option<&str>) -> ToolOutput {
    ToolOutput::text(format!(
        "Nothing has opened a window on this project's invisible screen yet, so there is nothing to see. \
Apps started with Bash open there: its commands have {} set.",
        variables(name, display)
    ))
}

/// The answer with the picture: a line saying what it is, then the image.
pub fn taken(png: Vec<u8>, shot: Shot, what: &str) -> ToolOutput {
    let block = match super::read::image_block(png) {
        Ok(block) => block,
        Err(message) => return ToolOutput::error(message),
    };
    let of = match shot {
        Shot::Screen => "",
        Shot::ActiveWindow => "The active window of ",
    };
    let what = if of.is_empty() { what.to_owned() } else { lower_first(what) };
    ToolOutput { blocks: vec![Block::Text(format!("{of}{what}")), block], is_error: false, job: None, job_info: None }
}

/// What a picture of the invisible screen is.
pub fn of_screen(name: &str, display: Option<&str>, width: u32, height: u32) -> String {
    format!("This project's invisible screen ({width}x{height}; {}).", variables(name, display))
}

/// What a picture of the PC's desktop is, when there is no invisible screen: `missing` is what it
/// lacks.
pub fn of_desktop(missing: &[String]) -> String {
    format!("This PC's own desktop: there is no invisible screen there ({} not installed), so apps open on the desktop.", missing.join(", "))
}

/// The answer when there is no invisible screen and no desktop to take a picture of.
pub fn no_screen(missing: &[String]) -> ToolOutput {
    ToolOutput::error(format!(
        "There is no invisible screen on this PC ({} not installed), and no desktop is logged in there whose windows could be seen.",
        missing.join(", ")
    ))
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

/// An image block from its bytes, as the API takes it (`read::image_block`).
pub fn block(mime: &str, data: Vec<u8>) -> Block {
    Block::Image { mime: mime.to_owned(), data: ByteVec::from(data) }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_window_is_the_screen_or_the_active_one() {
        assert_eq!(parse(&json!({})).unwrap(), Shot::Screen);
        assert_eq!(parse(&json!({"window": "screen"})).unwrap(), Shot::Screen);
        assert_eq!(parse(&json!({"window": "active"})).unwrap(), Shot::ActiveWindow);
        let wrong = parse(&json!({"window": "kcalc"})).unwrap_err();
        assert!(wrong.is_error);
        assert!(parse(&json!({"region": "all"})).unwrap_err().is_error);
    }

    #[test]
    fn the_answers_say_where_the_screen_is() {
        let text = |out: ToolOutput| match &out.blocks[0] {
            Block::Text(text) => text.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            text(nothing_yet("kapelle-screen-1", Some(":10"))),
            "Nothing has opened a window on this project's invisible screen yet, so there is nothing to see. Apps started with Bash open there: its commands have WAYLAND_DISPLAY=kapelle-screen-1 and DISPLAY=:10 set."
        );
        assert_eq!(of_screen("kapelle-screen-1", None, 1920, 1080), "This project's invisible screen (1920x1080; WAYLAND_DISPLAY=kapelle-screen-1 (no DISPLAY: Xwayland isn't installed, so X11 apps can't open)).");
        assert!(no_screen(&["kwin_wayland".into()]).is_error);
        assert_eq!(of_desktop(&["kwin_wayland".into(), "dbus-run-session".into()]), "This PC's own desktop: there is no invisible screen there (kwin_wayland, dbus-run-session not installed), so apps open on the desktop.");
    }

    #[test]
    fn a_picture_comes_with_what_it_is() {
        let png = {
            let mut bytes = Vec::new();
            image::DynamicImage::new_rgb8(4, 3).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
            bytes
        };
        let out = taken(png.clone(), Shot::ActiveWindow, "This project's invisible screen.");
        assert!(!out.is_error);
        assert_eq!(out.blocks[0], Block::Text("The active window of this project's invisible screen.".into()));
        assert_eq!(out.blocks[1], block("image/png", png));
        assert!(taken(b"not a picture".to_vec(), Shot::Screen, "x").is_error);
    }
}
