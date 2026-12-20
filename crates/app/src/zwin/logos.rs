//! The agents' logos, as `crates/app/src/icons/*.svg` has them, for zax's filled icons: each one
//! path on a 24-unit grid, in its brand's colour. Antigravity's gradient is drawn in its blue.

use zax::{Color, Glyph, filled, rgb};

const CLAUDE: &str = "M12 2.2c.46 0 .84.35.88.81l.48 5.65 3.63-4.38a.88.88 0 0 1 1.35 1.12l-3.6 4.4 5.42-1.7a.88.88 0 0 1 .53 1.68l-5.4 1.72 4.86 2.98a.88.88 0 0 1-.92 1.5l-4.86-2.97 2.26 5.21a.88.88 0 0 1-1.61.7l-2.27-5.2-.55 5.65a.88.88 0 0 1-1.75-.17l.55-5.64-3.7 4.33a.88.88 0 0 1-1.34-1.14l3.7-4.33-5.46 1.6a.88.88 0 0 1-.5-1.69l5.45-1.6-4.8-3.07a.88.88 0 0 1 .95-1.48l4.8 3.07-2.16-5.26a.88.88 0 0 1 1.63-.67l2.16 5.25.48-5.65c.04-.46.42-.81.88-.81Z";

const CODEX: &str = "M22.28 9.82a5.98 5.98 0 0 0-.51-4.91 6.05 6.05 0 0 0-6.51-2.9A6.07 6.07 0 0 0 4.98 4.18a5.98 5.98 0 0 0-4 2.9 6.05 6.05 0 0 0 .74 7.1 5.98 5.98 0 0 0 .51 4.91 6.05 6.05 0 0 0 6.51 2.9 5.98 5.98 0 0 0 4.51 2.01 6.06 6.06 0 0 0 5.77-4.21 5.99 5.99 0 0 0 4-2.9 6.06 6.06 0 0 0-.74-7.07Zm-9.02 12.61a4.48 4.48 0 0 1-2.88-1.04l.14-.08 4.78-2.76a.79.79 0 0 0 .39-.68v-6.74l2.02 1.17a.07.07 0 0 1 .04.05v5.58a4.5 4.5 0 0 1-4.49 4.5Zm-9.66-4.13a4.47 4.47 0 0 1-.53-3.01l.14.09 4.78 2.76a.77.77 0 0 0 .78 0l5.84-3.37v2.33a.08.08 0 0 1-.03.06l-4.84 2.79a4.5 4.5 0 0 1-6.14-1.65ZM2.34 7.9a4.49 4.49 0 0 1 2.37-1.97V11.6a.77.77 0 0 0 .39.68l5.81 3.35-2.02 1.17a.08.08 0 0 1-.07 0l-4.83-2.79A4.5 4.5 0 0 1 2.34 7.9Zm16.6 3.86-5.84-3.37 2.02-1.16a.08.08 0 0 1 .07 0l4.83 2.79a4.49 4.49 0 0 1-.68 8.1v-5.68a.79.79 0 0 0-.4-.68Zm2.01-3.02-.14-.09-4.77-2.78a.78.78 0 0 0-.79 0L9.41 9.23V6.9a.07.07 0 0 1 .03-.06l4.83-2.79a4.5 4.5 0 0 1 6.68 4.66ZM8.31 12.86 6.29 11.7a.08.08 0 0 1-.04-.06V6.07a4.5 4.5 0 0 1 7.38-3.45l-.14.08-4.78 2.76a.79.79 0 0 0-.39.68l-.01 6.72Zm1.1-2.37 2.6-1.5 2.6 1.5v3l-2.6 1.5-2.6-1.5v-3Z";

const ANTIGRAVITY: &str = "M12 2.4c1.15 0 2.15.65 2.72 1.72l6.85 13.05c.82 1.56-.56 3.33-2.25 2.72-2.74-.99-5.04-3.36-7.32-3.36s-4.58 2.37-7.32 3.36c-1.69.61-3.07-1.16-2.25-2.72L9.28 4.12C9.85 3.05 10.85 2.4 12 2.4Zm0 4.85-3.95 7.72c1.27-.44 2.55-.92 3.95-.92s2.68.48 3.95.92L12 7.25Z";

/// An agent's logo and its colour, by its provider's id; none for one Kapelle has no logo of.
pub fn logo(provider: &str) -> Option<(Glyph, Color)> {
    match provider {
        "claude" => Some((filled(CLAUDE), rgb(0xD97757))),
        "codex" => Some((filled(CODEX), rgb(0x10A37F))),
        "antigravity" => Some((filled(ANTIGRAVITY), rgb(0x4285F4))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_logos_are_the_svg_files_paths() {
        for (id, file) in [("claude", include_str!("../icons/claude.svg")), ("codex", include_str!("../icons/codex.svg")), ("antigravity", include_str!("../icons/antigravity.svg"))] {
            let zax::Glyph::Filled(path) = super::logo(id).unwrap().0 else { panic!("{id}: not filled") };
            assert!(file.contains(&format!("d=\"{path}\"")), "{id}: the path differs from its SVG file");
        }
    }
}
