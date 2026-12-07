//! The demo theme: Noto-yellow background, brown type, Bagel Fat One headings,
//! the emoji drawn large on a white sticker tile.

use takumi::prelude::Node;

use super::{RenderError, boxed, css, emoji as emoji_image, fit, text};

static LOGO_SVG: &[u8] = include_bytes!("../../../brands/demo/logo.svg");

/// Design version of the emoji card. Bump it when this card's look changes
/// (layout, colours, fonts or emoji art it uses): only these cards get new keys.
pub const EMOJI_CARD_VERSION: &str = "2026-12-07.1";
/// Design version of the page card; same rule.
pub const PAGE_CARD_VERSION: &str = "2026-12-07.1";

const DOMAIN: &str = "your-app.example.com";

const ROOT: &str = "display:flex; flex-direction:row; align-items:center; width:1200px; height:630px; \
    padding:64px 72px; background-color:#FCC21B; color:#422B0D; font-family:'Noto Sans'";
const LEFT: &str = "display:flex; flex-direction:column; justify-content:space-between; height:100%; flex:1; min-width:0";
const MIDDLE: &str = "display:flex; flex-direction:column";
const LOGO: &str = "display:flex; flex-direction:row; align-items:center";
const LOGO_MARK: &str = "width:44px; height:44px";
const LOGO_TEXT: &str = "font-family:'Bagel Fat One'; font-size:34px; margin-left:14px";
/// The name beside the mark. Your own theme would draw its real logo here.
const APP_NAME: &str = "your-app";
const EYEBROW: &str =
    "font-size:24px; font-weight:700; letter-spacing:2px; opacity:0.75; margin-bottom:14px";
const SUBTITLE: &str =
    "font-size:30px; font-weight:700; line-height:1.35; margin-top:22px; line-clamp:3";
const DOMAIN_STYLE: &str = "font-size:26px; font-weight:700";
/// Page addresses: as large as fits on one line, from the domain's size down
/// to a minimum; past that, two lines split after a "/" or "-". Never cut.
const ADDRESS_MAX_PX: u16 = 26;
const ADDRESS_MIN_PX: u16 = 18;
/// Only for an address with no "/" or "-" to break at that is too wide at the
/// minimum: one line, smaller still, rather than a break inside a word.
const ADDRESS_FLOOR_PX: u16 = 12;
const ADDRESS_LINES: &str = "display:flex; flex-direction:column";
/// Width of the text column: the card's inner width (1200 - 2 x 72 padding)
/// less the tile or grid beside it and its 56px margin.
const INNER_WIDTH: f32 = 1056.0;
const TILE_SPACE: f32 = 456.0;
const GRID_SPACE: f32 = 396.0;
/// Title sizes tried in order: (px, line-height, most lines). The first one at
/// which the title fits the column without breaking a word wins; only past the
/// last does the title get an ellipsis.
const TITLE_STEPS: [(u16, f32, usize); 6] = [
    (76, 1.08, 2),
    (68, 1.08, 2),
    (60, 1.1, 3),
    (54, 1.1, 3),
    (48, 1.12, 3),
    (42, 1.12, 3),
];
const TILE: &str = "display:flex; align-items:center; justify-content:center; width:400px; height:400px; \
    margin-left:56px; flex-shrink:0; background-color:#FFFFFF; border:6px solid #422B0D; border-radius:64px; \
    box-shadow:14px 14px 0 #422B0D";
const BIG_EMOJI: &str = "width:260px; height:260px";
const GRID: &str = "display:flex; flex-wrap:wrap; justify-content:center; align-content:center; gap:28px; \
    width:340px; margin-left:56px; flex-shrink:0";
const GRID_CELL: &str =
    "display:flex; align-items:center; justify-content:center; width:156px; height:156px";
const GRID_EMOJI: &str = "width:132px; height:132px";

fn logo() -> Result<Node, RenderError> {
    let mark = Node::image(LOGO_SVG.to_vec()).with_style(css(LOGO_MARK)?);
    boxed(vec![mark, text(APP_NAME, LOGO_TEXT)?], LOGO)
}

fn title_style(title: &str, width: f32) -> String {
    let fits = |&(px, _, lines): &(u16, f32, usize)| {
        fit::HEADING
            .as_ref()
            .and_then(|f| f.lines(title, f32::from(px), width))
            .is_some_and(|n| n <= lines)
    };
    let last = TITLE_STEPS[TITLE_STEPS.len() - 1];
    let (px, line_height, lines) = TITLE_STEPS.iter().copied().find(fits).unwrap_or(last);
    format!(
        "font-family:'Bagel Fat One'; font-size:{px}px; line-height:{line_height}; line-clamp:{lines}"
    )
}

fn address_style(px: u16) -> String {
    format!("font-size:{px}px; font-weight:700; line-height:1.3; white-space:nowrap")
}

/// The footer: the page's address when the app sent one, otherwise the app's domain.
fn footer(address: Option<&str>, width: f32) -> Result<Node, RenderError> {
    let Some(address) = address else {
        return text(DOMAIN, DOMAIN_STYLE);
    };
    let Some(face) = fit::SANS_BOLD.as_ref() else {
        return text(address, &address_style(ADDRESS_MIN_PX));
    };
    let sizes = || (ADDRESS_MIN_PX..=ADDRESS_MAX_PX).rev();
    if let Some(px) = sizes().find(|&px| face.fits(address, f32::from(px), width)) {
        return text(address, &address_style(px));
    }
    for px in sizes() {
        let size = f32::from(px);
        // Prefer keeping the slug whole; else the most balanced "/" or "-".
        let split = [
            fit::split_at_last_slash(address),
            fit::split_at_separator(face, address, size),
        ]
        .into_iter()
        .flatten()
        .find(|(first, rest)| face.fits(first, size, width) && face.fits(rest, size, width));
        if let Some((first, rest)) = split {
            let style = address_style(px);
            return boxed(
                vec![text(first, &style)?, text(rest, &style)?],
                ADDRESS_LINES,
            );
        }
    }
    let px = (ADDRESS_FLOOR_PX..ADDRESS_MIN_PX)
        .rev()
        .find(|&px| face.fits(address, f32::from(px), width))
        .unwrap_or(ADDRESS_FLOOR_PX);
    text(address, &address_style(px))
}

fn left(
    eyebrow: &str,
    title: &str,
    subtitle: &str,
    address: Option<&str>,
    width: f32,
) -> Result<Node, RenderError> {
    let mut middle = Vec::with_capacity(3);
    if !eyebrow.is_empty() {
        middle.push(text(eyebrow, EYEBROW)?);
    }
    middle.push(text(title, &title_style(title, width))?);
    if !subtitle.is_empty() {
        middle.push(text(subtitle, SUBTITLE)?);
    }
    boxed(
        vec![logo()?, boxed(middle, MIDDLE)?, footer(address, width)?],
        LEFT,
    )
}

/// One emoji's page.
pub fn emoji_card(
    emoji: &str,
    name: &str,
    subtitle: &str,
    label: &str,
    address: Option<&str>,
) -> Result<Node, RenderError> {
    let tile = boxed(vec![emoji_image(emoji, BIG_EMOJI)?], TILE)?;
    boxed(
        vec![
            left(label, name, subtitle, address, INNER_WIDTH - TILE_SPACE)?,
            tile,
        ],
        ROOT,
    )
}

/// Any other page: up to four emoji in a 2x2 grid, one emoji on a tile, or none.
pub fn page_card(
    title: &str,
    subtitle: &str,
    emoji: &[String],
    address: Option<&str>,
) -> Result<Node, RenderError> {
    let (beside, width) = match emoji {
        [] => (None, INNER_WIDTH),
        [one] => (
            Some(boxed(vec![emoji_image(one, BIG_EMOJI)?], TILE)?),
            INNER_WIDTH - TILE_SPACE,
        ),
        many => {
            let cells = many
                .iter()
                .map(|e| boxed(vec![emoji_image(e, GRID_EMOJI)?], GRID_CELL))
                .collect::<Result<Vec<_>, _>>()?;
            (Some(boxed(cells, GRID)?), INNER_WIDTH - GRID_SPACE)
        }
    };
    let mut children = vec![left("", title, subtitle, address, width)?];
    children.extend(beside);
    boxed(children, ROOT)
}
