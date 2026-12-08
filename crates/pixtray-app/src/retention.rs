//! Automatic retention (ROB-02): the "keep captures N days / at most
//! N GB" settings apply on their own, a minute after start and then once
//! a day, not only when the user presses Clean up in Settings.
//!
//! One run: purge the catalogued captures (pinned ones stay), drop agent
//! journals older than the retention, empty the agent-copy cache (masked
//! copies are rebuilt on demand) and old temporary files. Bundles are the
//! user's own folders and are left alone.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use pixtray_core::{Config, ConfigHandle};

/// The store policy for the storage settings.
#[must_use]
pub fn policy(cfg: &Config) -> pixtray_store::RetentionPolicy {
    let st = &cfg.storage;
    pixtray_store::RetentionPolicy {
        max_age: (st.retention_days > 0)
            .then(|| Duration::from_secs(u64::from(st.retention_days) * 86_400)),
        max_total_bytes: (st.retention_max_bytes > 0).then_some(st.retention_max_bytes),
    }
}

/// What one run removed.
#[derive(Debug, Default)]
pub struct Report {
    /// Captures deleted by the purge.
    pub captures: usize,
    /// Bytes actually freed by the purge.
    pub freed_bytes: u64,
    /// Files whose catalogue row went but that could not be deleted.
    pub not_deleted: Vec<PathBuf>,
    /// Agent journals, cached copies and temp files removed.
    pub other_files: usize,
}

/// Files directly or recursively under `dir` last modified before
/// `older_than` ago; removed. Returns how many went.
fn sweep(dir: &Path, older_than: Duration) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let now = SystemTime::now();
    let mut n = 0;
    for e in rd.filter_map(Result::ok) {
        let p = e.path();
        if p.is_dir() {
            n += sweep(&p, older_than);
            let _ = std::fs::remove_dir(&p);
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age >= older_than);
        if old && std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    n
}

/// One retention pass over the data folder at `root`.
pub fn run_once(root: &Path, cfg: &Config) -> Report {
    let mut r = Report::default();
    match pixtray_store::Store::open(root).and_then(|s| s.purge(&policy(cfg))) {
        Ok(p) => {
            r.captures = p.deleted_ids.len();
            r.freed_bytes = p.freed_bytes;
            r.not_deleted = p.unlink_failures;
        }
        Err(e) => tracing::warn!("retention: purge failed: {e}"),
    }
    if cfg.storage.retention_days > 0 {
        r.other_files += pixtray_security::AuditLog::new(&root.join("audit"))
            .prune(cfg.storage.retention_days, pixtray_store::Store::now_ms());
    }
    r.other_files += sweep(&root.join("agent-copies"), Duration::from_secs(7 * 86_400));
    r.other_files += sweep(&root.join("tmp"), Duration::from_secs(86_400));
    r
}

/// Start the background schedule (tray app).
pub fn start(root: PathBuf, cfg: Arc<ConfigHandle>) {
    let _ = std::thread::Builder::new()
        .name("retention".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(60));
            loop {
                let r = run_once(&root, &cfg.get());
                tracing::info!(
                    captures = r.captures,
                    freed_bytes = r.freed_bytes,
                    not_deleted = r.not_deleted.len(),
                    other_files = r.other_files,
                    "retention pass"
                );
                std::thread::sleep(Duration::from_secs(24 * 3600));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_purges_old_captures_without_the_settings_page() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = pixtray_store::Store::open(dir.path()).expect("store");
        let file = store.captures_dir().join("old.png");
        std::fs::create_dir_all(store.captures_dir()).expect("dir");
        std::fs::write(&file, b"png").expect("write");
        let id = store
            .insert_capture(&pixtray_store::NewCapture {
                kind: pixtray_store::CaptureKind::Image,
                path: file.clone(),
                size_bytes: Some(3),
                ..Default::default()
            })
            .expect("insert");
        // A size cap below the file: the pass must purge it on its own.
        let mut cfg = Config::default();
        cfg.storage.retention_max_bytes = 1;
        let r = run_once(dir.path(), &cfg);
        assert_eq!(r.captures, 1);
        assert!(!file.exists());
        assert!(store.get_capture(&id).expect("get").is_none());
    }
}
