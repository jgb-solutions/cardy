//! Golden images: every template in en/fr/es/ht, rendered through the same
//! validate -> render path the service uses, compared with committed PNGs.
//! `UPDATE_GOLDEN=1 cargo test --test golden` rewrites them after a deliberate
//! design change (bump that template's version in its renderer at the same time).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use speed::{
    pb::socialcards::{
        CardFormat, EmojiCard, GetCardRequest, Locale, PageCard, get_card_request::Template,
    },
    socialcards::{
        emoji_art,
        render::{Renderer, Theme},
        validate::validate,
    },
};

/// A pixel counts as different when any channel moves by more than this.
const CHANNEL_TOLERANCE: u8 = 24;
/// Share of pixels allowed to differ (font hinting / rayon ordering noise).
const MAX_DIFF_RATIO: f64 = 0.002;

fn emoji(locale: Locale, title: &str, subtitle: &str, label: &str) -> GetCardRequest {
    emoji_of("😂", locale, title, subtitle, label)
}

fn emoji_of(
    emoji: &str,
    locale: Locale,
    title: &str,
    subtitle: &str,
    label: &str,
) -> GetCardRequest {
    GetCardRequest {
        locale: locale as i32,
        format: CardFormat::Link as i32,
        template: Some(Template::Emoji(EmojiCard {
            emoji: emoji.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            label: label.into(),
            address: String::new(),
        })),
    }
}

fn page(locale: Locale, title: &str, subtitle: &str) -> GetCardRequest {
    GetCardRequest {
        locale: locale as i32,
        format: CardFormat::Link as i32,
        template: Some(Template::Page(PageCard {
            title: title.into(),
            subtitle: subtitle.into(),
            emoji: ["🇭🇹", "🇫🇷", "🇪🇸", "🇺🇸"].map(String::from).to_vec(),
            address: String::new(),
        })),
    }
}

/// The longest address allowed (80 characters), to prove the footer still fits.
const LONG_ADDRESS: &str =
    "www.your-app.example.com/ht/emoji/smiling-face-with-open-hands-and-tears-of-joy1";

fn with_address(mut req: GetCardRequest, address: &str) -> GetCardRequest {
    match req.template.as_mut() {
        Some(Template::Emoji(c)) => c.address = address.into(),
        Some(Template::Page(c)) => c.address = address.into(),
        None => {}
    }
    req
}

fn cases() -> Vec<(&'static str, GetCardRequest)> {
    vec![
        (
            "emoji-en",
            emoji(
                Locale::En,
                "Face with Tears of Joy",
                "Meaning, copy and paste, and how people use it in chats.",
                "SMILEYS & EMOTION",
            ),
        ),
        (
            "emoji-fr",
            emoji(
                Locale::Fr,
                "Visage riant aux larmes",
                "Signification, copier-coller et usages dans les conversations.",
                "SMILEYS ET ÉMOTIONS",
            ),
        ),
        (
            "emoji-es",
            emoji(
                Locale::Es,
                "Cara llorando de risa",
                "Significado, copiar y pegar, y cómo se usa en los chats.",
                "CARAS Y EMOCIONES",
            ),
        ),
        (
            "emoji-ht",
            emoji(
                Locale::Ht,
                "Figi k ap kriye ak lajwa",
                "Sa li vle di, kopye-kole, ak jan moun itilize l nan chat.",
                "SOURI AK EMOSYON",
            ),
        ),
        (
            "page-en",
            page(
                Locale::En,
                "Flags",
                "Every country and region flag emoji, ready to copy.",
            ),
        ),
        (
            "page-fr",
            page(
                Locale::Fr,
                "Drapeaux",
                "Tous les émojis de drapeaux de pays et de régions, prêts à copier.",
            ),
        ),
        (
            "page-es",
            page(
                Locale::Es,
                "Banderas",
                "Todos los emojis de banderas de países y regiones, listos para copiar.",
            ),
        ),
        (
            "page-ht",
            page(
                Locale::Ht,
                "Drapo",
                "Tout emoji drapo peyi ak rejyon yo, pare pou kopye.",
            ),
        ),
        (
            "emoji-ht-address",
            with_address(
                emoji(
                    Locale::Ht,
                    "Figi k ap kriye ak lajwa",
                    "Sa li vle di, kopye-kole, ak jan moun itilize l nan chat.",
                    "SOURI AK EMOSYON",
                ),
                "www.your-app.example.com/ht/emoji/joy",
            ),
        ),
        (
            "emoji-fr-address-80",
            with_address(
                emoji(
                    Locale::Fr,
                    "Visage souriant avec les mains ouvertes et des larmes de joie",
                    "Signification, copier-coller et usages dans les conversations de tous les jours.",
                    "SMILEYS ET ÉMOTIONS",
                ),
                LONG_ADDRESS,
            ),
        ),
        // Worst cases seen in real use: a 77-character address that used
        // to wrap mid-word, and a title that used to end in an ellipsis.
        (
            "emoji-es-long-address",
            with_address(
                emoji_of(
                    "🧑\u{200D}🦼\u{200D}➡\u{FE0F}",
                    Locale::Es,
                    "Persona en silla de ruedas eléctrica: hacia la derecha",
                    "Cópialo y pégalo con un clic.",
                    "Personas y cuerpo",
                ),
                "www.your-app.example.com/es/emoji/person-in-motorized-wheelchair-facing-right",
            ),
        ),
        (
            "emoji-es-long-title",
            with_address(
                emoji_of(
                    "🤣",
                    Locale::Es,
                    "Cara revolviéndose de la risa",
                    "Cópialo y pégalo con un clic.",
                    "Emoticonos y emociones",
                ),
                "www.your-app.example.com/es/emoji/rolling-on-the-floor-laughing",
            ),
        ),
        (
            "page-en-address-80",
            with_address(
                page(
                    Locale::En,
                    "Flags",
                    "Every country and region flag emoji, ready to copy.",
                ),
                LONG_ADDRESS,
            ),
        ),
    ]
}

#[test]
fn golden_cards() {
    // The art database, built from the bundled tarball as the Dockerfile does.
    let art = tempfile::tempdir().unwrap();
    let db = art.path().join("emoji.sqlite");
    let tarball =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/emoji/noto-emoji-svg.tar.zst");
    emoji_art::build(std::fs::File::open(tarball).unwrap(), &db).unwrap();
    emoji_art::open(&db).unwrap();
    let renderer = Renderer::new(48 << 20).unwrap();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/golden-out");
    std::fs::create_dir_all(&out).unwrap();
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let mut failures = Vec::new();

    assert_eq!(LONG_ADDRESS.chars().count(), 80);
    for (name, req) in cases() {
        let card = validate(&req).unwrap_or_else(|e| panic!("{name}: {e}"));
        let png = renderer
            .render(Theme::Demo, &card)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        std::fs::write(out.join(format!("{name}.png")), &png).unwrap();
        let actual = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(actual.dimensions(), (1200, 630), "{name}");

        let golden_path = dir.join(format!("{name}.png"));
        if update || !golden_path.exists() {
            std::fs::write(&golden_path, &png).unwrap();
            continue;
        }
        let golden = image::open(&golden_path).unwrap().to_rgba8();
        let differing = actual
            .pixels()
            .zip(golden.pixels())
            .filter(|(a, b)| {
                a.0.iter()
                    .zip(b.0.iter())
                    .any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE)
            })
            .count();
        let ratio = differing as f64 / f64::from(1200 * 630);
        if ratio > MAX_DIFF_RATIO {
            failures.push(format!("{name}: {:.3}% of pixels differ", ratio * 100.0));
        }
    }
    assert!(
        failures.is_empty(),
        "golden mismatch (see target/golden-out):\n{}",
        failures.join("\n")
    );
}
