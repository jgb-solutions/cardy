//! The clip store: two files per channel on a local disk volume.
//!
//! ```text
//! <FRAMES_DIR>/<app>/<hash>/loop.webp
//! <FRAMES_DIR>/<app>/<hash>/still.webp
//! ```
//!
//! Temporary output, so it is never in the bucket: a lost disk only means the
//! next request regenerates. A new clip is written to a temporary file in the
//! same folder and renamed over the old one, so a reader sees the old file or
//! the new one, never half of either, and the old one is gone at once. A
//! file's modification time is when its clip was made. [`ClipStore::sweep`]
//! deletes what nobody refreshed for a day (channels that went quiet).

use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

use crate::pb::streamframes::Variant;

/// Temporary files older than this are leftovers of a crash.
const TMP_MAX_AGE: Duration = Duration::from_secs(600);

pub fn file_name(v: Variant) -> &'static str {
    match v {
        Variant::Still => "still.webp",
        _ => "loop.webp",
    }
}

/// One stored file and when it was made.
pub struct Stored {
    pub bytes: Vec<u8>,
    pub made: SystemTime,
}

#[derive(Clone, Debug)]
pub struct ClipStore {
    root: PathBuf,
}

impl ClipStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, dir: &str, v: Variant) -> PathBuf {
        self.root.join(dir).join(file_name(v))
    }

    /// The file and its age; `None` when there is none.
    pub async fn read(&self, dir: &str, v: Variant) -> io::Result<Option<Stored>> {
        let path = self.path(dir, v);
        let file = match tokio::fs::File::open(&path).await {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let made = file.metadata().await?.modified()?;
        let mut bytes = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut tokio::io::BufReader::new(file), &mut bytes)
            .await?;
        Ok(Some(Stored { bytes, made }))
    }

    /// The open file, when it was made and its length, for streaming;
    /// `None` when there is none.
    pub async fn open(
        &self,
        dir: &str,
        v: Variant,
    ) -> io::Result<Option<(tokio::fs::File, SystemTime, u64)>> {
        let file = match tokio::fs::File::open(self.path(dir, v)).await {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let meta = file.metadata().await?;
        Ok(Some((file, meta.modified()?, meta.len())))
    }

    /// When the channel's loop was made, without reading it; `None` when
    /// there is none.
    pub async fn made(&self, dir: &str) -> io::Result<Option<SystemTime>> {
        match tokio::fs::metadata(self.path(dir, Variant::Loop)).await {
            Ok(m) => m.modified().map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Replaces a channel's still, then its loop, each synced before its
    /// rename, then syncs the folder so both renames survive a crash. The
    /// loop's time is the clip's: a crash between the two leaves a new still
    /// beside the old loop, which the next regeneration replaces.
    pub async fn write(&self, dir: &str, still: &[u8], loop_: &[u8]) -> io::Result<()> {
        let folder = self.root.join(dir);
        tokio::fs::create_dir_all(&folder).await?;
        replace(&folder, file_name(Variant::Still), still).await?;
        replace(&folder, file_name(Variant::Loop), loop_).await?;
        let sync = folder.clone();
        tokio::task::spawn_blocking(move || super::demand::sync_dir(Some(&sync)))
            .await
            .map_err(io::Error::other)?
    }

    /// Deletes files older than `max_age` and leftover temporary files, then
    /// empty channel folders. Blocking: run it on the blocking pool.
    pub fn sweep(&self, max_age: Duration) -> io::Result<usize> {
        let now = SystemTime::now();
        let old = |p: &Path, limit: Duration| -> io::Result<bool> {
            let made = std::fs::symlink_metadata(p)?.modified()?;
            Ok(now.duration_since(made).unwrap_or_default() > limit)
        };
        let mut removed = 0;
        // One unreadable folder is logged and skipped; the rest is swept.
        let skip = |p: &Path, e: &io::Error| {
            tracing::warn!(error = %e, dir = %p.display(), "clip sweep skipped a folder");
        };
        for app in read_dirs(&self.root)? {
            let channels = match read_dirs(&app) {
                Ok(c) => c,
                Err(e) => {
                    skip(&app, &e);
                    continue;
                }
            };
            for channel in channels {
                let entries = match std::fs::read_dir(&channel) {
                    Ok(e) => e,
                    Err(e) => {
                        skip(&channel, &e);
                        continue;
                    }
                };
                for entry in entries {
                    let Ok(entry) = entry else { continue };
                    let p = entry.path();
                    let tmp = p.extension().is_some_and(|e| e == "tmp");
                    // A file replaced or removed meanwhile is simply skipped.
                    if old(&p, if tmp { TMP_MAX_AGE } else { max_age }).unwrap_or(false)
                        && std::fs::remove_file(&p).is_ok()
                    {
                        removed += 1;
                    }
                }
                // Fails (and is ignored) while the folder still holds a file.
                let _ = std::fs::remove_dir(&channel);
            }
        }
        Ok(removed)
    }
}

fn read_dirs(p: &Path) -> io::Result<Vec<PathBuf>> {
    match std::fs::read_dir(p) {
        Ok(rd) => rd
            .filter_map(|e| match e {
                Ok(e) if e.file_type().is_ok_and(|t| t.is_dir()) => Some(Ok(e.path())),
                Ok(_) => None,
                Err(e) => Some(Err(e)),
            })
            .collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Writes `bytes` to a new temporary file next to `name`, syncs it, then
/// renames it over `name` (atomic on one filesystem).
async fn replace(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp = folder.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let written = async {
        let mut f = tokio::fs::File::create(&tmp).await?;
        tokio::io::AsyncWriteExt::write_all(&mut f, bytes).await?;
        f.sync_all().await
    };
    if let Err(e) = written.await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    if let Err(e) = tokio::fs::rename(&tmp, folder.join(name)).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("speed-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[tokio::test]
    async fn write_replace_read_and_sweep() {
        let root = tmpdir("rw");
        let s = ClipStore::new(&root);
        assert!(s.read("app/h1", Variant::Loop).await.unwrap().is_none());
        assert!(s.made("app/h1").await.unwrap().is_none());
        s.write("app/h1", b"still-1", b"loop-1").await.unwrap();
        s.write("app/h1", b"still-2", b"loop-2").await.unwrap();
        let l = s.read("app/h1", Variant::Loop).await.unwrap().unwrap();
        assert_eq!(l.bytes, b"loop-2");
        assert_eq!(s.made("app/h1").await.unwrap(), Some(l.made));
        assert!(SystemTime::now().duration_since(l.made).unwrap() < Duration::from_secs(60));
        let st = s.read("app/h1", Variant::Still).await.unwrap().unwrap();
        assert_eq!(st.bytes, b"still-2");
        // Only the two files: the temporary ones were renamed away.
        let names: Vec<_> = std::fs::read_dir(root.join("app/h1")).unwrap().collect();
        assert_eq!(names.len(), 2);

        // A fresh file and a young temporary file stay; nothing is old yet.
        std::fs::write(root.join("app/h1/.loop.webp.1.1.tmp"), b"x").unwrap();
        assert_eq!(s.sweep(Duration::from_secs(3600)).unwrap(), 0);
        // With a zero max age the clip goes, and its empty folder too.
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(s.sweep(Duration::ZERO).unwrap(), 2);
        assert!(root.join("app/h1").exists()); // the young .tmp is still there
        assert!(s.read("app/h1", Variant::Loop).await.unwrap().is_none());
        std::fs::remove_dir_all(&root).unwrap();
        // A missing root sweeps nothing.
        assert_eq!(s.sweep(Duration::ZERO).unwrap(), 0);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_sweep_skips_an_unreadable_folder() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: geteuid has no preconditions. Root reads any folder.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let root = tmpdir("skip");
        let s = ClipStore::new(&root);
        s.write("a/locked", b"s", b"l").await.unwrap();
        s.write("b/open", b"s", b"l").await.unwrap();
        let locked = root.join("a/locked");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let swept = s.sweep(Duration::ZERO);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(swept.unwrap(), 2);
        assert!(!root.join("b/open").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
