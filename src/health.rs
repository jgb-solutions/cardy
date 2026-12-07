//! What `/healthz` reports beyond "the process answers": whether each folder
//! Speed writes to is writable.
//!
//! Each folder is probed at startup and then every [`PROBE_EVERY`]: a small
//! file is created, synced and deleted. A read-only root with no volume, a
//! full disk or a wrong owner shows up here (and in the log, and in
//! `speed_disk_writable{dir}`) instead of on the first clip a viewer asks
//! for. A failed probe never stops Speed: social cards don't need either
//! folder.

use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

/// How often the folders are probed again.
pub const PROBE_EVERY: Duration = Duration::from_secs(300);

/// A watched folder and its last probe's error, if any.
type Watched = (PathBuf, Option<String>);

/// The folders to probe, by name (`frames`, `index`), and the last result.
#[derive(Clone, Default)]
pub struct Health {
    dirs: Arc<Mutex<BTreeMap<&'static str, Watched>>>,
}

impl Health {
    /// Adds a folder; it is probed on the next [`Health::probe_all`].
    pub fn watch(&self, name: &'static str, dir: PathBuf) {
        self.lock().insert(name, (dir, None));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<&'static str, (PathBuf, Option<String>)>> {
        self.dirs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Probes every folder (blocking: a few small file operations each).
    /// Logs a change of state: an error when a folder stops being writable,
    /// info when it is again.
    pub fn probe_all(&self) {
        let dirs: Vec<_> = self
            .lock()
            .iter()
            .map(|(name, (dir, _))| (*name, dir.clone()))
            .collect();
        for (name, dir) in dirs {
            let result = probe(&dir).err().map(|e| e.to_string());
            metrics::gauge!("speed_disk_writable", "dir" => name).set(if result.is_none() {
                1.0
            } else {
                0.0
            });
            let mut all = self.lock();
            let Some((_, last)) = all.get_mut(name) else {
                continue;
            };
            match (&*last, &result) {
                (_, Some(e)) if last.as_ref() != Some(e) => {
                    tracing::error!(dir = %dir.display(), name, error = %e, "folder not writable");
                }
                (Some(_), None) => {
                    tracing::info!(dir = %dir.display(), name, "folder writable again")
                }
                _ => {}
            }
            *last = result;
        }
    }

    /// `Ok("ok")`, or the folders that failed their last probe.
    pub fn report(&self) -> Result<String, String> {
        let problems: Vec<String> = self
            .lock()
            .iter()
            .filter_map(|(name, (dir, e))| {
                e.as_ref()
                    .map(|e| format!("{name} ({}): not writable: {e}", dir.display()))
            })
            .collect();
        if problems.is_empty() {
            Ok("ok".to_owned())
        } else {
            Err(format!("degraded\n{}\n", problems.join("\n")))
        }
    }
}

/// Creates the folder if needed, then writes, syncs and deletes a probe file.
pub fn probe(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let file = dir.join(format!(".probe-{}", std::process::id()));
    let written = std::fs::File::create(&file).and_then(|mut f| {
        f.write_all(b"speed\n")?;
        f.sync_all()
    });
    let removed = std::fs::remove_file(&file);
    written?;
    removed
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_writable_folder_is_ok_and_left_clean() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("frames");
        probe(&dir).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let h = Health::default();
        h.watch("frames", dir);
        h.probe_all();
        assert_eq!(h.report(), Ok("ok".to_owned()));
    }

    #[test]
    fn an_unwritable_folder_is_reported() {
        let root = tempfile::tempdir().unwrap();
        // A file where the folder should be fails for every user, root too.
        let blocked = root.path().join("not-a-dir");
        std::fs::write(&blocked, b"x").unwrap();
        assert!(probe(&blocked).is_err());
        let h = Health::default();
        h.watch("frames", blocked.clone());
        h.watch("index", root.path().join("index"));
        h.probe_all();
        let report = h.report().unwrap_err();
        assert!(report.starts_with("degraded\n"));
        assert!(report.contains("frames"));
        assert!(!report.contains("index"));

        // A read-only folder (what a read-only root with no volume gives).
        // Root ignores the mode bits, so only checked for other users.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro = root.path().join("read-only");
            std::fs::create_dir(&ro).unwrap();
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
            // SAFETY: geteuid has no preconditions.
            if unsafe { libc::geteuid() } != 0 {
                assert!(probe(&ro).is_err());
            }
            std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        // Fixed: reported as ok again.
        std::fs::remove_file(&blocked).unwrap();
        h.probe_all();
        assert_eq!(h.report(), Ok("ok".to_owned()));
    }
}
