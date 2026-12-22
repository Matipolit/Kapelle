//! Images attached to a message or pasted, ready to go with it: scaled down to what Claude looks
//! at and encoded small enough for it to take. And images decoded, for the window to draw.

use std::collections::HashSet;
use std::io::{BufRead, Cursor, Seek};
use std::path::Path;
use std::sync::LazyLock;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, Rgb, RgbImage, RgbaImage};
use resvg::usvg::fontdb;
use resvg::{tiny_skia, usvg};

/// The longest edge an image is sent with; larger ones are scaled down.
const MAX_EDGE: u32 = 2000;

/// What a PNG may weigh before it goes as a JPEG instead: its base64 stays under the 5 MB Claude
/// takes.
const MAX_BYTES: usize = 3_750_000;

/// What an image's pixels may take in memory; one that claims more isn't read.
const MAX_ALLOC: u64 = 512 << 20;

/// The names of the image files a message takes as images, as if pasted;
/// any other file is attached as it is. (An SVG is text an agent reads.)
const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// An encoded image and its media type.
pub struct Encoded {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// The image file at `path` encoded as a pasted image, if its name says it
/// is one and it can be read as one.
pub fn image_file(path: &Path) -> Option<Encoded> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return None;
    }
    encode(read(ImageReader::open(path).ok()?, MAX_ALLOC)?)
}

/// An image's bytes (PNG, JPEG, …) encoded as a pasted image, if they can be read as one.
pub fn image_bytes(bytes: &[u8]) -> Option<Encoded> {
    encode(read(ImageReader::new(Cursor::new(bytes)), MAX_ALLOC)?)
}

/// An image file's bytes as pixels to draw (premultiplied RGBA, row after row), shrunk to
/// `max_edge` pixels a side unless 0: a thumbnail needs no more on the GPU. An SVG is drawn.
pub fn decode(bytes: &[u8], max_edge: u32) -> Option<(u32, u32, Vec<u8>)> {
    let Some(image) = read(ImageReader::new(Cursor::new(bytes)), MAX_ALLOC) else { return draw_svg(bytes, max_edge) };
    let mut image = image.into_rgba8();
    premultiply(&mut image);
    let image = match max_edge {
        0 => image,
        edge => fit(image.into(), edge).into_rgba8(),
    };
    Some((image.width(), image.height(), image.into_raw()))
}

/// An SVG drawn at the size it gives itself, or at `max_edge` pixels a side (0: `MAX_EDGE`) if
/// that is larger, as `decode` gives pixels.
fn draw_svg(bytes: &[u8], max_edge: u32) -> Option<(u32, u32, Vec<u8>)> {
    /// Looked up when an SVG first has words.
    static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| usvg::FontdbResolver::new(system_fonts));
    let source = std::str::from_utf8(bytes).ok()?;
    let mut resolvers = usvg::Resolvers::default();
    // What it holds itself is drawn; another file of the disk, which it may name, is not.
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    if source.contains("<text") {
        resolvers.font = &*FONTS;
    }
    let tree = usvg::Tree::from_str(source, &usvg::Options::default(), &resolvers).ok()?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let edge = if max_edge == 0 { MAX_EDGE } else { max_edge };
    let scale = (edge as f32 / width.max(height)).min(1.0);
    let pixels = |length: f32| ((length * scale).round() as u32).clamp(1, edge);
    let mut drawn = tiny_skia::Pixmap::new(pixels(width), pixels(height))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut drawn.as_mut());
    Some((drawn.width(), drawn.height(), drawn.take()))
}

/// The computer's fonts. What "serif" and the like stand for is read from fontconfig's files,
/// which may name a font that isn't there; one that is stands in for it, or words asking for
/// nothing else wouldn't be drawn.
fn system_fonts() -> fontdb::Database {
    let mut fonts = fontdb::Database::new();
    fonts.load_system_fonts();
    let installed: HashSet<String> = fonts.faces().flat_map(|face| face.families.iter().map(|(name, _)| name.clone())).collect();
    let stand_in = |family: fontdb::Family, known: [&str; 3]| {
        let missing = !installed.contains(fonts.family_name(&family));
        missing.then(|| known.into_iter().find(|name| installed.contains(*name)).or(installed.iter().min().map(String::as_str))).flatten().map(str::to_string)
    };
    let serif = stand_in(fontdb::Family::Serif, ["Noto Serif", "DejaVu Serif", "Liberation Serif"]);
    let sans = stand_in(fontdb::Family::SansSerif, ["Noto Sans", "DejaVu Sans", "Liberation Sans"]);
    let monospace = stand_in(fontdb::Family::Monospace, ["Noto Sans Mono", "DejaVu Sans Mono", "Liberation Mono"]);
    if let Some(name) = serif {
        fonts.set_serif_family(name);
    }
    if let Some(name) = sans {
        fonts.set_sans_serif_family(name);
    }
    if let Some(name) = monospace {
        fonts.set_monospace_family(name);
    }
    fonts
}

/// The image, turned as its camera says, unless its pixels take more than `max_alloc` bytes. What
/// it is comes from its bytes, not its name.
fn read(reader: ImageReader<impl BufRead + Seek>, max_alloc: u64) -> Option<DynamicImage> {
    let mut reader = reader.with_guessed_format().ok()?;
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(max_alloc);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    // The decoder's limits are its own buffers'; the pixels are asked for here.
    limits.reserve(decoder.total_bytes()).ok()?;
    let orientation = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Some(image)
}

/// `image` as it is, or shrunk to `edge` pixels a side.
fn fit(image: DynamicImage, edge: u32) -> DynamicImage {
    if image.width().max(image.height()) <= edge { image } else { image.resize(edge, edge, FilterType::Triangle) }
}

fn encode(image: DynamicImage) -> Option<Encoded> {
    let image = if !image.color().has_alpha() {
        fit(image.into_rgb8().into(), MAX_EDGE)
    } else if image.width().max(image.height()) <= MAX_EDGE {
        image.into_rgba8().into()
    } else {
        // Averaged premultiplied, or what is under see-through pixels would show at their edges.
        let mut pixels = image.into_rgba8();
        premultiply(&mut pixels);
        let mut pixels = fit(pixels.into(), MAX_EDGE).into_rgba8();
        unpremultiply(&mut pixels);
        pixels.into()
    };
    let mut bytes = Vec::new();
    image.write_with_encoder(PngEncoder::new_with_quality(&mut bytes, CompressionType::Default, PngFilter::Adaptive)).ok()?;
    if bytes.len() <= MAX_BYTES {
        return Some(Encoded { media_type: "image/png".into(), bytes });
    }
    let flat = on_white(image);
    for quality in [85, 70, 50] {
        bytes.clear();
        flat.write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, quality)).ok()?;
        if bytes.len() <= MAX_BYTES {
            break;
        }
    }
    Some(Encoded { media_type: "image/jpeg".into(), bytes })
}

/// A JPEG has no transparency: what is see-through is on white.
fn on_white(image: DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let image = image.into_rgba8();
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, a] = image.get_pixel(x, y).0;
        Rgb([r, g, b].map(|value| scaled(value, a) + (255 - a)))
    })
}

fn premultiply(image: &mut RgbaImage) {
    for pixel in image.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        pixel.0 = [scaled(r, a), scaled(g, a), scaled(b, a), a];
    }
}

fn unpremultiply(image: &mut RgbaImage) {
    for pixel in image.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        if a > 0 {
            let whole = |value: u8| ((u32::from(value) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
            pixel.0 = [whole(r), whole(g), whole(b), a];
        }
    }
}

/// `value` × `alpha` / 255, rounded.
fn scaled(value: u8, alpha: u8) -> u8 {
    ((u32::from(value) * u32::from(alpha) + 127) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, ImageFormat, Rgba, RgbaImage};

    /// A PNG's size, from its header.
    fn png_size(bytes: &[u8]) -> (u32, u32) {
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        (word(16), word(20))
    }

    /// Every byte of its pixels `value`, see-through as that says.
    fn flat(width: u32, height: u32, value: u8) -> DynamicImage {
        RgbaImage::from_pixel(width, height, Rgba([value; 4])).into()
    }

    /// Noise, which doesn't compress: as a PNG a large one is far over `MAX_BYTES`.
    fn noise(width: u32, height: u32) -> RgbaImage {
        let mut state = 0x2545_f491_u32;
        RgbaImage::from_fn(width, height, |_, _| {
            Rgba(std::array::from_fn(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            }))
        })
    }

    fn saved(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn image_files_are_encoded_as_pasted_ones() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.PNG");
        std::fs::write(&png, saved(&flat(40, 30, 120), ImageFormat::Png)).unwrap();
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
    fn every_image_extension_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let image = DynamicImage::from(flat(4, 4, 255).into_rgb8());
        for extension in IMAGE_EXTENSIONS {
            let path = dir.path().join(format!("shot.{extension}"));
            std::fs::write(&path, saved(&image, ImageFormat::from_extension(extension).unwrap())).unwrap();
            assert!(image_file(&path).is_some(), "{extension}");
        }
    }

    #[test]
    fn pasted_bytes_are_encoded_as_files_are() {
        let encoded = image_bytes(&saved(&flat(4000, 1000, 90), ImageFormat::Png)).expect("an image");
        assert_eq!((encoded.media_type.as_str(), png_size(&encoded.bytes)), ("image/png", (MAX_EDGE, 500)));
        assert!(image_bytes(b"not an image").is_none());
    }

    #[test]
    fn image_bytes_are_decoded_to_pixels_shrunk_to_an_edge() {
        let png = saved(&flat(400, 100, 200), ImageFormat::Png);
        let (w, h, px) = decode(&png, 0).expect("pixels");
        assert_eq!((w, h, px.len()), (400, 100, 400 * 100 * 4));
        let (w, h, _) = decode(&png, 64).expect("pixels");
        assert_eq!((w, h), (64, 16));
        assert!(decode(b"not an image", 0).is_none());
    }

    #[test]
    fn decoded_pixels_are_premultiplied() {
        let red = RgbaImage::from_pixel(1, 1, Rgba([255, 0, 0, 128])).into();
        assert_eq!(decode(&saved(&red, ImageFormat::Png), 0), Some((1, 1, vec![128, 0, 0, 128])));
    }

    /// What is under a see-through pixel must not show once it is averaged with its neighbours.
    #[test]
    fn a_see_through_edge_keeps_its_colour_when_shrunk() {
        let stripes = RgbaImage::from_fn(MAX_EDGE * 2, 2, |x, _| if x % 2 == 0 { Rgba([255; 4]) } else { Rgba([0; 4]) });
        let encoded = image_bytes(&saved(&stripes.into(), ImageFormat::Png)).expect("an image");
        let shrunk = image::load_from_memory(&encoded.bytes).unwrap().into_rgba8();
        let Rgba([r, g, b, a]) = *shrunk.get_pixel(MAX_EDGE / 2, 0);
        assert!(r > 250 && g > 250 && b > 250, "{r} {g} {b}");
        assert!((100..156).contains(&a), "{a}");
    }

    #[test]
    fn a_photo_turned_by_its_camera_is_upright() {
        // EXIF, little-endian: one entry, orientation (0x0112), a short, 6.
        let exif = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new(&mut jpeg);
        encoder.set_exif_metadata(exif).unwrap();
        flat(40, 20, 90).into_rgb8().write_with_encoder(encoder).unwrap();
        let (w, h, _) = decode(&jpeg, 0).expect("pixels");
        assert_eq!((w, h), (20, 40));
        assert_eq!(png_size(&image_bytes(&jpeg).expect("an image").bytes), (20, 40));
    }

    #[test]
    fn an_svg_is_drawn() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="20" height="20" fill="#f00" fill-opacity="0.5"/></svg>"##;
        let (w, h, pixels) = decode(svg, 0).expect("pixels");
        assert_eq!((w, h, &pixels[..4], &pixels[pixels.len() - 4..]), (40, 20, &[128, 0, 0, 128][..], &[0; 4][..]));
        let (w, h, _) = decode(svg, 10).expect("pixels");
        assert_eq!((w, h), (10, 5));
        // In a message it is a file, text an agent reads.
        assert!(image_bytes(svg).is_none());
    }

    #[test]
    fn an_svgs_words_are_drawn() {
        for family in ["", r#"font-family="sans-serif""#, r#"font-family="monospace""#, r#"font-family="No Such Font""#] {
            let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="20"><text y="15" {family}>Kapelle</text></svg>"#);
            let (_, _, pixels) = decode(svg.as_bytes(), 0).expect("pixels");
            assert!(pixels.iter().any(|value| *value > 0), "nothing was drawn: {family}");
        }
    }

    #[test]
    fn an_svg_that_claims_to_be_huge_is_drawn_small() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1000000" height="500000"/>"#;
        assert_eq!(decode(svg, 0).map(|(w, h, _)| (w, h)), Some((MAX_EDGE, MAX_EDGE / 2)));
    }

    /// An agent's SVG mustn't put another file of the disk into the picture.
    #[test]
    fn an_svg_takes_in_no_other_file() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("other.svg");
        std::fs::write(&other, r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8"/></svg>"#).unwrap();
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image width="8" height="8" href="{}"/></svg>"#, other.display());
        let (_, _, pixels) = decode(svg.as_bytes(), 0).expect("pixels");
        assert!(pixels.iter().all(|value| *value == 0), "the other file was drawn");
    }

    #[test]
    fn a_small_image_stays_as_it_is_in_png() {
        let encoded = encode(flat(300, 200, 200)).unwrap();
        assert_eq!(encoded.media_type, "image/png");
        assert_eq!(png_size(&encoded.bytes), (300, 200));
    }

    #[test]
    fn a_large_image_is_scaled_to_fit() {
        let encoded = encode(flat(4000, 1000, 90)).unwrap();
        assert_eq!(encoded.media_type, "image/png");
        assert_eq!(png_size(&encoded.bytes), (MAX_EDGE, 500));
    }

    #[test]
    fn an_image_too_heavy_for_png_goes_as_jpeg() {
        let encoded = encode(noise(1800, 1800).into()).unwrap();
        assert_eq!(encoded.media_type, "image/jpeg");
        assert!(encoded.bytes.starts_with(b"\xff\xd8\xff"));
        assert!(encoded.bytes.len() <= MAX_BYTES, "{}", encoded.bytes.len());
    }

    #[test]
    fn a_heavy_transparent_png_goes_as_jpeg_on_white() {
        let mut image = noise(2000, 2000);
        // A corner of whole JPEG blocks: noise beside it would spill into a lone pixel.
        for (x, y) in (0..16).flat_map(|x| (0..16).map(move |y| (x, y))) {
            image.put_pixel(x, y, Rgba([0; 4]));
        }
        let encoded = image_bytes(&saved(&image.into(), ImageFormat::Png)).expect("an image");
        assert_eq!(encoded.media_type, "image/jpeg");
        let corner = *image::load_from_memory(&encoded.bytes).unwrap().into_rgb8().get_pixel(0, 0);
        assert!(corner.0.iter().all(|value| *value >= 247), "{corner:?}");
    }

    /// A PNG's checksum of a chunk's type and data.
    fn crc(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), |crc, _| if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 }))
    }

    #[test]
    fn an_image_that_claims_to_be_huge_is_refused() {
        let mut png = saved(&flat(1, 1, 90), ImageFormat::Png);
        png[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        png[20..24].copy_from_slice(&100_000u32.to_be_bytes());
        let sum = crc(&png[12..29]);
        png[29..33].copy_from_slice(&sum.to_be_bytes());
        assert!(decode(&png, 0).is_none());
        assert!(image_bytes(&png).is_none());
    }

    #[test]
    fn an_image_is_read_only_within_its_limit() {
        let png = saved(&flat(100, 100, 90), ImageFormat::Png);
        let within = |bytes| read(ImageReader::new(Cursor::new(&png)), bytes).is_some();
        assert!(within(MAX_ALLOC));
        assert!(!within(100 * 100 * 4 - 1));
    }
}
