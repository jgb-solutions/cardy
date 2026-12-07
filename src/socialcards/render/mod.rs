//! Draws cards with takumi, as PNG. Fonts, emoji art and brand images are compiled
//! into the binary; nothing is fetched at render time (no URLs reach takumi).
//!
//! Template CSS is our own constant strings. Caller text only ever goes into
//! `Node::text`, never into CSS or markup.

pub(crate) mod demo;
mod fit;

/// An app's look: colours, logo and fonts. Chosen by the calling app's token,
/// never by the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Demo,
}

impl Theme {
    /// The theme of an app, or `None` for an app that has no cards yet.
    pub fn for_app(app: &str) -> Option<Self> {
        match app {
            "demo" => Some(Self::Demo),
            _ => None,
        }
    }

    /// Design version of this app's template, part of its storage keys. Each app
    /// and template has its own, so a design change to one card re-draws only
    /// that card's images, never other apps' (docs/KEYS.md).
    pub fn template_version(self, template: &Template) -> &'static str {
        match (self, template) {
            (Self::Demo, Template::Emoji { .. }) => demo::EMOJI_CARD_VERSION,
            (Self::Demo, Template::Page { .. }) => demo::PAGE_CARD_VERSION,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Demo => "demo",
        }
    }
}

/// Formats with a drawn layout. The others are in the proto but return
/// `Unimplemented` until their layouts exist.
pub fn supports(format: Format) -> bool {
    matches!(format, Format::Link)
}

use bytes::Bytes;
use takumi::prelude::{
    Cache, CacheOptions, FontResource, FontSource, Fonts, GenericFamily, Lang as TkLang, Node,
    OutputFormat, RenderOptions, Style, Viewport,
};

use super::validate::{Format, Template, ValidCard};

pub(crate) static BAGEL_FAT_ONE: &[u8] =
    include_bytes!("../../../assets/fonts/BagelFatOne-Regular.ttf");
pub(crate) static NOTO_SANS: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-wdth-wght.ttf");

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("font setup: {0}")]
    Font(String),
    #[error("template style: {0}")]
    Style(String),
    #[error("render: {0}")]
    Render(String),
    #[error("format not drawn yet")]
    Unsupported,
}

pub struct Renderer {
    fonts: Fonts,
    cache: Cache,
}

impl Renderer {
    /// Registers the bundled fonts. `glyph_cache_bytes` caps takumi's own cache
    /// (glyphs, decoded logos) shared by all renders.
    pub fn new(glyph_cache_bytes: u64) -> Result<Self, RenderError> {
        // The art must be open (`emoji_art::open`) before the renderer starts.
        super::emoji_art::load().map_err(RenderError::Font)?;
        let mut fonts = Fonts::default();
        for (bytes, generic) in [
            (NOTO_SANS, GenericFamily::SANS_SERIF),
            (BAGEL_FAT_ONE, GenericFamily::FANTASY),
        ] {
            fonts
                .register(FontResource::new(FontSource::from_static(bytes)).generic_family(generic))
                .map_err(|e| RenderError::Font(e.to_string()))?;
        }
        let cache: Cache = CacheOptions::builder().max_bytes(glyph_cache_bytes).build();
        Ok(Self { fonts, cache })
    }

    pub fn render(&self, theme: Theme, card: &ValidCard) -> Result<Bytes, RenderError> {
        if !supports(card.format) {
            return Err(RenderError::Unsupported);
        }
        let node = match (theme, &card.template) {
            (
                Theme::Demo,
                Template::Emoji {
                    emoji,
                    title,
                    subtitle,
                    label,
                    ..
                },
            ) => demo::emoji_card(emoji, title, subtitle, label, card.template.address())?,
            (
                Theme::Demo,
                Template::Page {
                    title,
                    subtitle,
                    emoji,
                    ..
                },
            ) => demo::page_card(title, subtitle, emoji, card.template.address())?,
        };
        let lang =
            TkLang::parse(card.lang.tag()).map_err(|e| RenderError::Render(e.to_string()))?;
        let node = node.with_lang(lang);
        let options = RenderOptions::builder()
            .viewport(Viewport::new(card.format.size()))
            .node(node)
            .fonts(&self.fonts)
            .lang(Some(lang))
            .cache(self.cache.clone())
            .build();
        let bitmap = takumi::render(options).map_err(|e| RenderError::Render(e.to_string()))?;
        let mut out = Vec::with_capacity(256 * 1024);
        takumi::write_image(&bitmap, &mut out, OutputFormat::Png)
            .map_err(|e| RenderError::Render(e.to_string()))?;
        Ok(Bytes::from(out))
    }
}

/// Parses one of our constant CSS strings.
pub(crate) fn css(declarations: &str) -> Result<Style, RenderError> {
    declarations
        .parse::<Style>()
        .map_err(|e| RenderError::Style(format!("{e:?}")))
}

pub(crate) fn text(value: &str, style: &str) -> Result<Node, RenderError> {
    Ok(Node::text(value.to_owned()).with_style(css(style)?))
}

/// One emoji, drawn from the bundled SVG art (validation guarantees it exists).
pub(crate) fn emoji(value: &str, style: &str) -> Result<Node, RenderError> {
    let svg = super::emoji_art::svg(value)
        .ok_or_else(|| RenderError::Render("no art for emoji".into()))?;
    Ok(Node::image(svg.to_vec()).with_style(css(style)?))
}

pub(crate) fn boxed(children: Vec<Node>, style: &str) -> Result<Node, RenderError> {
    Ok(Node::container(children).with_style(css(style)?))
}
