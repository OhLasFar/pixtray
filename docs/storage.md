# PixTray storage (F5)

`pixtray-store` is the single source of truth for captures, bundles, history
and audit. The app, the MCP tools and the CLI all read and write through it.

## Data root

All data lives under one directory:

| Platform | Root |
|---|---|
| Windows | `%LOCALAPPDATA%\PixTray\` |
| macOS   | `~/Library/Application Support/PixTray/` |
| Linux   | `$XDG_DATA_HOME/pixtray/` (or `~/.local/share/pixtray/`) |

```text
<root>/
  captures/   capture media files (PNG first, GIF/video in v1+)
  bundles/    multi-capture bundle directories (folder + manifest.json)
  tmp/        transient work files
  audit/      audit log exports
  db.sqlite   the catalog
```

`OneDrive`- or Dropbox-backed folders are never the default: sync latency
and file locking break capture and purge assumptions.

Paths stored in `captures.path` and `bundles.path` are **relative to the
root** when the file lives inside it, absolute otherwise. The DB therefore
survives moving the whole data directory.

## Schema v1 (`PRAGMA user_version`)

Migrations are versioned, append-only and each runs in its own transaction.
`user_version` holds the applied version; `Store::open` migrates on startup.

### `captures`

| Column | Type | Notes |
|---|---|---|
| `id` | TEXT PK | ULID, sortable by creation time |
| `created_at` | INTEGER | unix epoch milliseconds |
| `kind` | TEXT | `image` \| `gif` \| `video` |
| `path` | TEXT UNIQUE | relative to root when possible |
| `w`, `h`, `scale` | INTEGER/REAL | pixels + DPI scale |
| `display_id` | INTEGER | source display index |
| `window_title`, `window_process` | TEXT | window captures |
| `window_pid`, `window_hwnd` | INTEGER | owning process / HWND |
| `window_bounds` | TEXT | JSON `{x,y,w,h}` physical px |
| `cursor_json` | TEXT | JSON cursor metadata |
| `sha256` | TEXT | hex digest of the file |
| `source` | TEXT | `user` or `agent:<client>` |
| `ocr_text` | TEXT | filled by the v1 OCR task |
| `annotations_json` | TEXT | annotation layers (editor state) |
| `redactions_json` | TEXT | redaction regions applied at export |
| `pinned` | INTEGER | 1 = "keep", immune to purge |
| `size_bytes` | INTEGER | file size, used by the byte quota |

### `captures_fts`

FTS5 external-content table over `ocr_text` + `window_title`, kept in sync
by insert/delete/update triggers. `Store::search(text)` escapes user input
into a phrase query; `Store::search_fts(query)` accepts raw FTS5 syntax
for trusted callers only.

### `bundles`, `bundle_items`

A bundle is a directory under `bundles/` plus a `manifest.json` stored
verbatim in `manifest_json`. `bundle_items` orders captures
(`position`), with `ON DELETE CASCADE` both ways. `sealed = 1` once the
capture session ends.

### `audit_log`

`(ts, actor, action, detail_json)` append-only; `actor` is `user`,
`agent:<client>` or `system`. S1–S5 wire real events; F5 provides the sink.

## Retention and purge

`RetentionPolicy { max_age, max_total_bytes }` - both optional, configured
in Settings (F6), e.g. 30 days and/or 2 GiB.

`Store::purge` selects victims **oldest first, `pinned = 0` only**,
deletes their rows in one transaction, then unlinks files - strictly
inside the data root (`../` escapes are skipped). Missing files and
unlink failures never fail the purge; failures are reported in
`PurgeReport`.

## Errors

`SQLITE_FULL` maps to `Error::DiskFull` so callers can surface a
"free space" message instead of a generic DB error. All store errors
convert into `pixtray_core::Error::Store`.
