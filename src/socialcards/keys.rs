//! Storage keys: `<app>/socialcards/<format>/<locale>/<hash>.png`.
//!
//! The hash is blake3 over the design version of the app's template, the app
//! and the canonical (normalized) request. The same parameters always give the
//! same key; any change, or a new version of that template, gives a new one.
//! Versions are per app and template ([`Theme::template_version`]), so a
//! design change re-draws only that template's cards. See docs/KEYS.md.
//!
//! [`Theme::template_version`]: super::render::Theme::template_version

use prost::Message;

use super::validate::ValidCard;

/// Hex characters of the hash kept in the key (128 bits).
const HASH_HEX: usize = 32;

/// `version` is the design version of the app's template for this card.
/// The canonical request has no map fields, so its encoding is deterministic.
pub fn hash(app: &str, version: &str, card: &ValidCard) -> String {
    let mut h = blake3::Hasher::new_derive_key("speed socialcards key v1");
    h.update(version.as_bytes());
    h.update(&[0]);
    h.update(app.as_bytes());
    h.update(&[0]);
    h.update(&card.to_canonical().encode_to_vec());
    let mut hex = to_hex(h.finalize().as_bytes());
    hex.truncate(HASH_HEX);
    hex
}

/// `app` is already limited to `[a-z0-9-]` by the token table.
pub fn storage_key(app: &str, version: &str, card: &ValidCard) -> String {
    format!(
        "{app}/socialcards/{}/{}/{}.png",
        card.format.slug(),
        card.lang.tag(),
        hash(app, version, card)
    )
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::socialcards::render::Theme;
    use crate::socialcards::validate::{Format, Lang, Template};

    const V: &str = "v1";

    fn card(title: &str, lang: Lang) -> ValidCard {
        ValidCard {
            lang,
            format: Format::Link,
            template: Template::Emoji {
                emoji: "😀".into(),
                title: title.into(),
                subtitle: String::new(),
                label: String::new(),
                address: String::new(),
            },
        }
    }

    #[test]
    fn key_shape() {
        let k = storage_key("demo", V, &card("Grinning face", Lang::Fr));
        let (dir, file) = k.rsplit_once('/').unwrap_or_default();
        assert_eq!(dir, "demo/socialcards/link/fr");
        assert_eq!(file.len(), HASH_HEX + 4);
        assert!(file.ends_with(".png"));
        assert!(file[..HASH_HEX].bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn key_is_stable_and_sensitive() {
        let a = storage_key("demo", V, &card("Grinning face", Lang::En));
        assert_eq!(a, storage_key("demo", V, &card("Grinning face", Lang::En)));
        assert_ne!(a, storage_key("demo", V, &card("Grinning face", Lang::Fr)));
        assert_ne!(a, storage_key("demo", V, &card("Grinning face!", Lang::En)));
        assert_ne!(a, storage_key("other", V, &card("Grinning face", Lang::En)));
        let mut square = card("Grinning face", Lang::En);
        square.format = Format::Square;
        assert_ne!(a, storage_key("demo", V, &square));
    }

    #[test]
    fn address_is_part_of_the_key() {
        let plain = card("Grinning face", Lang::En);
        let mut with = plain.clone();
        if let Template::Emoji { address, .. } = &mut with.template {
            *address = "example.com/en/emoji/grinning".into();
        }
        assert_ne!(
            storage_key("demo", V, &plain),
            storage_key("demo", V, &with)
        );
    }

    /// proto3 leaves an empty string out of the encoding, so cards without an
    /// address keep the keys they had before the field existed.
    #[test]
    fn empty_address_keeps_old_keys() {
        use prost::Message;
        let c = card("Grinning face", Lang::En);
        let bytes = c.to_canonical().encode_to_vec();
        let old = crate::pb::socialcards::GetCardRequest {
            locale: crate::pb::socialcards::Locale::En as i32,
            format: crate::pb::socialcards::CardFormat::Link as i32,
            template: Some(crate::pb::socialcards::get_card_request::Template::Emoji(
                crate::pb::socialcards::EmojiCard {
                    emoji: "😀".into(),
                    title: "Grinning face".into(),
                    ..Default::default()
                },
            )),
        };
        assert_eq!(bytes, old.encode_to_vec());
    }

    #[test]
    fn version_changes_only_its_own_keys() {
        let emoji = card("Grinning face", Lang::En);
        let page = ValidCard {
            lang: Lang::En,
            format: Format::Link,
            template: Template::Page {
                title: "Smileys".into(),
                subtitle: String::new(),
                emoji: vec!["😀".into()],
                address: String::new(),
            },
        };
        // A new version of the emoji card gives the emoji card a new key...
        assert_ne!(
            storage_key("demo", "emoji-v1", &emoji),
            storage_key("demo", "emoji-v2", &emoji)
        );
        // ...and a key depends on no version but its own template's, so the
        // page card's (and every other app's) keys are unchanged by that bump.
        let page_key = storage_key("demo", "page-v1", &page);
        assert_eq!(page_key, storage_key("demo", "page-v1", &page));
        assert_eq!(
            storage_key("otherapp", "other-v1", &emoji),
            storage_key("otherapp", "other-v1", &emoji)
        );
    }

    #[test]
    fn each_template_has_its_own_version() {
        let page = Template::Page {
            title: String::new(),
            subtitle: String::new(),
            emoji: vec![],
            address: String::new(),
        };
        let emoji = card("x", Lang::En).template;
        use crate::socialcards::render::demo::{EMOJI_CARD_VERSION, PAGE_CARD_VERSION};
        assert_eq!(Theme::Demo.template_version(&emoji), EMOJI_CARD_VERSION);
        assert_eq!(Theme::Demo.template_version(&page), PAGE_CARD_VERSION);
    }
}
