//! Single source of truth for captures, bundles and history (F5).
//!
//! Layout under the data root (`%LOCALAPPDATA%\PixTray` on Windows):
//!
//! ```text
//! captures/   bundle media files
//! bundles/    multi-capture bundle directories
//! tmp/        transient work files
//! audit/      audit log exports
//! db.sqlite   the catalog queried by MCP, UI and CLI
//! ```
//!
//! Paths stored in `captures.path`/`bundles.path` are kept *relative* to the
//! root when they live inside it, so the database survives a data-dir move;
//! absolute paths are stored as-is. Purge only ever unlinks files inside the
//! root. `OneDrive`-backed folders are a bad data dir (locks, sync latency)
//! and are never the default.

mod error;
mod model;
mod purge;
mod schema;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub use error::Error;
pub use model::{Bundle, Capture, CaptureKind, NewCapture, Source};
pub use purge::{PurgeReport, RetentionPolicy};
pub use schema::LATEST_VERSION;

use crate::error::map_db_err;
use crate::purge::{select_for_purge, unlink_files};

/// Result alias for store operations.
pub type Result<T> = std::result::Result<T, Error>;

const CAPTURES_DIR: &str = "captures";
const BUNDLES_DIR: &str = "bundles";
const TMP_DIR: &str = "tmp";
const AUDIT_DIR: &str = "audit";
const DB_FILE: &str = "db.sqlite";

/// Default data root: `%LOCALAPPDATA%\PixTray` (or the platform equivalent).
///
/// `PIXTRAY_DATA_DIR` overrides it (portable installs, isolated E2E tests);
/// it must be an absolute path.
pub fn default_root() -> Result<PathBuf> {
    if let Some(d) = std::env::var_os("PIXTRAY_DATA_DIR").map(PathBuf::from)
        && d.is_absolute()
    {
        return Ok(d);
    }
    dirs::data_local_dir()
        .map(|d| d.join("PixTray"))
        .ok_or_else(|| Error::NoDataDir("LOCALAPPDATA not set".to_string()))
}

/// Unix: the data root holds captures of the screen, the history (window
/// titles) and the audit log. Mode 0700 keeps every other local account
/// out of all of it, whatever the umask gave the files inside (issue #44).
/// Windows: `%LOCALAPPDATA%` is already per user.
pub fn make_private(root: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(root)?.permissions().mode() & 0o777;
        if mode != 0o700 {
            std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    #[cfg(not(unix))]
    let _ = root;
    Ok(())
}

/// Unix epoch milliseconds, `i64` for `SQLite`.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(i64::MAX)
}

/// The editable annotation document of an image, kept next to it:
/// `shot.png` -> `shot.pixtray.json`. It holds only vector objects drawn
/// over that image, so it lives and dies with the image.
pub fn annotation_doc(image: &Path) -> PathBuf {
    let stem = image
        .file_stem()
        .map_or_else(|| "capture".into(), |s| s.to_string_lossy().into_owned());
    image.with_file_name(format!("{stem}.pixtray.json"))
}

/// The open store: directory layout + migrated `SQLite` catalog.
pub struct Store {
    conn: rusqlite::Connection,
    root: PathBuf,
}

impl Store {
    /// Open the store at the default data root.
    pub fn open_default() -> Result<Self> {
        Self::open(&default_root()?)
    }

    /// Open (creating if needed) the store under `root`.
    pub fn open(root: &Path) -> Result<Self> {
        for dir in [CAPTURES_DIR, BUNDLES_DIR, TMP_DIR, AUDIT_DIR] {
            std::fs::create_dir_all(root.join(dir))?;
        }
        if let Err(e) = make_private(root) {
            // Not fatal: a data dir the user pointed at a folder they do
            // not own still opens, as before.
            tracing::warn!("cannot make {} private (mode 0700): {e}", root.display());
        }
        let mut conn = rusqlite::Connection::open(root.join(DB_FILE)).map_err(map_db_err)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(map_db_err)?;
        // Busy-wait instead of failing instantly when a OneDrive-style sync
        // or a second process holds a short-lived lock.
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(map_db_err)?;
        schema::migrate(&mut conn)?;
        Ok(Self {
            conn,
            root: root.to_path_buf(),
        })
    }

    /// Data root on disk.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A number that changes whenever another connection (another
    /// process, or another `Store` in this one) commits to the catalog.
    /// Cheap enough to poll: the gallery window uses it to notice
    /// captures taken by the tray or an agent (#50).
    pub fn data_version(&self) -> Result<i64> {
        self.conn
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .map_err(map_db_err)
    }

    /// `captures/` directory.
    pub fn captures_dir(&self) -> PathBuf {
        self.root.join(CAPTURES_DIR)
    }

    /// `bundles/` directory.
    pub fn bundles_dir(&self) -> PathBuf {
        self.root.join(BUNDLES_DIR)
    }

    /// `tmp/` directory.
    pub fn tmp_dir(&self) -> PathBuf {
        self.root.join(TMP_DIR)
    }

    /// `audit/` directory.
    pub fn audit_dir(&self) -> PathBuf {
        self.root.join(AUDIT_DIR)
    }

    /// Fresh capture id (ULID, sortable).
    pub fn new_id() -> String {
        ulid::Ulid::new().to_string()
    }

    /// Current time as unix epoch milliseconds (for callers writing rows
    /// themselves, e.g. audit events).
    pub fn now_ms() -> i64 {
        now_ms()
    }

    /// SHA-256 hex of a file; stored on the capture row for integrity.
    pub fn sha256_file(path: &Path) -> Result<String> {
        use sha2::Digest;
        let mut f = std::fs::File::open(path)?;
        let mut hasher = sha2::Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let mut hex = String::with_capacity(64);
        for b in hasher.finalize() {
            use std::fmt::Write;
            let _ = write!(hex, "{b:02x}");
        }
        Ok(hex)
    }

    /// Insert a capture row; returns its ULID.
    pub fn insert_capture(&self, cap: &NewCapture) -> Result<String> {
        let id = Self::new_id();
        let path = store_path(&self.root, &cap.path);
        self.conn
            .execute(
                "INSERT INTO captures (id, created_at, kind, path, w, h, scale,
                 display_id, window_title, window_process, window_pid,
                 window_hwnd, window_bounds, cursor_json, sha256, source,
                 ocr_text, annotations_json, redactions_json, pinned,
                 size_bytes)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,
                 ?16,?17,?18,?19,0,?20)",
                rusqlite::params![
                    id,
                    now_ms(),
                    cap.kind.as_str(),
                    path,
                    cap.w.map(i64::from),
                    cap.h.map(i64::from),
                    cap.scale,
                    cap.display_id.map(i64::from),
                    cap.window_title,
                    cap.window_process,
                    cap.window_pid.map(i64::from),
                    cap.window_hwnd.and_then(|v| i64::try_from(v).ok()),
                    cap.window_bounds.as_ref().map(json_string),
                    cap.cursor.as_ref().map(json_string),
                    cap.sha256,
                    cap.source.as_str(),
                    cap.ocr_text,
                    cap.annotations_json.as_ref().map(json_string),
                    cap.redactions_json.as_ref().map(json_string),
                    cap.size_bytes.and_then(|v| i64::try_from(v).ok()),
                ],
            )
            .map_err(map_db_err)?;
        Ok(id)
    }

    /// Fetch one capture by id.
    pub fn get_capture(&self, id: &str) -> Result<Option<Capture>> {
        self.conn
            .query_row(&format!("{CAPTURE_COLS} WHERE id = ?1"), [id], |r| {
                row_to_capture(&self.root, r)
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(map_db_err(e)),
            })
    }

    /// Latest captures first; `limit` bounds the result.
    pub fn list_captures(&self, limit: u32) -> Result<Vec<Capture>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{CAPTURE_COLS} ORDER BY created_at DESC LIMIT ?1"))
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([limit], |r| row_to_capture(&self.root, r))
            .map_err(map_db_err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(map_db_err)
    }

    /// Full-text search over OCR text and window titles. `text` is plain
    /// user input: it is escaped into an FTS5 phrase query, so punctuation
    /// (`-`, `AND`, `*`) can never break the query or change its meaning.
    pub fn search(&self, text: &str) -> Result<Vec<Capture>> {
        let phrase = format!("\"{}\"", text.replace('"', "\"\""));
        self.search_fts(&phrase)
    }

    /// Full-text search with raw FTS5 `MATCH` syntax (AND/OR/NEAR/prefix).
    /// For trusted callers only; use [`Store::search`] for user input.
    pub fn search_fts(&self, fts_query: &str) -> Result<Vec<Capture>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT c.* FROM captures c
                 JOIN captures_fts f ON c.rowid = f.rowid
                 WHERE captures_fts MATCH ?1
                 ORDER BY c.created_at DESC",
            )
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([fts_query], |r| row_to_capture(&self.root, r))
            .map_err(map_db_err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(map_db_err)
    }

    /// Pin or unpin ("keep") a capture; pinned rows are purge-proof.
    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<()> {
        let n = self
            .conn
            .execute(
                "UPDATE captures SET pinned = ?1 WHERE id = ?2",
                rusqlite::params![i64::from(pinned), id],
            )
            .map_err(map_db_err)?;
        if n == 0 {
            return Err(Error::Decode(format!("no capture {id}")));
        }
        Ok(())
    }

    /// Image captures that have no OCR text yet, newest first (U3
    /// indexer; an empty string marks "read, no text").
    pub fn captures_missing_ocr(&self, limit: u32) -> Result<Vec<Capture>> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "{CAPTURE_COLS} WHERE ocr_text IS NULL AND kind = 'image' \
                 ORDER BY created_at DESC LIMIT ?1"
            ))
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([limit], |r| row_to_capture(&self.root, r))
            .map_err(map_db_err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(map_db_err)
    }

    /// Update OCR text on an existing capture (v1 OCR task writes it late).
    pub fn set_ocr_text(&self, id: &str, text: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE captures SET ocr_text = ?1 WHERE id = ?2",
                rusqlite::params![text, id],
            )
            .map_err(map_db_err)?;
        Ok(())
    }

    /// Create a bundle directory row; `manifest` is stored verbatim.
    pub fn insert_bundle(
        &self,
        name: Option<&str>,
        path: &Path,
        manifest: Option<&serde_json::Value>,
        sealed: bool,
    ) -> Result<String> {
        let id = Self::new_id();
        std::fs::create_dir_all(path)?;
        self.conn
            .execute(
                "INSERT INTO bundles (id, created_at, name, path, manifest_json,
                 sealed, size_bytes) VALUES (?1,?2,?3,?4,?5,?6,NULL)",
                rusqlite::params![
                    id,
                    now_ms(),
                    name,
                    store_path(&self.root, path),
                    manifest.map(json_string),
                    i64::from(sealed),
                ],
            )
            .map_err(map_db_err)?;
        Ok(id)
    }

    /// Attach a capture to a bundle at `position`.
    pub fn add_to_bundle(&self, bundle_id: &str, capture_id: &str, position: u32) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO bundle_items (bundle_id, capture_id, position)
                 VALUES (?1,?2,?3)",
                rusqlite::params![bundle_id, capture_id, i64::from(position)],
            )
            .map_err(map_db_err)?;
        Ok(())
    }

    /// Fetch one bundle by id.
    pub fn get_bundle(&self, id: &str) -> Result<Option<Bundle>> {
        self.conn
            .query_row(&format!("{BUNDLE_COLS} WHERE id = ?1"), [id], |r| {
                row_to_bundle(&self.root, r)
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(map_db_err(e)),
            })
    }

    /// Latest bundles first.
    pub fn list_bundles(&self, limit: u32) -> Result<Vec<Bundle>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{BUNDLE_COLS} ORDER BY created_at DESC LIMIT ?1"))
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([limit], |r| row_to_bundle(&self.root, r))
            .map_err(map_db_err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(map_db_err)
    }

    /// Mark a bundle sealed and store its final manifest.
    pub fn seal_bundle(&self, id: &str, manifest: &serde_json::Value) -> Result<()> {
        self.conn
            .execute(
                "UPDATE bundles SET sealed = 1, manifest_json = ?1 WHERE id = ?2",
                rusqlite::params![manifest.to_string(), id],
            )
            .map_err(map_db_err)?;
        Ok(())
    }

    /// Captures of a bundle in manifest order.
    pub fn bundle_captures(&self, bundle_id: &str) -> Result<Vec<Capture>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT c.* FROM captures c
                 JOIN bundle_items b ON c.id = b.capture_id
                 WHERE b.bundle_id = ?1 ORDER BY b.position",
            )
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([bundle_id], |r| row_to_capture(&self.root, r))
            .map_err(map_db_err)?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(map_db_err)
    }

    /// Append one audit entry (`actor` = `user`, `agent:<client>`, `system`).
    pub fn audit(
        &self,
        actor: &str,
        action: &str,
        detail: Option<&serde_json::Value>,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO audit_log (ts, actor, action, detail_json)
                 VALUES (?1,?2,?3,?4)",
                rusqlite::params![now_ms(), actor, action, detail.map(json_string)],
            )
            .map_err(map_db_err)?;
        Ok(())
    }

    /// Apply the retention policy: delete expired / over-quota unpinned
    /// captures, then unlink their files. Pinned rows are never touched.
    pub fn purge(&self, policy: &RetentionPolicy) -> Result<PurgeReport> {
        let victims = select_for_purge(&self.conn, policy, now_ms())?;
        if victims.is_empty() {
            return Ok(PurgeReport::default());
        }
        let tx = self.conn.unchecked_transaction().map_err(map_db_err)?;
        let mut freed = 0u64;
        let mut paths = Vec::with_capacity(victims.len());
        let mut ids = Vec::with_capacity(victims.len());
        {
            let mut stmt = tx
                .prepare("DELETE FROM captures WHERE id = ?1")
                .map_err(map_db_err)?;
            for (id, path, size) in &victims {
                stmt.execute([id]).map_err(map_db_err)?;
                freed = freed.saturating_add(u64::try_from(size.unwrap_or(0)).unwrap_or(0));
                paths.push(path.clone());
                ids.push(id.clone());
            }
        }
        tx.commit().map_err(map_db_err)?;
        // Rows are gone; unlink files best-effort, root-scoped.
        let unlink_failures = unlink_files(&self.root, &paths);
        // Only what really left the disk counts as freed (ROB-05).
        for (_, path, size) in &victims {
            if unlink_failures.contains(&self.root.join(path)) {
                freed = freed.saturating_sub(u64::try_from(size.unwrap_or(0)).unwrap_or(0));
            }
        }
        Ok(PurgeReport {
            deleted_ids: ids,
            freed_bytes: freed,
            unlink_failures,
        })
    }

    /// Delete one capture row and return it (the caller removes the file:
    /// the gallery also cleans sidecars and thumbnails). `None` when the
    /// id is unknown.
    pub fn delete_capture(&self, id: &str) -> Result<Option<Capture>> {
        let Some(cap) = self.get_capture(id)? else {
            return Ok(None);
        };
        self.conn
            .execute("DELETE FROM captures WHERE id = ?1", [id])
            .map_err(map_db_err)?;
        Ok(Some(cap))
    }

    /// The capture stored at `path`, if any.
    pub fn capture_by_path(&self, path: &Path) -> Result<Option<Capture>> {
        self.conn
            .query_row(
                &format!("{CAPTURE_COLS} WHERE path = ?1"),
                [store_path(&self.root, path)],
                |r| row_to_capture(&self.root, r),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(map_db_err(e)),
            })
    }

    /// Replace a capture's `annotations_json`.
    pub fn set_annotations_json(&self, id: &str, value: &serde_json::Value) -> Result<()> {
        self.conn
            .execute(
                "UPDATE captures SET annotations_json = ?1 WHERE id = ?2",
                rusqlite::params![json_string(value), id],
            )
            .map_err(map_db_err)?;
        Ok(())
    }

    /// Point a capture at a new file location after a rename or a move.
    pub fn set_capture_path(&self, id: &str, path: &Path) -> Result<()> {
        let n = self
            .conn
            .execute(
                "UPDATE captures SET path = ?1 WHERE id = ?2",
                rusqlite::params![store_path(&self.root, path), id],
            )
            .map_err(map_db_err)?;
        if n == 0 {
            return Err(Error::Decode(format!("no capture {id}")));
        }
        Ok(())
    }

    /// The file of a capture was rewritten in place (re-annotation):
    /// record its new size, hash and dimensions (ROB-05).
    pub fn set_capture_file_meta(
        &self,
        id: &str,
        w: u32,
        h: u32,
        sha256: &str,
        size_bytes: u64,
    ) -> Result<()> {
        self.conn
            .execute(
                "UPDATE captures SET w = ?1, h = ?2, sha256 = ?3, size_bytes = ?4 WHERE id = ?5",
                rusqlite::params![
                    w,
                    h,
                    sha256,
                    i64::try_from(size_bytes).unwrap_or(i64::MAX),
                    id
                ],
            )
            .map_err(map_db_err)?;
        Ok(())
    }
}

/// Column list shared by the SELECT helpers (mirrors `row_to_capture`).
const CAPTURE_COLS: &str = "SELECT id, created_at, kind, path, w, h, scale,
    display_id, window_title, window_process, window_pid, window_hwnd,
    window_bounds, cursor_json, sha256, source, ocr_text, annotations_json,
    redactions_json, pinned, size_bytes FROM captures";

const BUNDLE_COLS: &str = "SELECT id, created_at, name, path, manifest_json, sealed, size_bytes
     FROM bundles";

fn row_to_bundle(root: &Path, r: &rusqlite::Row<'_>) -> rusqlite::Result<Bundle> {
    let stored_path: String = r.get(3)?;
    Ok(Bundle {
        id: r.get(0)?,
        created_at: r.get(1)?,
        name: r.get(2)?,
        path: resolve_path(root, &stored_path),
        manifest_json: opt_json(r.get(4)?),
        sealed: r.get::<_, i64>(5)? != 0,
        size_bytes: r
            .get::<_, Option<i64>>(6)?
            .and_then(|v| u64::try_from(v).ok()),
    })
}

fn json_string(v: &serde_json::Value) -> String {
    v.to_string()
}

fn opt_json(s: Option<String>) -> Option<serde_json::Value> {
    s.and_then(|s| serde_json::from_str(&s).ok())
}

fn store_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn resolve_path(root: &Path, stored: &str) -> PathBuf {
    let p = Path::new(stored);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    }
}

fn row_to_capture(root: &Path, r: &rusqlite::Row<'_>) -> rusqlite::Result<Capture> {
    let kind_s: String = r.get(2)?;
    let stored_path: String = r.get(3)?;
    let source_s: String = r.get(15)?;
    Ok(Capture {
        id: r.get(0)?,
        created_at: r.get(1)?,
        kind: kind_s.parse().unwrap_or(CaptureKind::Image),
        path: resolve_path(root, &stored_path),
        w: r.get::<_, Option<i64>>(4)?
            .and_then(|v| u32::try_from(v).ok()),
        h: r.get::<_, Option<i64>>(5)?
            .and_then(|v| u32::try_from(v).ok()),
        scale: r.get(6)?,
        display_id: r
            .get::<_, Option<i64>>(7)?
            .and_then(|v| u32::try_from(v).ok()),
        window_title: r.get(8)?,
        window_process: r.get(9)?,
        window_pid: r
            .get::<_, Option<i64>>(10)?
            .and_then(|v| u32::try_from(v).ok()),
        window_hwnd: r
            .get::<_, Option<i64>>(11)?
            .and_then(|v| u64::try_from(v).ok()),
        window_bounds: opt_json(r.get(12)?),
        cursor: opt_json(r.get(13)?),
        sha256: r.get(14)?,
        source: source_s.parse().unwrap_or_default(),
        ocr_text: r.get(16)?,
        annotations_json: opt_json(r.get(17)?),
        redactions_json: opt_json(r.get(18)?),
        pinned: r.get::<_, i64>(19)? != 0,
        size_bytes: r
            .get::<_, Option<i64>>(20)?
            .and_then(|v| u64::try_from(v).ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(dir.path()).expect("open store");
        (dir, store)
    }

    /// Issue #44: other local accounts cannot read the data root.
    #[cfg(unix)]
    #[test]
    fn data_root_is_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("PixTray");
        std::fs::create_dir(&root).expect("mkdir");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let _store = Store::open(&root).expect("open store");
        let mode = std::fs::metadata(&root).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }

    fn fake_capture(store: &Store, name: &str) -> NewCapture {
        let path = store.captures_dir().join(name);
        std::fs::write(&path, b"fake-png").expect("write capture");
        NewCapture {
            kind: CaptureKind::Image,
            path,
            w: Some(1920),
            h: Some(1080),
            scale: Some(1.0),
            size_bytes: Some(8),
            ..Default::default()
        }
    }

    #[test]
    fn open_creates_layout_and_migrates() {
        let (dir, store) = temp_store();
        for sub in ["captures", "bundles", "tmp", "audit"] {
            assert!(dir.path().join(sub).is_dir(), "missing {sub}");
        }
        assert!(dir.path().join("db.sqlite").is_file());
        let v: u32 = store
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .expect("user_version");
        assert_eq!(v, LATEST_VERSION);
        // Reopening is idempotent.
        drop(store);
        let _again = Store::open(dir.path()).expect("reopen");
    }

    /// #50: the gallery window sees a capture another process saved.
    #[test]
    fn data_version_moves_when_another_connection_writes() {
        let (dir, watcher) = temp_store();
        let before = watcher.data_version().expect("version");
        assert_eq!(watcher.data_version().expect("version"), before);
        let writer = Store::open(dir.path()).expect("second connection");
        writer
            .insert_capture(&fake_capture(&writer, "b.png"))
            .expect("insert");
        assert_ne!(watcher.data_version().expect("version"), before);
    }

    #[test]
    fn insert_get_list_roundtrip() {
        let (_dir, store) = temp_store();
        let mut cap = fake_capture(&store, "a.png");
        cap.window_title = Some("VS Code".to_string());
        cap.source = Source::Agent("claude-code".to_string());
        let id = store.insert_capture(&cap).expect("insert");

        let got = store.get_capture(&id).expect("get").expect("exists");
        assert_eq!(got.kind, CaptureKind::Image);
        assert_eq!(got.window_title.as_deref(), Some("VS Code"));
        assert_eq!(got.source, Source::Agent("claude-code".to_string()));
        assert_eq!(got.path, cap.path);
        assert!(!got.pinned);

        let list = store.list_captures(10).expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, id);
    }

    #[test]
    fn fts_search_finds_ocr_and_title() {
        let (_dir, store) = temp_store();
        let mut cap = fake_capture(&store, "b.png");
        cap.window_title = Some("login screen".to_string());
        cap.ocr_text = Some("Password: hunter2".to_string());
        store.insert_capture(&cap).expect("insert");

        assert_eq!(store.search("hunter2").expect("ocr search").len(), 1);
        assert_eq!(store.search("login").expect("title search").len(), 1);
        assert!(store.search("nothing-matches").expect("miss").is_empty());
    }

    #[test]
    fn purge_by_age_keeps_pinned_and_removes_files() {
        let (_dir, store) = temp_store();
        let old = store
            .insert_capture(&fake_capture(&store, "old.png"))
            .expect("old");
        store.set_pinned(&old, true).expect("pin");
        let doomed = store
            .insert_capture(&fake_capture(&store, "doomed.png"))
            .expect("doomed");
        // Age both rows artificially.
        store
            .conn
            .execute("UPDATE captures SET created_at = 1", [])
            .expect("age rows");

        let report = store
            .purge(&RetentionPolicy {
                max_age: Some(std::time::Duration::from_secs(60)),
                ..Default::default()
            })
            .expect("purge");
        assert_eq!(report.deleted_ids, vec![doomed.clone()]);
        assert!(store.get_capture(&old).expect("get").is_some());
        assert!(store.get_capture(&doomed).expect("get").is_none());
        assert!(store.captures_dir().join("old.png").is_file());
        assert!(!store.captures_dir().join("doomed.png").exists());
    }

    /// #51: retention takes the editable document with its image and
    /// leaves the documents of kept captures alone.
    #[test]
    fn purge_removes_the_annotation_document_too() {
        let (_dir, store) = temp_store();
        let kept = store
            .insert_capture(&fake_capture(&store, "kept.png"))
            .expect("kept");
        store.set_pinned(&kept, true).expect("pin");
        store
            .insert_capture(&fake_capture(&store, "gone.png"))
            .expect("gone");
        let dir = store.captures_dir();
        for name in ["kept.pixtray.json", "gone.pixtray.json"] {
            std::fs::write(dir.join(name), "{}").expect("doc");
        }
        store
            .conn
            .execute("UPDATE captures SET created_at = 1", [])
            .expect("age rows");
        store
            .purge(&RetentionPolicy {
                max_age: Some(std::time::Duration::from_secs(60)),
                ..Default::default()
            })
            .expect("purge");
        assert!(!dir.join("gone.pixtray.json").exists());
        assert!(dir.join("kept.pixtray.json").is_file());
    }

    #[test]
    fn capture_by_path_and_annotations() {
        let (_dir, store) = temp_store();
        let cap = fake_capture(&store, "c.png");
        let id = store.insert_capture(&cap).expect("insert");
        let got = store
            .capture_by_path(&cap.path)
            .expect("query")
            .expect("found");
        assert_eq!(got.id, id);
        assert!(
            store
                .capture_by_path(&store.captures_dir().join("nope.png"))
                .expect("query")
                .is_none()
        );
        store
            .set_annotations_json(&id, &serde_json::json!({ "edit_of": "x" }))
            .expect("set");
        let got = store.get_capture(&id).expect("get").expect("found");
        assert_eq!(
            got.annotations_json,
            Some(serde_json::json!({ "edit_of": "x" }))
        );
    }

    #[test]
    fn purge_by_bytes_evicts_oldest_unpinned() {
        let (_dir, store) = temp_store();
        let mut big1 = fake_capture(&store, "b1.png");
        big1.size_bytes = Some(60);
        let id1 = store.insert_capture(&big1).expect("b1");
        let mut big2 = fake_capture(&store, "b2.png");
        big2.size_bytes = Some(60);
        let id2 = store.insert_capture(&big2).expect("b2");
        store.set_pinned(&id2, true).expect("pin newest");

        let report = store
            .purge(&RetentionPolicy {
                max_total_bytes: Some(61),
                ..Default::default()
            })
            .expect("purge");
        assert_eq!(report.deleted_ids, vec![id1.clone()]);
        assert!(store.get_capture(&id1).expect("get").is_none());
        assert!(store.get_capture(&id2).expect("get").is_some());
    }

    #[test]
    fn purge_never_unlinks_outside_root() {
        let (dir, _store) = temp_store();
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, b"keep").expect("write");
        let victims = vec!["../outside.txt".to_string(), "ok.png".to_string()];
        let failures = unlink_files(dir.path(), &victims);
        // "../outside.txt" resolves outside root -> skipped, not deleted.
        assert!(outside.is_file());
        assert!(failures.is_empty());
    }

    #[test]
    fn bundle_roundtrip_and_order() {
        let (_dir, store) = temp_store();
        let bundle_dir = store.bundles_dir().join("b-1");
        let bid = store
            .insert_bundle(
                Some("demo"),
                &bundle_dir,
                Some(&serde_json::json!({"v": 1})),
                true,
            )
            .expect("insert bundle");
        let c1 = store
            .insert_capture(&fake_capture(&store, "1.png"))
            .expect("c1");
        let c2 = store
            .insert_capture(&fake_capture(&store, "2.png"))
            .expect("c2");
        store.add_to_bundle(&bid, &c2, 0).expect("add c2");
        store.add_to_bundle(&bid, &c1, 1).expect("add c1");

        let items = store.bundle_captures(&bid).expect("bundle items");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, c2);
        assert_eq!(items[1].id, c1);
    }

    #[test]
    fn audit_appends_rows() {
        let (_dir, store) = temp_store();
        store
            .audit(
                "agent:test",
                "capture",
                Some(&serde_json::json!({"id": "x"})),
            )
            .expect("audit");
        let n: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM audit_log", [], |r| r.get(0))
            .expect("count");
        assert_eq!(n, 1);
    }
}
