//! The known-cards index: keys Speed has seen in the bucket, in a SQLite file
//! on a volume (`KNOWN_DB`), so a restart doesn't send every card back to a
//! HEAD. It can be backed up (e.g. with Litestream); losing it costs only HEADs,
//! since the bucket stays the truth.
//!
//! A key is written after a HEAD found it or Speed stored it, with the time.
//! A row older than `KNOWN_INDEX_TTL_DAYS` counts as unknown: the next call
//! HEADs again and refreshes it, and the daily prune deletes it. That bounds
//! how long a card deleted from the bucket by hand is still taken as there.
//!
//! WAL mode (Litestream needs it), a 5 s busy timeout, and one connection
//! behind a mutex: every statement is a single-row read or write by primary
//! key, so it's held for microseconds.

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OpenFlags, OptionalExtension};

/// Rows deleted per statement by the prune, so the writer lock is held
/// briefly (the `LIMIT` in [`KnownIndex::prune`]).
const PRUNE_CHUNK: usize = 1000;

#[derive(Clone)]
pub struct KnownIndex {
    db: Arc<Mutex<Connection>>,
    ttl: Duration,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn secs(d: Duration) -> i64 {
    i64::try_from(d.as_secs()).unwrap_or(i64::MAX)
}

impl KnownIndex {
    /// Opens (or creates) the index. Its folder must exist and be writable:
    /// SQLite and Litestream write `-wal`, `-shm` and their own files beside it.
    pub fn open(path: &Path, ttl: Duration) -> Result<Self, rusqlite::Error> {
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(Duration::from_secs(5))?;
        // WAL is a property of the file and returns the mode, so it is read back.
        let mode: String = db.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "journal_mode is {mode}, not wal"
            )));
        }
        db.execute_batch(
            "PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS known (
               key TEXT PRIMARY KEY,
               checked_at INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS known_checked_at ON known (checked_at);",
        )?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
            ttl,
        })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> rusqlite::Result<T> {
        let db = self
            .db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&db)
    }

    /// Is the key in the index and checked within the TTL?
    pub fn contains(&self, key: &str) -> rusqlite::Result<bool> {
        let cutoff = now().saturating_sub(secs(self.ttl));
        let checked: Option<i64> = self.with(|db| {
            db.prepare_cached("SELECT checked_at FROM known WHERE key = ?1")?
                .query_row([key], |r| r.get(0))
                .optional()
        })?;
        Ok(checked.is_some_and(|t| t >= cutoff))
    }

    /// Records the key as present in the bucket now.
    pub fn remember(&self, key: &str) -> rusqlite::Result<()> {
        self.with(|db| {
            db.prepare_cached(
                "INSERT INTO known (key, checked_at) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET checked_at = excluded.checked_at",
            )?
            .execute(rusqlite::params![key, now()])
            .map(|_| ())
        })
    }

    /// Deletes rows past the TTL, a chunk at a time. Returns how many.
    pub fn prune(&self) -> rusqlite::Result<usize> {
        let cutoff = now().saturating_sub(secs(self.ttl));
        let mut total = 0;
        loop {
            let n = self.with(|db| {
                db.prepare_cached(
                    "DELETE FROM known WHERE key IN
                       (SELECT key FROM known WHERE checked_at < ?1 LIMIT 1000)",
                )?
                .execute([cutoff])
            })?;
            total += n;
            if n < PRUNE_CHUNK {
                return Ok(total);
            }
        }
    }

    /// Rows in the index (for the startup log).
    pub fn rows(&self) -> rusqlite::Result<u64> {
        let n: i64 =
            self.with(|db| db.query_row("SELECT count(*) FROM known", [], |r| r.get(0)))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    #[cfg(test)]
    #[allow(clippy::panic)]
    fn set_checked_at(&self, key: &str, at: i64) {
        self.with(|db| {
            db.execute(
                "UPDATE known SET checked_at = ?2 WHERE key = ?1",
                rusqlite::params![key, at],
            )
        })
        .unwrap_or_else(|e| panic!("{e}"));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const DAY: Duration = Duration::from_secs(86_400);

    #[test]
    fn remembers_across_reopen_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known.sqlite");
        let idx = KnownIndex::open(&path, 30 * DAY).unwrap();
        assert!(!idx.contains("a/socialcards/link/en/x.png").unwrap());
        idx.remember("a/socialcards/link/en/x.png").unwrap();
        idx.remember("a/socialcards/link/en/x.png").unwrap(); // upsert
        assert!(idx.contains("a/socialcards/link/en/x.png").unwrap());
        drop(idx);

        // A restart keeps it.
        let idx = KnownIndex::open(&path, 30 * DAY).unwrap();
        assert!(idx.contains("a/socialcards/link/en/x.png").unwrap());
        assert_eq!(idx.rows().unwrap(), 1);

        // Past the TTL it's unknown, and the prune deletes it.
        idx.remember("b").unwrap();
        idx.set_checked_at("a/socialcards/link/en/x.png", now() - secs(31 * DAY));
        assert!(!idx.contains("a/socialcards/link/en/x.png").unwrap());
        assert_eq!(idx.prune().unwrap(), 1);
        assert_eq!(idx.rows().unwrap(), 1);
        assert!(idx.contains("b").unwrap());
    }

    #[test]
    fn uses_wal_and_treats_keys_as_data() {
        let dir = tempfile::tempdir().unwrap();
        let idx = KnownIndex::open(&dir.path().join("k.sqlite"), DAY).unwrap();
        let mode: String = idx
            .with(|db| db.query_row("PRAGMA journal_mode", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(mode, "wal");
        let odd = "x'); DROP TABLE known; --";
        idx.remember(odd).unwrap();
        assert!(idx.contains(odd).unwrap());
        assert_eq!(idx.rows().unwrap(), 1);
    }

    #[test]
    fn prune_works_in_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let idx = KnownIndex::open(&dir.path().join("k.sqlite"), DAY).unwrap();
        idx.with(|db| {
            db.execute_batch("BEGIN")?;
            for i in 0..2500 {
                db.execute(
                    "INSERT INTO known (key, checked_at) VALUES (?1, 0)",
                    [format!("k{i}")],
                )?;
            }
            db.execute_batch("COMMIT")
        })
        .unwrap();
        idx.remember("fresh").unwrap();
        assert_eq!(idx.prune().unwrap(), 2500);
        assert_eq!(idx.rows().unwrap(), 1);
    }

    #[test]
    fn lookups_use_the_primary_key() {
        let dir = tempfile::tempdir().unwrap();
        let idx = KnownIndex::open(&dir.path().join("k.sqlite"), DAY).unwrap();
        let plan: String = idx
            .with(|db| {
                db.query_row(
                    "EXPLAIN QUERY PLAN SELECT checked_at FROM known WHERE key = 'x'",
                    [],
                    |r| r.get(3),
                )
            })
            .unwrap();
        assert!(
            plan.contains("SEARCH") && plan.contains("PRIMARY KEY"),
            "{plan}"
        );
        let plan: String = idx
            .with(|db| {
                db.query_row(
                    "EXPLAIN QUERY PLAN SELECT key FROM known WHERE checked_at < 5 LIMIT 10",
                    [],
                    |r| r.get(3),
                )
            })
            .unwrap();
        assert!(
            plan.contains("SEARCH") && plan.contains("known_checked_at"),
            "{plan}"
        );
    }
}
