//! An image on the clipboard, ready to go with a message: scaled down to
//! what Claude looks at and encoded small enough for it to take
//! (`clipboard.cpp`, with Qt's image classes). And text selected in the
//! chat, for the middle button to paste.

// `encode_rgba` and `image_from_offer` are there for the tests.
#[cfg_attr(not(test), allow(dead_code))]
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

/// The longest edge an image is sent with; larger ones are scaled down
/// (`max_edge` in `clipboard.cpp`).
#[cfg(test)]
const MAX_EDGE: u32 = 2000;

/// An encoded image and its media type.
pub struct Encoded {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// The clipboard's image, if it holds one. Needs the Qt application.
pub fn image() -> Option<Encoded> {
    let mut media_type = String::new();
    let bytes = ffi::clipboard_image(&mut media_type);
    (!bytes.is_empty()).then_some(Encoded { media_type, bytes })
}

/// The names of the image files a message takes as images, as if pasted;
/// any other file is attached as it is. (An SVG is text an agent reads.)
const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// The image file at `path` encoded as a pasted image, if its name says it
/// is one and Qt reads it as one.
pub fn image_file(path: &std::path::Path) -> Option<Encoded> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return None;
    }
    let mut media_type = String::new();
    let bytes = ffi::image_file(path.to_str()?, &mut media_type);
    (!bytes.is_empty()).then_some(Encoded { media_type, bytes })
}

/// An image's bytes (PNG, JPEG, …) encoded as a pasted image, if Qt reads them as one. Needs no
/// Qt application: the zax window pastes with it.
/// An image file's bytes as pixels to draw (premultiplied RGBA, row after row), shrunk to
/// `max_edge` pixels a side unless 0: what Qt reads, as the Qt window shows it.
pub fn decode(bytes: &[u8], max_edge: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (mut width, mut height) = (0, 0);
    let pixels = ffi::decode_rgba(bytes, max_edge, &mut width, &mut height);
    (!pixels.is_empty()).then_some((width, height, pixels))
}

pub fn image_bytes(bytes: &[u8]) -> Option<Encoded> {
    let mut media_type = String::new();
    let encoded = ffi::image_bytes(bytes, &mut media_type);
    (!encoded.is_empty()).then_some(Encoded { media_type, bytes: encoded })
}

/// Text selected with the mouse, for the middle button to paste. Needs
/// the Qt application.
pub fn set_selection(text: &str) {
    ffi::set_selection_text(text);
}

#[cfg(test)]
fn encode(width: u32, height: u32, pixels: &[u8]) -> Encoded {
    let mut media_type = String::new();
    let bytes = ffi::encode_rgba(width, height, pixels, &mut media_type);
    Encoded { media_type, bytes }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG's size, from its header.
    fn png_size(bytes: &[u8]) -> (u32, u32) {
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        (word(16), word(20))
    }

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

    #[test]
    fn image_files_are_encoded_as_pasted_ones() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.PNG");
        std::fs::write(&png, encode(40, 30, &[120; 40 * 30 * 4]).bytes).unwrap();
        let encoded = image_file(&png).expect("an image");
        assert_eq!((encoded.media_type.as_str(), png_size(&encoded.bytes)), ("image/png", (40, 30)));
        // Not an image, whatever its name; and not one by its name.
        let fake = dir.path().join("fake.png");
        std::fs::write(&fake, b"hello").unwrap();
        assert!(image_file(&fake).is_none());
        let renamed = dir.path().join("shot.txt");
        std::fs::copy(&png, &renamed).unwrap();
        assert!(image_file(&renamed).is_none());
    }

    #[test]
    fn pasted_bytes_are_encoded_as_files_are() {
        let png = encode(4000, 1000, &[90; 4000 * 1000 * 4]).bytes;
        let encoded = image_bytes(&png).expect("an image");
        assert_eq!((encoded.media_type.as_str(), png_size(&encoded.bytes)), ("image/png", (MAX_EDGE, 500)));
        assert!(image_bytes(b"not an image").is_none());
    }

    #[test]
    fn image_bytes_are_decoded_to_pixels_shrunk_to_an_edge() {
        let png = encode(400, 100, &[200; 400 * 100 * 4]).bytes;
        let (w, h, px) = decode(&png, 0).expect("pixels");
        assert_eq!((w, h, px.len()), (400, 100, 400 * 100 * 4));
        let (w, h, _) = decode(&png, 64).expect("pixels");
        assert_eq!((w, h), (64, 16));
        assert!(decode(b"not an image", 0).is_none());
    }

    #[test]
    fn a_small_image_stays_as_it_is_in_png() {
        let encoded = encode(300, 200, &[200; 300 * 200 * 4]);
        assert_eq!(encoded.media_type, "image/png");
        assert_eq!(png_size(&encoded.bytes), (300, 200));
    }

    #[test]
    fn a_large_image_is_scaled_to_fit() {
        let encoded = encode(4000, 1000, &[90; 4000 * 1000 * 4]);
        assert_eq!(encoded.media_type, "image/png");
        assert_eq!(png_size(&encoded.bytes), (MAX_EDGE, 500));
    }

    #[test]
    fn an_image_too_heavy_for_png_goes_as_jpeg() {
        // Noise doesn't compress: as a PNG it is far over 3.75 MB.
        let mut state = 0x2545_f491_u32;
        let pixels: Vec<u8> = (0..1800 * 1800 * 4)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        let encoded = encode(1800, 1800, &pixels);
        assert_eq!(encoded.media_type, "image/jpeg");
        assert!(encoded.bytes.starts_with(b"\xff\xd8\xff"));
        assert!(encoded.bytes.len() <= 3_750_000, "{}", encoded.bytes.len());
    }
}
