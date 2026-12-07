//! Per-app bearer tokens.
//!
//! A token is 20+ characters of A–Z a–z 0–9 (20 random ones are ~119 bits;
//! `speed new-token` makes one). The service holds only short hashes of the
//! tokens (from the `SPEED_TOKENS` env var, `app=<hash>,app=<hash>`), never
//! the tokens. A hash is the first 20 characters of base64url(blake3
//! derive_key("speed token v1", token)), 120 bits. A request's token is
//! hashed and compared to every entry in constant time. Tokens are never logged.

use subtle::ConstantTimeEq;
use tonic::{Request, Status};

/// Shortest token accepted, here and in `hash-token`.
pub const MIN_TOKEN_LEN: usize = 20;
/// Longest token accepted (bounds the hashing work per call).
pub const MAX_TOKEN_LEN: usize = 128;
/// Characters in a token hash (15 bytes of blake3 output, base64url).
pub const HASH_LEN: usize = 20;
/// Characters in a token made by `new_token`.
pub const NEW_TOKEN_LEN: usize = 20;

const ALPHANUMERIC: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// The app a request's token belongs to, put in the request's extensions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallerApp(pub String);

#[derive(Clone, Debug, Default)]
pub struct TokenTable {
    entries: Vec<(String, [u8; HASH_LEN])>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TokenTableError {
    #[error("entry {0}: expected app=<20-character hash from `speed hash-token`>")]
    BadEntry(usize),
    #[error("entry {0}: app names are lowercase letters, digits and '-'")]
    BadApp(usize),
    #[error("entry {0}: this token hash is already listed")]
    DuplicateHash(usize),
}

/// Whether a string has the shape of a token: 20 to 128 of A–Z a–z 0–9.
pub fn is_valid_token(token: &str) -> bool {
    (MIN_TOKEN_LEN..=MAX_TOKEN_LEN).contains(&token.len())
        && token.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The token's hash as stored in `SPEED_TOKENS`: 20 base64url characters.
pub fn hash_token(token: &str) -> [u8; HASH_LEN] {
    let key = blake3::derive_key("speed token v1", token.as_bytes());
    let mut out = [0u8; HASH_LEN];
    // 15 bytes = 120 bits = exactly 20 base64 characters, no padding.
    let (chunks, _) = key.as_chunks::<3>();
    let (dsts, _) = out.as_chunks_mut::<4>();
    for (&[a, b, c], dst) in chunks.iter().zip(dsts.iter_mut()) {
        let n = u32::from(a) << 16 | u32::from(b) << 8 | u32::from(c);
        for (i, d) in dst.iter_mut().enumerate() {
            *d = BASE64URL[((n >> (18 - 6 * i)) & 63) as usize];
        }
    }
    out
}

/// The hash as text (always ASCII).
pub fn hash_text(token: &str) -> String {
    hash_token(token).iter().map(|&b| char::from(b)).collect()
}

/// A new random token: 20 characters of A–Z a–z 0–9 from the OS's random source.
pub fn new_token() -> Result<String, getrandom::Error> {
    let mut out = String::with_capacity(NEW_TOKEN_LEN);
    let mut buf = [0u8; 64];
    while out.len() < NEW_TOKEN_LEN {
        getrandom::fill(&mut buf)?;
        // Rejection sampling: 248 = 4 × 62, so every character is equally likely.
        for &b in buf.iter().filter(|&&b| b < 248) {
            if out.len() == NEW_TOKEN_LEN {
                break;
            }
            out.push(char::from(ALPHANUMERIC[usize::from(b % 62)]));
        }
    }
    Ok(out)
}

fn parse_hash(s: &str) -> Option<[u8; HASH_LEN]> {
    let bytes: [u8; HASH_LEN] = s.as_bytes().try_into().ok()?;
    bytes.iter().all(|b| BASE64URL.contains(b)).then_some(bytes)
}

impl TokenTable {
    /// Parses `app=<hash>,app=<hash>`. An app may have several tokens (for rotation).
    pub fn parse(spec: &str) -> Result<Self, TokenTableError> {
        let mut entries = Vec::new();
        for (i, part) in spec
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .enumerate()
        {
            let (app, hash) = part.split_once('=').ok_or(TokenTableError::BadEntry(i))?;
            let app = app.trim();
            if app.is_empty()
                || !app
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                return Err(TokenTableError::BadApp(i));
            }
            let hash = parse_hash(hash.trim()).ok_or(TokenTableError::BadEntry(i))?;
            // One token, one app: a hash listed twice could map a token to the wrong app.
            if entries.iter().any(|(_, h)| *h == hash) {
                return Err(TokenTableError::DuplicateHash(i));
            }
            entries.push((app.to_owned(), hash));
        }
        Ok(Self { entries })
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The app for an `authorization` header value (`Bearer <token>`).
    pub fn app_for(&self, header: &str) -> Option<&str> {
        let token = header
            .strip_prefix("Bearer ")
            .or_else(|| header.strip_prefix("bearer "))?
            .trim();
        if !is_valid_token(token) {
            return None;
        }
        let hash = hash_token(token);
        // Check every entry, no early exit, so timing doesn't say which matched.
        let mut found: Option<&str> = None;
        for (app, expected) in &self.entries {
            if bool::from(expected.ct_eq(&hash)) {
                found = Some(app);
            }
        }
        found
    }

    /// The apps that have a token.
    pub fn apps(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(app, _)| app.as_str())
    }

    /// A tonic interceptor: no valid token, no call.
    pub fn intercept(&self, mut req: Request<()>) -> Result<Request<()>, Status> {
        let app = req
            .metadata()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|h| self.app_for(h))
            .map(str::to_owned);
        match app {
            Some(app) => {
                req.extensions_mut().insert(CallerApp(app));
                Ok(req)
            }
            None => {
                // No app label: the caller is unknown, and the label set must stay bounded.
                metrics::counter!("speed_unauthenticated_total").increment(1);
                Err(Status::unauthenticated("missing or invalid token"))
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const TOKEN: &str = "Tst0123456789abcdefg";

    #[test]
    fn hash_is_20_base64url_chars_of_the_derived_key() {
        let h = hash_text(TOKEN);
        assert_eq!(h.len(), HASH_LEN);
        assert!(parse_hash(&h).is_some());
        // Matches a plain base64url of the first 15 bytes of the derived key.
        let key = blake3::derive_key("speed token v1", TOKEN.as_bytes());
        let mut bits = String::new();
        for b in &key[..15] {
            bits.push_str(&format!("{b:08b}"));
        }
        let expected: String = bits
            .as_bytes()
            .chunks(6)
            .map(|c| {
                let v = u8::from_str_radix(std::str::from_utf8(c).unwrap(), 2).unwrap();
                char::from(BASE64URL[usize::from(v)])
            })
            .collect();
        assert_eq!(h, expected);
    }

    #[test]
    fn new_tokens_are_valid_and_differ() {
        let a = new_token().unwrap();
        let b = new_token().unwrap();
        assert_eq!(a.len(), NEW_TOKEN_LEN);
        assert!(is_valid_token(&a));
        assert_ne!(a, b);
    }

    #[test]
    fn token_shape() {
        assert!(is_valid_token(TOKEN));
        assert!(!is_valid_token("Tst0123456789abcdef")); // 19
        assert!(!is_valid_token("Tst0123456789abcdef-")); // not alphanumeric
        assert!(!is_valid_token(&"a".repeat(MAX_TOKEN_LEN + 1)));
    }

    #[test]
    fn rejects_a_hash_listed_twice() {
        let h = hash_text(TOKEN);
        assert_eq!(
            TokenTable::parse(&format!("a={h},b={h}")).err(),
            Some(TokenTableError::DuplicateHash(1))
        );
        // The same app with two tokens (rotation) is fine.
        let h2 = hash_text("Another0123456789xyz");
        assert!(TokenTable::parse(&format!("a={h},a={h2}")).is_ok());
    }

    fn table() -> TokenTable {
        TokenTable::parse(&format!("demo={}", hash_text(TOKEN))).unwrap()
    }

    #[test]
    fn finds_app() {
        assert_eq!(table().app_for(&format!("Bearer {TOKEN}")), Some("demo"));
    }

    #[test]
    fn rejects_wrong_or_missing() {
        let t = table();
        assert_eq!(t.app_for(TOKEN), None);
        assert_eq!(t.app_for("Bearer "), None);
        assert_eq!(t.app_for(&format!("Bearer {TOKEN}x")), None);
        assert_eq!(t.app_for("Bearer short"), None);
        assert_eq!(
            TokenTable::default().app_for(&format!("Bearer {TOKEN}")),
            None
        );
    }

    #[test]
    fn parse_errors() {
        assert_eq!(
            TokenTable::parse("demo").err(),
            Some(TokenTableError::BadEntry(0))
        );
        assert_eq!(
            TokenTable::parse("demo=zz").err(),
            Some(TokenTableError::BadEntry(0))
        );
        // The old 64-hex format is refused.
        assert_eq!(
            TokenTable::parse(&format!("demo={}", "0".repeat(64))).err(),
            Some(TokenTableError::BadEntry(0))
        );
        assert_eq!(
            TokenTable::parse("demo=AAAAAAAAAAAAAAAAAAA+").err(),
            Some(TokenTableError::BadEntry(0))
        );
        assert_eq!(
            TokenTable::parse(&format!("Emoji Verse={}", "A".repeat(HASH_LEN))).err(),
            Some(TokenTableError::BadApp(0))
        );
        assert!(TokenTable::parse("").unwrap().is_empty());
    }

    #[test]
    fn interceptor_sets_caller() {
        let t = table();
        let mut req = Request::new(());
        req.metadata_mut()
            .insert("authorization", format!("Bearer {TOKEN}").parse().unwrap());
        let req = t.intercept(req).unwrap();
        assert_eq!(
            req.extensions().get::<CallerApp>(),
            Some(&CallerApp("demo".into()))
        );
        let err = t.intercept(Request::new(())).unwrap_err();
        assert_eq!(err.code(), tonic::Code::Unauthenticated);
    }
}
