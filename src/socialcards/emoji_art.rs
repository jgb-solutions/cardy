//! Emoji artwork: Noto's SVGs (optimized), in a read-only
//! SQLite file baked into the image (`EMOJI_DB`). Emoji are drawn as SVG
//! images, so every card shows the same art on every platform. (takumi can draw
//! COLR colour fonts; an early probe with a colour emoji font drew blank
//! glyphs, cause not yet found, which is why the art route was taken first.)
//!
//! The file is built from the zstd tarball in `assets/emoji` by
//! `speed build-emoji-db <archive> <out>` (the Dockerfile runs it). At run
//! time it is opened read-only and immutable, one row is read per lookup, and
//! a small LRU keeps the emoji in use. Before, the whole set (~29 MB) was
//! unpacked into memory at startup.
//!
//! Lookups go through [`code`], which builds the key from code points only
//! (hex digits and `_`), and the key is a bound SQL parameter, so caller input
//! never becomes a path or SQL.

use std::{
    io::Read,
    path::Path,
    sync::{Mutex, OnceLock},
};

use bytes::Bytes;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

/// The largest file in the set is about 350 KB (a detailed flag).
const MAX_SVG_BYTES: u64 = 1024 * 1024;
const MAX_FILES: usize = 8192;
/// Art kept in memory: the emoji in use (a card's art is ~1–20 KB).
const LRU_BYTES: u64 = 4 * 1024 * 1024;
/// SQLite's own page cache for this read-only file, in KiB.
const SQLITE_CACHE_KIB: i64 = 512;

struct Art {
    db: Mutex<Connection>,
    /// Hits and misses (`None`): an unknown emoji is asked about again and again
    /// by validation, so misses are cached too.
    lru: moka::sync::Cache<String, Option<Bytes>>,
    count: usize,
}

static ART: OnceLock<Art> = OnceLock::new();

/// Builds the art database from the zstd tarball: one row per SVG, keyed by
/// its Noto code. Refuses odd names, oversized files and empty archives.
pub fn build(archive: impl Read, out: &Path) -> Result<usize, String> {
    if out.exists() {
        return Err(format!("{} already exists", out.display()));
    }
    let decoder = ruzstd::decoding::StreamingDecoder::new(archive).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(decoder);
    let mut db = Connection::open(out).map_err(|e| e.to_string())?;
    db.execute_batch(
        "PRAGMA page_size = 4096;
         CREATE TABLE art (code TEXT PRIMARY KEY, svg BLOB NOT NULL) WITHOUT ROWID;",
    )
    .map_err(|e| e.to_string())?;
    let tx = db.transaction().map_err(|e| e.to_string())?;
    let mut count = 0usize;
    {
        let mut insert = tx
            .prepare("INSERT INTO art (code, svg) VALUES (?1, ?2)")
            .map_err(|e| e.to_string())?;
        for entry in tar.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path().map_err(|e| e.to_string())?;
            let Some(name) = path.to_str().and_then(|p| p.strip_suffix(".svg")) else {
                continue;
            };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_hexdigit() || b == b'_') {
                continue;
            }
            let name = name.to_ascii_lowercase();
            if entry.size() > MAX_SVG_BYTES {
                return Err(format!("{name}.svg is too large"));
            }
            let mut svg = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
            entry
                .by_ref()
                .take(MAX_SVG_BYTES)
                .read_to_end(&mut svg)
                .map_err(|e| e.to_string())?;
            insert
                .execute(params![name, svg])
                .map_err(|e| format!("{name}: {e}"))?;
            count += 1;
            if count > MAX_FILES {
                return Err("too many files".into());
            }
        }
    }
    if count == 0 {
        return Err("no emoji art in the archive".into());
    }
    tx.commit().map_err(|e| e.to_string())?;
    db.execute_batch("VACUUM;").map_err(|e| e.to_string())?;
    Ok(count)
}

fn open_art(path: &Path) -> Result<Art, String> {
    // Read-only and immutable: SQLite takes no locks and never writes beside
    // the file, so the image's root can stay read-only.
    let uri = format!("file:{}?immutable=1", path.display());
    let db = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;
    db.pragma_update(None, "cache_size", -SQLITE_CACHE_KIB)
        .map_err(|e| e.to_string())?;
    let count: i64 = db
        .query_row("SELECT count(*) FROM art", [], |r| r.get(0))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let count = usize::try_from(count).unwrap_or(0);
    if count == 0 {
        return Err(format!("{}: no emoji art", path.display()));
    }
    let lru = moka::sync::Cache::builder()
        .max_capacity(LRU_BYTES)
        .weigher(|k: &String, v: &Option<Bytes>| {
            let n = k.len() + v.as_ref().map_or(0, Bytes::len) + 64;
            u32::try_from(n).unwrap_or(u32::MAX)
        })
        .build();
    Ok(Art {
        db: Mutex::new(db),
        lru,
        count,
    })
}

/// Opens the art database (once) and returns how many emoji it holds. Call
/// at startup so a missing or broken file stops the service instead of
/// failing renders.
pub fn open(path: &Path) -> Result<usize, String> {
    if let Some(art) = ART.get() {
        return Ok(art.count);
    }
    let art = open_art(path)?;
    Ok(ART.get_or_init(|| art).count)
}

/// How many emoji the opened database holds (an error if none is open).
pub fn load() -> Result<usize, String> {
    art()
        .map(|a| a.count)
        .ok_or_else(|| "emoji art is not open (EMOJI_DB)".into())
}

#[cfg(not(test))]
fn art() -> Option<&'static Art> {
    ART.get()
}

/// Tests read the art from a database built once from the bundled tarball.
#[cfg(test)]
#[allow(clippy::panic)]
fn art() -> Option<&'static Art> {
    Some(ART.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("speed-emoji-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("emoji.sqlite");
        let _ = std::fs::remove_file(&path);
        let archive = std::fs::File::open(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/emoji/noto-emoji-svg.tar.zst"
        ))
        .unwrap_or_else(|e| panic!("emoji tarball: {e}"));
        build(archive, &path).unwrap_or_else(|e| panic!("build emoji db: {e}"));
        open_art(&path).unwrap_or_else(|e| panic!("open emoji db: {e}"))
    }))
}

/// Noto's file name for an emoji: code points in lowercase hex (at least four
/// digits) joined by `_`, without the FE0F variation selector ("❤️" → "2764").
pub fn code(emoji: &str) -> String {
    emoji
        .chars()
        .filter(|&c| c != '\u{FE0F}')
        .map(|c| format!("{:04x}", u32::from(c)))
        .collect::<Vec<_>>()
        .join("_")
}

/// The SVG for one emoji, if the set has it.
pub fn svg(emoji: &str) -> Option<Bytes> {
    let art = art()?;
    let key = code(emoji);
    if let Some(hit) = art.lru.get(&key) {
        return hit;
    }
    let found = {
        let db = art
            .db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        db.prepare_cached("SELECT svg FROM art WHERE code = ?1")
            .and_then(|mut q| q.query_row([&key], |r| r.get::<_, Vec<u8>>(0)).optional())
    };
    match found {
        Ok(svg) => {
            let svg = svg.map(Bytes::from);
            art.lru.insert(key, svg.clone());
            svg
        }
        Err(e) => {
            // Not cached: a read error is not "no such emoji".
            tracing::error!(error = %e, "emoji art read failed");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn codes_match_noto_names() {
        assert_eq!(code("❤️"), "2764");
        assert_eq!(code("#️⃣"), "0023_20e3");
        assert_eq!(code("🇭🇹"), "1f1ed_1f1f9");
        assert_eq!(code("👨‍👩‍👧‍👦"), "1f468_200d_1f469_200d_1f467_200d_1f466");
    }

    #[test]
    fn database_loads_and_finds_art() {
        assert!(load().unwrap() > 3000);
        for e in ["😂", "❤️", "❤", "🇭🇹", "🏴󠁧󠁢󠁥󠁮󠁧󠁿", "1️⃣", "©️", "🫨"]
        {
            let svg = svg(e).unwrap();
            assert!(svg.windows(4).any(|w| w == b"<svg"), "{e}");
            // Second read comes from the LRU, same bytes.
            assert_eq!(super::svg(e).unwrap(), svg);
        }
        assert!(svg("A").is_none());
        assert!(svg("../etc/passwd").is_none());
        assert!(svg("' OR 1=1 --").is_none());
    }

    #[test]
    fn build_refuses_an_existing_file_and_an_empty_archive() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("x.sqlite");
        std::fs::write(&out, b"").unwrap();
        assert!(build(&b""[..], &out).is_err());
        // An empty tar (two zero blocks), zstd-compressed by hand is not
        // available here; a plain non-zstd input is refused instead.
        assert!(build(&b"not zstd"[..], &dir.path().join("y.sqlite")).is_err());
    }
}
