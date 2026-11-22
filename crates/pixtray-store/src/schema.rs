//! Versioned schema migrations (F5).
//!
//! `PRAGMA user_version` holds the applied version; [`migrate`] runs each
//! pending migration inside a transaction. New migrations are appended,
//! never edited: shipped SQL is immutable once released.
//!
//! v1 layout (documented in `docs/storage.md`):
//!
//! ```sql
//! captures(id ULID text, created_at, kind, path, w, h, scale, display_id,
//!          window_*, cursor_json, sha256, source, ocr_text, annotations_json,
//!          redactions_json, pinned, size_bytes)
//! captures_fts   -- FTS5 over ocr_text + window_title, synced by triggers
//! bundles(id ULID, created_at, name, path, manifest_json, sealed, size_bytes)
//! bundle_items(bundle_id, capture_id, position)
//! audit_log(id, ts, actor, action, detail_json)
//! ```

use crate::Result;
use crate::error::map_db_err;

/// `(version, sql)` pairs applied in order.
const MIGRATIONS: &[(u32, &str)] = &[(
    1,
    "
    CREATE TABLE captures (
        id               TEXT PRIMARY KEY,
        created_at       INTEGER NOT NULL,
        kind             TEXT NOT NULL CHECK (kind IN ('image','gif','video')),
        path             TEXT NOT NULL UNIQUE,
        w                INTEGER,
        h                INTEGER,
        scale            REAL,
        display_id       INTEGER,
        window_title     TEXT,
        window_process   TEXT,
        window_pid       INTEGER,
        window_hwnd      INTEGER,
        window_bounds    TEXT,
        cursor_json      TEXT,
        sha256           TEXT,
        source           TEXT NOT NULL DEFAULT 'user',
        ocr_text         TEXT,
        annotations_json TEXT,
        redactions_json  TEXT,
        pinned           INTEGER NOT NULL DEFAULT 0,
        size_bytes       INTEGER
    );
    CREATE INDEX idx_captures_created ON captures(created_at);
    CREATE INDEX idx_captures_pinned ON captures(pinned);

    CREATE VIRTUAL TABLE captures_fts USING fts5(
        ocr_text,
        window_title,
        content = 'captures',
        content_rowid = 'rowid'
    );
    CREATE TRIGGER captures_fts_ai AFTER INSERT ON captures BEGIN
        INSERT INTO captures_fts(rowid, ocr_text, window_title)
        VALUES (new.rowid, new.ocr_text, new.window_title);
    END;
    CREATE TRIGGER captures_fts_ad AFTER DELETE ON captures BEGIN
        INSERT INTO captures_fts(captures_fts, rowid, ocr_text, window_title)
        VALUES ('delete', old.rowid, old.ocr_text, old.window_title);
    END;
    CREATE TRIGGER captures_fts_au AFTER UPDATE ON captures BEGIN
        INSERT INTO captures_fts(captures_fts, rowid, ocr_text, window_title)
        VALUES ('delete', old.rowid, old.ocr_text, old.window_title);
        INSERT INTO captures_fts(rowid, ocr_text, window_title)
        VALUES (new.rowid, new.ocr_text, new.window_title);
    END;

    CREATE TABLE bundles (
        id            TEXT PRIMARY KEY,
        created_at    INTEGER NOT NULL,
        name          TEXT,
        path          TEXT NOT NULL UNIQUE,
        manifest_json TEXT,
        sealed        INTEGER NOT NULL DEFAULT 0,
        size_bytes    INTEGER
    );

    CREATE TABLE bundle_items (
        bundle_id  TEXT NOT NULL REFERENCES bundles(id)  ON DELETE CASCADE,
        capture_id TEXT NOT NULL REFERENCES captures(id) ON DELETE CASCADE,
        position   INTEGER NOT NULL,
        PRIMARY KEY (bundle_id, capture_id)
    );

    CREATE TABLE audit_log (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        ts          INTEGER NOT NULL,
        actor       TEXT NOT NULL,
        action      TEXT NOT NULL,
        detail_json TEXT
    );
    CREATE INDEX idx_audit_ts ON audit_log(ts);
    ",
)];

/// Latest schema version this build knows about.
pub const LATEST_VERSION: u32 = MIGRATIONS[MIGRATIONS.len() - 1].0;

/// Apply every migration above the current `user_version`, each in its own
/// transaction so a failure cannot leave a half-applied schema.
pub fn migrate(conn: &mut rusqlite::Connection) -> Result<()> {
    let current: u32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(map_db_err)?;
    for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v > current) {
        let tx = conn.transaction().map_err(map_db_err)?;
        tx.execute_batch(sql).map_err(map_db_err)?;
        tx.pragma_update(None, "user_version", *version)
            .map_err(map_db_err)?;
        tx.commit().map_err(map_db_err)?;
    }
    Ok(())
}
