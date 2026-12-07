//! Where a channel's clip lives on disk: `<FRAMES_DIR>/<app>/<hash>/`.
//!
//! The hash is blake3 over the app and the channel id, so each channel has one
//! fixed folder per app and a new clip replaces the last one. The channel id
//! never appears on disk in clear, and the path holds only `[a-z0-9-]`.

/// Hex characters of the hash kept in the key (128 bits).
const HASH_HEX: usize = 32;

pub fn channel_hash(app: &str, channel_id: &str) -> String {
    let mut h = blake3::Hasher::new_derive_key("speed streamframes key v1");
    h.update(app.as_bytes());
    h.update(&[0]);
    h.update(channel_id.as_bytes());
    let mut hex = h.finalize().to_hex().to_string();
    hex.truncate(HASH_HEX);
    hex
}

/// `app` is already limited to `[a-z0-9-]` by the token table.
pub fn channel_dir(app: &str, channel_id: &str) -> String {
    format!("{app}/{}", channel_hash(app, channel_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_shape_and_scope() {
        let dir = channel_dir("tvapp", "tf1");
        let hash = channel_hash("tvapp", "tf1");
        assert_eq!(hash.len(), HASH_HEX);
        assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(dir, format!("tvapp/{hash}"));
        assert!(!dir.contains("tf1"));
        // Same channel, other app: other key. Stable for the same input.
        assert_ne!(channel_hash("other", "tf1"), hash);
        assert_ne!(channel_hash("tvapp", "tf2"), hash);
        assert_eq!(channel_hash("tvapp", "tf1"), hash);
        // The separator keeps ("ab","c") and ("a","bc") apart.
        assert_ne!(channel_hash("ab", "c"), channel_hash("a", "bc"));
    }
}
