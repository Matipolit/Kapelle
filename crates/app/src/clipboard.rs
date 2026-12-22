//! An image on the clipboard, ready to go with a message: scaled down to
//! what Claude looks at and encoded small enough for it to take
//! (`clipboard.cpp`, with Qt's image classes). And text selected in the
//! chat, for the middle button to paste.

// What `images.rs` replaced is here until the Qt window goes.
#[allow(dead_code)]
#[cxx::bridge(namespace = "kapelle")]
mod ffi {
    unsafe extern "C++" {
        include!("kapelle/src/clipboard.h");

        /// The clipboard's image, encoded; empty when it holds none.
        /// `media_type` is set to the encoding's.
        fn clipboard_image(media_type: &mut String) -> Vec<u8>;
        /// Puts `text` where the middle button pastes from, on a system
        /// that has such a place (X11's and Wayland's primary selection).
        fn set_selection_text(text: &str);
        /// The image file at `path`, encoded as `clipboard_image` encodes;
        /// empty when Qt can't read it as an image.
        fn image_file(path: &str, media_type: &mut String) -> Vec<u8>;
        /// An image file's bytes (an image pasted in a window that reads the clipboard itself),
        /// encoded as `clipboard_image` encodes; empty when Qt can't read them as an image.
        fn image_bytes(bytes: &[u8], media_type: &mut String) -> Vec<u8>;
        /// An image file's bytes decoded to premultiplied RGBA, shrunk to `max_edge` (0: not),
        /// its size into `width` and `height`; empty when Qt can't read them.
        fn decode_rgba(bytes: &[u8], max_edge: u32, width: &mut u32, height: &mut u32) -> Vec<u8>;
        /// `pixels` (RGBA, `width` × `height`) encoded as `clipboard_image`
        /// encodes.
        fn encode_rgba(width: u32, height: u32, pixels: &[u8], media_type: &mut String) -> Vec<u8>;
        /// What `clipboard_image` takes from a clipboard holding `text`
        /// and, with `with_image`, a small image.
        fn image_from_offer(text: &str, with_image: bool, media_type: &mut String) -> Vec<u8>;
    }
}

pub use crate::images::Encoded;

/// The clipboard's image, if it holds one. Needs the Qt application.
pub fn image() -> Option<Encoded> {
    let mut media_type = String::new();
    let bytes = ffi::clipboard_image(&mut media_type);
    (!bytes.is_empty()).then_some(Encoded { media_type, bytes })
}

/// Text selected with the mouse, for the middle button to paste. Needs
/// the Qt application.
pub fn set_selection(text: &str) {
    ffi::set_selection_text(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_offer(text: &str, with_image: bool) -> Option<String> {
        let mut media_type = String::new();
        let bytes = ffi::image_from_offer(text, with_image, &mut media_type);
        (!bytes.is_empty()).then_some(media_type)
    }

    #[test]
    fn text_on_the_clipboard_is_pasted_as_text() {
        // Spreadsheet cells come with a picture of them: the text is wanted.
        assert_eq!(from_offer("a\tb\n1\t2", true), None);
        assert_eq!(from_offer("", true).as_deref(), Some("image/png"));
        assert_eq!(from_offer(" \n", true).as_deref(), Some("image/png"));
        assert_eq!(from_offer("words", false), None);
        assert_eq!(from_offer("", false), None);
    }
}
