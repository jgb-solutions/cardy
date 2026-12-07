//! Text fitting: measures text with the bundled fonts so a template can pick
//! the largest font size that fits its box, instead of letting the renderer
//! wrap mid-word or cut the text with an ellipsis.
//!
//! Widths are the sum of the glyphs' advance widths (no kerning or shaping),
//! which is exact enough for the Latin-script text these cards carry. Every
//! fit leaves a small safety margin so the renderer's own line breaking never
//! needs more lines than measured here.

use std::sync::LazyLock;

use skrifa::{
    FontRef, MetadataProvider,
    instance::{Location, Size},
    metrics::GlyphMetrics,
};

use super::{BAGEL_FAT_ONE, NOTO_SANS};

/// Share of the box width a measured line may use.
const SAFETY: f32 = 0.96;
/// Advance used for a character the font lacks (drawn by a fallback font).
const MISSING_EM: f32 = 0.6;

/// One bundled font at one weight, measuring in ems.
pub(crate) struct Face {
    font: FontRef<'static>,
    location: Location,
}

impl Face {
    fn new(data: &'static [u8], weight: Option<f32>) -> Option<Self> {
        let font = FontRef::new(data).ok()?;
        let location = match weight {
            Some(w) => font.axes().location([("wght", w)]),
            None => Location::default(),
        };
        Some(Self { font, location })
    }

    /// Width of `text` in pixels at `px`.
    pub(crate) fn width(&self, text: &str, px: f32) -> f32 {
        let metrics = GlyphMetrics::new(&self.font, Size::new(1.0), &self.location);
        let charmap = self.font.charmap();
        let ems: f32 = text
            .chars()
            .map(|c| {
                charmap
                    .map(c)
                    .and_then(|g| metrics.advance_width(g))
                    .unwrap_or(MISSING_EM)
            })
            .sum();
        ems * px
    }

    /// Lines `text` takes at `px` in a box `width` wide, breaking at spaces, or
    /// `None` when one word alone is wider than the box (it would be split).
    pub(crate) fn lines(&self, text: &str, px: f32, width: f32) -> Option<usize> {
        let max = width * SAFETY;
        let space = self.width(" ", px);
        let mut lines = 1;
        let mut line = 0.0_f32;
        for word in text.split_whitespace() {
            let w = self.width(word, px);
            if w > max {
                return None;
            }
            if line == 0.0 {
                line = w;
            } else if line + space + w <= max {
                line += space + w;
            } else {
                lines += 1;
                line = w;
            }
        }
        Some(lines)
    }

    /// Whether `text` fits on one line at `px` in a box `width` wide.
    pub(crate) fn fits(&self, text: &str, px: f32, width: f32) -> bool {
        self.width(text, px) <= width * SAFETY
    }
}

/// Bagel Fat One, the demo theme's headings.
pub(crate) static HEADING: LazyLock<Option<Face>> =
    LazyLock::new(|| Face::new(BAGEL_FAT_ONE, None));
/// Noto Sans at weight 700, the demo theme's footer.
pub(crate) static SANS_BOLD: LazyLock<Option<Face>> =
    LazyLock::new(|| Face::new(NOTO_SANS, Some(700.0)));

/// Splits `text` after its last `/`, keeping the page's slug whole on the
/// second line; `None` when there is no `/` with text after it.
pub(crate) fn split_at_last_slash(text: &str) -> Option<(&str, &str)> {
    let i = text.rfind('/')?;
    let (a, b) = text.split_at(i + 1);
    (!b.is_empty()).then_some((a, b))
}

/// Splits `text` in two after a `/` or `-`, at the point that makes the longer
/// half shortest, so a long address never breaks inside a word.
pub(crate) fn split_at_separator<'a>(
    face: &Face,
    text: &'a str,
    px: f32,
) -> Option<(&'a str, &'a str)> {
    text.char_indices()
        .filter(|&(_, c)| c == '/' || c == '-')
        .map(|(i, c)| text.split_at(i + c.len_utf8()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .min_by(|x, y| {
            let wx = face.width(x.0, px).max(face.width(x.1, px));
            let wy = face.width(y.0, px).max(face.width(y.1, px));
            wx.total_cmp(&wy)
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn fonts_load_and_measure() {
        let sans = SANS_BOLD.as_ref().unwrap();
        let heading = HEADING.as_ref().unwrap();
        // Wider text measures wider, and size scales linearly.
        assert!(sans.width("mmmm", 20.0) > sans.width("iiii", 20.0));
        let w = heading.width("Cara", 10.0);
        assert!((heading.width("Cara", 20.0) - 2.0 * w).abs() < 0.01);
        // Bold is wider than the variable font's default (regular) weight.
        let regular = Face::new(NOTO_SANS, None).unwrap();
        assert!(sans.width("demo", 26.0) > regular.width("demo", 26.0));
    }

    #[test]
    fn lines_break_at_spaces_only() {
        let h = HEADING.as_ref().unwrap();
        assert_eq!(h.lines("Cara", 76.0, 600.0), Some(1));
        assert!(
            h.lines("Cara revolviéndose de la risa", 76.0, 600.0)
                .unwrap()
                > 2
        );
        assert_eq!(
            h.lines("Supercalifragilisticexpialidocious", 76.0, 600.0),
            None
        );
    }

    #[test]
    fn splits_at_the_most_balanced_separator() {
        let s = SANS_BOLD.as_ref().unwrap();
        let addr = "example.com/es/emoji/person-in-motorized-wheelchair-facing-right";
        let (a, b) = split_at_separator(s, addr, 20.0).unwrap();
        assert_eq!(format!("{a}{b}"), addr);
        assert!(a.ends_with('/') || a.ends_with('-'));
        assert_eq!(split_at_separator(s, "example.com", 20.0), None);
        assert_eq!(
            split_at_last_slash("example.com/es/emoji/a-b"),
            Some(("example.com/es/emoji/", "a-b"))
        );
        assert_eq!(split_at_last_slash("example.com"), None);
    }
}
