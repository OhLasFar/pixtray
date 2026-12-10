//! Retention policy and safe purge (F5).
//!
//! Pinned ("keep") captures are never deleted. File unlinking happens only
//! after the DB transaction commits, and only for paths inside the store
//! root, so a corrupt or hostile `path` value cannot delete user files.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::Result;
use crate::error::map_db_err;

/// How much history the store keeps. Both limits are optional and
/// configurable through Settings (F6); pinned captures are always kept.
#[derive(Debug, Clone, Default)]
pub struct RetentionPolicy {
    /// Delete non-pinned captures older than this (e.g. 30 days).
    pub max_age: Option<Duration>,
    /// Delete oldest non-pinned captures until total `size_bytes` fits
    /// (e.g. 2 GiB).
    pub max_total_bytes: Option<u64>,
}

/// Outcome of one [`crate::Store::purge`] run.
#[derive(Debug, Clone, Default)]
pub struct PurgeReport {
    /// Ids of the deleted capture rows.
    pub deleted_ids: Vec<String>,
    /// Sum of `size_bytes` for the deleted rows.
    pub freed_bytes: u64,
    /// Files that could not be unlinked (locked, `OneDrive` placeholder...)
    /// after their row was deleted.
    pub unlink_failures: Vec<PathBuf>,
}

/// Ids + paths + sizes of the rows a policy would delete, oldest first.
///
/// `now_ms` is injected for deterministic tests.
pub(super) fn select_for_purge(
    conn: &rusqlite::Connection,
    policy: &RetentionPolicy,
    now_ms: i64,
) -> Result<Vec<(String, String, Option<i64>)>> {
    let mut victims: Vec<(String, String, Option<i64>)> = Vec::new();

    if let Some(max_age) = policy.max_age {
        let cutoff = now_ms - i64::try_from(max_age.as_millis()).unwrap_or(i64::MAX);
        let mut stmt = conn
            .prepare(
                "SELECT id, path, size_bytes FROM captures
                 WHERE pinned = 0 AND created_at < ?1",
            )
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([cutoff], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(map_db_err)?;
        for row in rows {
            victims.push(row.map_err(map_db_err)?);
        }
    }

    if let Some(cap) = policy.max_total_bytes {
        let total: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(size_bytes), 0) FROM captures",
                [],
                |r| r.get(0),
            )
            .map_err(map_db_err)?;
        let mut excess = total.saturating_sub(i64::try_from(cap).unwrap_or(i64::MAX));
        if excess > 0 {
            let mut stmt = conn
                .prepare(
                    "SELECT id, path, size_bytes FROM captures
                     WHERE pinned = 0 ORDER BY created_at ASC",
                )
                .map_err(map_db_err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(map_db_err)?;
            for row in rows {
                let row: (String, String, Option<i64>) = row.map_err(map_db_err)?;
                if excess <= 0 {
                    break;
                }
                if !victims.iter().any(|(id, _, _)| id == &row.0) {
                    excess = excess.saturating_sub(row.2.unwrap_or(0));
                    victims.push(row);
                }
            }
        }
    }
    Ok(victims)
}

/// Delete the victims' files under `root`, collecting failures instead of
/// failing the purge.
pub(super) fn unlink_files(root: &Path, paths: &[String]) -> Vec<PathBuf> {
    let mut failures = Vec::new();
    for rel in paths {
        let path = root.join(rel);
        // Safety: never touch anything outside the store root.
        if !path.starts_with(root) {
            tracing::warn!(path = %path.display(), "purge skipped path outside store root");
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                failures.push(path);
                continue;
            }
        }
        // The editable annotation document goes with its image (#51):
        // without the image it could never be opened again.
        let _ = std::fs::remove_file(crate::annotation_doc(&path));
    }
    failures
}
