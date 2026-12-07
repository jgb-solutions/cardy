//! Turns a wire request into a validated, normalized card, or a field error.
//!
//! Text is trimmed and put in Unicode NFC, so the same words always give the
//! same storage key however the caller's platform composed them.
//!
//! Errors name the field and the rule, never the value, so nothing the caller
//! sent ends up in logs or error messages.

use unicode_normalization::UnicodeNormalization;

use crate::pb::socialcards::{self as pb, get_card_request::Template as PbTemplate};

/// Card text language. Sets line breaking and the `lang` of the text nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    Fr,
    Es,
    Ht,
}

impl Lang {
    pub fn tag(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::Ht => "ht",
        }
    }

    fn to_pb(self) -> pb::Locale {
        match self {
            Lang::En => pb::Locale::En,
            Lang::Fr => pb::Locale::Fr,
            Lang::Es => pb::Locale::Es,
            Lang::Ht => pb::Locale::Ht,
        }
    }
}

/// The card's shape. Every card is a PNG.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Link,
    Square,
    Portrait,
    Story,
}

impl Format {
    pub fn size(self) -> (u32, u32) {
        match self {
            Format::Link => (1200, 630),
            Format::Square => (1080, 1080),
            Format::Portrait => (1000, 1500),
            Format::Story => (1080, 1920),
        }
    }

    /// Path segment in the storage key.
    pub fn slug(self) -> &'static str {
        match self {
            Format::Link => "link",
            Format::Square => "square",
            Format::Portrait => "portrait",
            Format::Story => "story",
        }
    }

    fn to_pb(self) -> pb::CardFormat {
        match self {
            Format::Link => pb::CardFormat::Link,
            Format::Square => pb::CardFormat::Square,
            Format::Portrait => pb::CardFormat::Portrait,
            Format::Story => pb::CardFormat::Story,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Template {
    Emoji {
        emoji: String,
        title: String,
        subtitle: String,
        label: String,
        /// Page address for the footer, or empty for the app's domain.
        address: String,
    },
    Page {
        title: String,
        subtitle: String,
        emoji: Vec<String>,
        address: String,
    },
}

impl Template {
    /// The page address to print in the footer, if the caller gave one.
    pub fn address(&self) -> Option<&str> {
        let (Template::Emoji { address, .. } | Template::Page { address, .. }) = self;
        (!address.is_empty()).then_some(address.as_str())
    }
}

impl Template {
    /// Template name, for metrics and logs.
    pub fn name(&self) -> &'static str {
        match self {
            Template::Emoji { .. } => "emoji",
            Template::Page { .. } => "page",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidCard {
    pub lang: Lang,
    pub format: Format,
    pub template: Template,
}

impl ValidCard {
    /// The normalized request: trimmed NFC text, explicit enums. Its protobuf
    /// bytes are deterministic (no maps, fields in tag order, prost encodes
    /// in field order), so they feed the storage key.
    pub fn to_canonical(&self) -> pb::GetCardRequest {
        let template = match &self.template {
            Template::Emoji {
                emoji,
                title,
                subtitle,
                label,
                address,
            } => PbTemplate::Emoji(pb::EmojiCard {
                emoji: emoji.clone(),
                title: title.clone(),
                subtitle: subtitle.clone(),
                label: label.clone(),
                address: address.clone(),
            }),
            Template::Page {
                title,
                subtitle,
                emoji,
                address,
            } => PbTemplate::Page(pb::PageCard {
                title: title.clone(),
                subtitle: subtitle.clone(),
                emoji: emoji.clone(),
                address: address.clone(),
            }),
        };
        pb::GetCardRequest {
            locale: self.lang.to_pb() as i32,
            format: self.format.to_pb() as i32,
            template: Some(template),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ValidationError {
    #[error("{field}: {rule}")]
    Field {
        field: &'static str,
        rule: &'static str,
    },
}

fn err(field: &'static str, rule: &'static str) -> ValidationError {
    ValidationError::Field { field, rule }
}

/// Bidi overrides and isolates can reorder or hide text; zero-width and BOM
/// characters can hide it; line and paragraph separators break lines. None
/// belong on a card.
fn is_forbidden_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// Trims, normalizes to NFC, checks length in characters, rejects control and
/// hidden format characters.
fn text(
    field: &'static str,
    value: &str,
    min_chars: usize,
    max_chars: usize,
) -> Result<String, ValidationError> {
    let trimmed = value.trim();
    // Cheap byte bound first, so a huge string is never walked char by char.
    // NFD input can be longer than its NFC form, hence the extra room.
    if trimmed.len() > max_chars * 8 {
        return Err(err(field, "too long"));
    }
    let nfc: String = trimmed.nfc().collect();
    let count = nfc.chars().count();
    if count < min_chars {
        return Err(err(field, "required"));
    }
    if count > max_chars {
        return Err(err(field, "too long"));
    }
    if nfc
        .chars()
        .any(|c| c.is_control() || is_forbidden_format_char(c))
    {
        return Err(err(field, "contains control or hidden characters"));
    }
    Ok(nfc)
}

/// The longest real emoji sequences (families, tagged flags) are about 10 code points.
pub const MAX_EMOJI_CODE_POINTS: usize = 16;

/// One emoji (possibly a ZWJ, keycap, flag or tag sequence). Letters are refused,
/// so the emoji slots can't be used to write arbitrary text on a card.
fn emoji(field: &'static str, value: &str) -> Result<String, ValidationError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(err(field, "required"));
    }
    if trimmed.len() > MAX_EMOJI_CODE_POINTS * 4 || trimmed.chars().count() > MAX_EMOJI_CODE_POINTS
    {
        return Err(err(field, "too long"));
    }
    let ok = trimmed.chars().all(|c| {
        let cp = c as u32;
        // Keycap bases: digits, '#', '*'.
        c.is_ascii_digit()
            || c == '#'
            || c == '*'
            // ZWJ, variation selectors, keycap combiner.
            || cp == 0x200D
            || (0xFE00..=0xFE0F).contains(&cp)
            || cp == 0x20E3
            // ©, ®, and the symbol blocks emoji live in.
            || cp == 0xA9
            || cp == 0xAE
            || (0x2000..=0x2BFF).contains(&cp)
            || (0x3000..=0x303F).contains(&cp)
            || (0x3290..=0x329F).contains(&cp)
            || (0x1F000..=0x1FAFF).contains(&cp)
            // Tag characters (subdivision flags).
            || (0xE0020..=0xE007F).contains(&cp)
    });
    if !ok || trimmed.chars().any(is_forbidden_format_char) {
        return Err(err(field, "not an emoji"));
    }
    // Cards draw emoji from the bundled art, so only emoji it has are accepted.
    if super::emoji_art::svg(trimmed).is_none() {
        return Err(err(field, "unknown emoji"));
    }
    Ok(trimmed.to_owned())
}

pub const ADDRESS_MAX: usize = 80;

/// An optional page address: `host[/path]`, no scheme. The host is one or more
/// dot-separated labels of `[a-z0-9-]` (lowercased, so `Example.com` and
/// `example.com` share a key) with at least one dot; the path is any visible
/// characters, no spaces. Empty means "use the app's domain".
fn address(field: &'static str, value: &str) -> Result<String, ValidationError> {
    let value = text(field, value, 0, ADDRESS_MAX)?;
    if value.is_empty() {
        return Ok(value);
    }
    if value.contains("://") {
        return Err(err(field, "must not have a scheme"));
    }
    if value.chars().any(char::is_whitespace) {
        return Err(err(field, "must not contain spaces"));
    }
    let (host, path) = value.split_once('/').unwrap_or((value.as_str(), ""));
    let labels_ok = host.split('.').all(|l| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    if !host.contains('.') || !labels_ok {
        return Err(err(field, "must start with a host name"));
    }
    // A bare trailing slash adds nothing, so "a.com/" and "a.com" share a key.
    Ok(if path.is_empty() {
        host.to_ascii_lowercase()
    } else {
        format!("{}/{path}", host.to_ascii_lowercase())
    })
}

pub const TITLE_MAX: usize = 80;
pub const SUBTITLE_MAX: usize = 160;
pub const LABEL_MAX: usize = 40;
pub const PAGE_EMOJI_MAX: usize = 4;

pub fn validate(req: &pb::GetCardRequest) -> Result<ValidCard, ValidationError> {
    let lang = match pb::Locale::try_from(req.locale) {
        Ok(pb::Locale::Unspecified | pb::Locale::En) => Lang::En,
        Ok(pb::Locale::Fr) => Lang::Fr,
        Ok(pb::Locale::Es) => Lang::Es,
        Ok(pb::Locale::Ht) => Lang::Ht,
        Err(_) => return Err(err("locale", "unknown")),
    };
    let format = match pb::CardFormat::try_from(req.format) {
        Ok(pb::CardFormat::Unspecified | pb::CardFormat::Link) => Format::Link,
        Ok(pb::CardFormat::Square) => Format::Square,
        Ok(pb::CardFormat::Portrait) => Format::Portrait,
        Ok(pb::CardFormat::Story) => Format::Story,
        Err(_) => return Err(err("format", "unknown")),
    };
    let template = match &req.template {
        None => return Err(err("template", "required")),
        Some(PbTemplate::Emoji(c)) => Template::Emoji {
            emoji: emoji("emoji.emoji", &c.emoji)?,
            title: text("emoji.title", &c.title, 1, TITLE_MAX)?,
            subtitle: text("emoji.subtitle", &c.subtitle, 0, SUBTITLE_MAX)?,
            label: text("emoji.label", &c.label, 0, LABEL_MAX)?,
            address: address("emoji.address", &c.address)?,
        },
        Some(PbTemplate::Page(c)) => {
            if c.emoji.len() > PAGE_EMOJI_MAX {
                return Err(err("page.emoji", "too many"));
            }
            Template::Page {
                title: text("page.title", &c.title, 1, TITLE_MAX)?,
                subtitle: text("page.subtitle", &c.subtitle, 0, SUBTITLE_MAX)?,
                emoji: c
                    .emoji
                    .iter()
                    .map(|e| emoji("page.emoji", e))
                    .collect::<Result<_, _>>()?,
                address: address("page.address", &c.address)?,
            }
        }
    };
    Ok(ValidCard {
        lang,
        format,
        template,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn emoji_req(emoji: &str, title: &str) -> pb::GetCardRequest {
        pb::GetCardRequest {
            locale: pb::Locale::Fr as i32,
            format: 0,
            template: Some(PbTemplate::Emoji(pb::EmojiCard {
                emoji: emoji.into(),
                title: title.into(),
                subtitle: String::new(),
                label: "U+1F600".into(),
                address: String::new(),
            })),
        }
    }

    fn with_address(a: &str) -> Result<ValidCard, ValidationError> {
        let mut r = emoji_req("😀", "x");
        if let Some(PbTemplate::Emoji(c)) = &mut r.template {
            c.address = a.into();
        }
        validate(&r)
    }

    #[test]
    fn address_accepts_and_normalizes() {
        let ok = |a: &str| {
            with_address(a)
                .unwrap()
                .template
                .address()
                .map(str::to_owned)
        };
        assert_eq!(ok(""), None);
        assert_eq!(
            ok(" Example.com/ht/emoji/firecracker "),
            Some("example.com/ht/emoji/firecracker".into())
        );
        assert_eq!(ok("example.com/"), Some("example.com".into()));
        assert_eq!(ok("sub.example.co.uk"), Some("sub.example.co.uk".into()));
        assert_eq!(
            ok("example.com/fr/émoji/café"),
            Some("example.com/fr/émoji/café".into())
        );
        let long = format!("example.com/{}", "a".repeat(ADDRESS_MAX - 12));
        assert_eq!(long.chars().count(), ADDRESS_MAX);
        assert!(with_address(&long).is_ok());
    }

    #[test]
    fn address_rejects_bad_values() {
        let field = "emoji.address";
        assert_eq!(
            with_address("https://example.com/x"),
            Err(err(field, "must not have a scheme"))
        );
        assert_eq!(
            with_address("example.com/a b"),
            Err(err(field, "must not contain spaces"))
        );
        for bad in [
            "/ht/emoji",
            "localhost/x",
            "-a.com/x",
            "a..com",
            "exa_mple.com",
            "例子.com/x",
            "javascript:alert(1)",
        ] {
            assert_eq!(
                with_address(bad),
                Err(err(field, "must start with a host name")),
                "{bad}"
            );
        }
        assert_eq!(
            with_address(&format!("example.com/{}", "a".repeat(ADDRESS_MAX))),
            Err(err(field, "too long"))
        );
        assert!(with_address("example.com/a\u{202E}b").is_err());
        assert!(with_address("example.com/a\tb").is_err());
    }

    #[test]
    fn accepts_and_trims() {
        let v = validate(&emoji_req(" 😀 ", "  Visage souriant ")).unwrap();
        assert_eq!(v.lang, Lang::Fr);
        assert_eq!(v.format, Format::Link);
        assert_eq!(
            v.template,
            Template::Emoji {
                emoji: "😀".into(),
                title: "Visage souriant".into(),
                subtitle: String::new(),
                label: "U+1F600".into(),
                address: String::new(),
            }
        );
    }

    #[test]
    fn normalizes_to_nfc() {
        // "é" as e + combining acute (NFD) and as one code point (NFC).
        let nfd = validate(&emoji_req("😀", "Caf\u{0065}\u{0301}")).unwrap();
        let nfc = validate(&emoji_req("😀", "Caf\u{00E9}")).unwrap();
        assert_eq!(nfd, nfc);
    }

    #[test]
    fn accepts_real_sequences() {
        for e in ["👨‍👩‍👧‍👦", "🏴󠁧󠁢󠁥󠁮󠁧󠁿", "1️⃣", "🇭🇹", "❤️", "🫨", "©️"]
        {
            assert!(validate(&emoji_req(e, "x")).is_ok(), "{e}");
        }
    }

    #[test]
    fn rejects_text_in_emoji_slot() {
        assert_eq!(
            validate(&emoji_req("hello", "x")),
            Err(err("emoji.emoji", "not an emoji"))
        );
        assert!(validate(&emoji_req("😀<b>", "x")).is_err());
        assert!(validate(&emoji_req(&"😀".repeat(17), "x")).is_err());
    }

    #[test]
    fn rejects_bad_text() {
        assert_eq!(
            validate(&emoji_req("😀", "")),
            Err(err("emoji.title", "required"))
        );
        assert_eq!(
            validate(&emoji_req("😀", &"é".repeat(81))),
            Err(err("emoji.title", "too long"))
        );
        assert!(validate(&emoji_req("😀", "a\u{202E}b")).is_err());
        assert!(validate(&emoji_req("😀", "a\nb")).is_err());
        assert!(validate(&emoji_req("😀", &"x".repeat(1_000_000))).is_err());
    }

    #[test]
    fn accepts_accents_and_kreyol() {
        for title in [
            "Visage qui pleure de joie",
            "Cara llorando de risa",
            "Figi k ap ri jiskaske l kriye",
            "Œuf à la coque, ñandú",
        ] {
            assert!(validate(&emoji_req("😂", title)).is_ok());
        }
    }

    #[test]
    fn rejects_missing_template_and_unknown_enums() {
        let mut r = emoji_req("😀", "x");
        r.template = None;
        assert_eq!(validate(&r), Err(err("template", "required")));
        let mut r = emoji_req("😀", "x");
        r.locale = 99;
        assert_eq!(validate(&r), Err(err("locale", "unknown")));
        let mut r = emoji_req("😀", "x");
        r.format = 9;
        assert_eq!(validate(&r), Err(err("format", "unknown")));
    }

    #[test]
    fn page_emoji_cap() {
        let r = pb::GetCardRequest {
            locale: 0,
            format: 0,
            template: Some(PbTemplate::Page(pb::PageCard {
                title: "Flags".into(),
                subtitle: String::new(),
                emoji: vec!["🏁".into(); 5],
                address: String::new(),
            })),
        };
        assert_eq!(validate(&r), Err(err("page.emoji", "too many")));
    }
}
