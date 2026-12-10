//! Multi-capture bundles (B1+B2): one directory plus one `manifest.json`,
//! exposed to agents as a single path.
//!
//! Session flow: [`Bundle::create`] under `<root>/bundles/<id>/`,
//! [`Bundle::add_item`] writes a PNG item + updates the manifest after
//! every capture (a partial bundle is always valid), [`Bundle::seal`]
//! finalizes it. The "active" session is a pointer file next to the
//! bundles dir so the tray and CLI share one current bundle.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Current bundle manifest schema version (B1).
pub const MANIFEST_VERSION: u32 = 1;

/// One capture inside a bundle.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// File name relative to the bundle dir (`cap-0001.png`).
    pub file: String,
    /// Capture kind tag (`region`, `window`, `display`, `all`).
    pub kind: String,
    /// Pixel width.
    pub w: u32,
    /// Pixel height.
    pub h: u32,
    /// DPI scale of the source display.
    pub scale: f64,
    /// Window title when the target was a window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    /// Window process name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_process: Option<String>,
    /// Capture timestamp, ms since epoch.
    pub captured_ms: i64,
    /// SHA-256 hex of the file (integrity for agents).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Top-left of the capture in virtual-desktop physical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<(i32, i32)>,
    /// Numbered step markers the human placed in the editor (A6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<Annotation>,
    /// Unannotated capture kept next to `file` once the item was
    /// annotated in the editor (`file` then points at the annotated copy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
}

/// Integer point.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointI {
    /// X.
    pub x: i32,
    /// Y.
    pub y: i32,
}

/// Integer box.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxI {
    /// Left.
    pub x: i32,
    /// Top.
    pub y: i32,
    /// Width.
    pub w: i32,
    /// Height.
    pub h: i32,
}

/// One numbered marker (A6): where the human pointed and what they said,
/// in exported-image pixels **and** virtual-desktop screen pixels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotation {
    /// Step number (1-based).
    pub n: u32,
    /// Always `step` in schema v1.
    pub kind: String,
    /// Badge centre in exported-image pixels.
    pub point: PointI,
    /// Optional highlighted box in exported-image pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BoxI>,
    /// Badge centre on screen (virtual desktop, physical pixels).
    pub screen_point: PointI,
    /// Box on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_bbox: Option<BoxI>,
    /// Human comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// Marker colour `#RRGGBB`.
    pub color: String,
}

/// `manifest.json` at the root of a bundle directory (B1 schema v1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Schema version, always [`MANIFEST_VERSION`] when writing.
    pub version: u32,
    /// Bundle id (ULID).
    pub id: String,
    /// Optional user-visible name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Creation timestamp, ms since epoch.
    pub created_ms: i64,
    /// Creator (`user` or `agent:<client>`).
    pub source: String,
    /// True once [`Bundle::seal`] ran.
    pub sealed: bool,
    /// Ordered captures.
    pub items: Vec<Item>,
}

/// An open bundle session rooted at `dir`.
pub struct Bundle {
    dir: PathBuf,
    manifest: Manifest,
}

impl Bundle {
    /// Start a session: `bundles/<id>/` under `root`.
    pub fn create(root: &Path, id: &str, name: Option<&str>) -> Result<Self, String> {
        let dir = root.join("bundles").join(id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let manifest = Manifest {
            version: MANIFEST_VERSION,
            id: id.to_string(),
            name: name.map(str::to_string),
            created_ms: now_ms(),
            source: "user".into(),
            sealed: false,
            items: Vec::new(),
        };
        let b = Self { dir, manifest };
        b.write_manifest()?;
        Ok(b)
    }

    /// Record who created the bundle (`user` or `agent:<client>`).
    pub fn set_source(&mut self, source: &str) -> Result<(), String> {
        self.manifest.source = source.to_string();
        self.write_manifest()
    }

    /// Reopen an existing bundle dir (unsealed or sealed).
    pub fn open(dir: &Path) -> Result<Self, String> {
        let raw = std::fs::read(dir.join("manifest.json")).map_err(|e| format!("manifest: {e}"))?;
        let manifest: Manifest =
            serde_json::from_slice(&raw).map_err(|e| format!("manifest: {e}"))?;
        if manifest.version != MANIFEST_VERSION {
            return Err(format!("manifest version {}", manifest.version));
        }
        // Item files are plain names inside the bundle folder: a manifest
        // edited by hand cannot point reads or `retain_last` deletes
        // elsewhere (SEC-08).
        for it in &manifest.items {
            for f in std::iter::once(&it.file).chain(it.original.as_ref()) {
                if !plain_name(f) {
                    return Err(format!("manifest item {f:?} is not a file name"));
                }
            }
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            manifest,
        })
    }

    /// Bundle directory (the single agent-facing path).
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Manifest accessor.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The editor annotated `original` (an item's file, or its original
    /// after an earlier annotation): point the item at `annotated`
    /// (already written next to it), refresh its checksum and steps.
    /// Returns `false` when no item matches.
    pub fn set_annotated(
        &mut self,
        original: &str,
        annotated: &str,
        bytes: &[u8],
        annotations: Vec<Annotation>,
    ) -> Result<bool, String> {
        self.locked(|b| b.set_annotated_now(original, annotated, bytes, annotations))
    }

    fn set_annotated_now(
        &mut self,
        original: &str,
        annotated: &str,
        bytes: &[u8],
        annotations: Vec<Annotation>,
    ) -> Result<bool, String> {
        let Some(item) = self.manifest.items.iter_mut().find(|i| {
            i.file.eq_ignore_ascii_case(original)
                || i.original
                    .as_deref()
                    .is_some_and(|o| o.eq_ignore_ascii_case(original))
        }) else {
            return Ok(false);
        };
        if item.original.is_none() {
            item.original = Some(item.file.clone());
        }
        item.file = annotated.to_string();
        item.sha256 = Some(sha256_hex(bytes));
        item.annotations = annotations;
        self.write_manifest()?;
        Ok(true)
    }

    /// Images to open in the editor: each item's original capture (so a
    /// second pass edits the same document), in bundle order.
    #[must_use]
    pub fn editable_images(&self) -> Vec<PathBuf> {
        self.manifest
            .items
            .iter()
            .map(|i| self.dir.join(i.original.as_deref().unwrap_or(&i.file)))
            .filter(|p| p.is_file())
            .collect()
    }

    /// Append a capture: writes `cap-NNNN.png` + refreshes the manifest.
    /// `png` must already be encoded bytes (export pipeline upstream).
    /// Next free `cap-NNNN` number (items may have been pruned).
    fn next_number(&self) -> usize {
        self.manifest
            .items
            .iter()
            .filter_map(|i| {
                i.file
                    .strip_prefix("cap-")
                    .and_then(|r| r.split('.').next())
                    .and_then(|n| n.parse::<usize>().ok())
            })
            .max()
            .unwrap_or(0)
            + 1
    }

    /// Keep only the last `n` items (a rotating "watch" bundle, M13);
    /// older files are deleted.
    pub fn retain_last(&mut self, n: usize) -> Result<usize, String> {
        self.locked(|b| b.retain_last_now(n))
    }

    fn retain_last_now(&mut self, n: usize) -> Result<usize, String> {
        let len = self.manifest.items.len();
        if len <= n {
            return Ok(0);
        }
        let old: Vec<Item> = self.manifest.items.drain(..len - n).collect();
        for i in &old {
            let _ = std::fs::remove_file(self.dir.join(&i.file));
            if let Some(o) = &i.original {
                let _ = std::fs::remove_file(self.dir.join(o));
            }
        }
        self.write_manifest()?;
        Ok(old.len())
    }

    pub fn add_item(&mut self, png: &[u8], item: Item) -> Result<(), String> {
        self.locked(|b| b.add_item_now(png, item))
    }

    fn add_item_now(&mut self, png: &[u8], mut item: Item) -> Result<(), String> {
        item.file = format!("cap-{:04}.png", self.next_number());
        item.sha256 = Some(sha256_hex(png));
        std::fs::write(self.dir.join(&item.file), png).map_err(|e| e.to_string())?;
        self.manifest.items.push(item);
        self.write_manifest()
    }

    /// Append an already-encoded image with its own extension (`png`,
    /// `jpg`, `webp`); returns the item file name.
    pub fn add_encoded(&mut self, bytes: &[u8], ext: &str, item: Item) -> Result<String, String> {
        self.locked(|b| b.add_encoded_now(bytes, ext, item))
    }

    fn add_encoded_now(
        &mut self,
        bytes: &[u8],
        ext: &str,
        mut item: Item,
    ) -> Result<String, String> {
        item.file = format!("cap-{:04}.{ext}", self.next_number());
        item.sha256 = Some(sha256_hex(bytes));
        std::fs::write(self.dir.join(&item.file), bytes).map_err(|e| e.to_string())?;
        let name = item.file.clone();
        self.manifest.items.push(item);
        self.write_manifest()?;
        Ok(name)
    }

    /// Mark sealed and rewrite the manifest.
    pub fn seal(&mut self) -> Result<PathBuf, String> {
        self.locked(|b| {
            b.manifest.sealed = true;
            b.write_manifest()?;
            Ok(b.dir.clone())
        })
    }

    /// Run a change under the bundle's lock file, on the manifest as it
    /// is on disk now: two writers (tray, CLI, an agent) adding at once
    /// both land, with distinct file numbers (ROB-03).
    fn locked<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        let _lock = DirLock::take(&self.dir)?;
        if let Ok(fresh) = Self::open(&self.dir) {
            self.manifest = fresh.manifest;
        }
        f(self)
    }

    /// Write the manifest atomically (temp file + rename) so a reader
    /// (MCP `bundle_get`) never sees a half-written file.
    fn write_manifest(&self) -> Result<(), String> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let json = serde_json::to_vec_pretty(&self.manifest).map_err(|e| e.to_string())?;
        let tmp = self.dir.join(format!(
            "manifest.json.{}-{}.tmp",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.dir.join("manifest.json")).map_err(|e| e.to_string())
    }
}

/// `<bundle>/.lock`, held while a writer changes the bundle; removed on
/// drop. A lock older than 10 s is a crashed writer's and is taken over.
struct DirLock(PathBuf);

impl DirLock {
    fn take(dir: &Path) -> Result<Self, String> {
        let p = dir.join(".lock");
        let start = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&p)
            {
                Ok(_) => return Ok(Self(p)),
                // Windows answers "access denied" while the previous
                // holder's lock file is being deleted: busy, not an error.
                Err(e)
                    if e.kind() == std::io::ErrorKind::PermissionDenied
                        && cfg!(windows)
                        && start.elapsed() <= std::time::Duration::from_secs(5) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&p)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(10));
                    if stale {
                        let _ = std::fs::remove_file(&p);
                        continue;
                    }
                    if start.elapsed() > std::time::Duration::from_secs(5) {
                        return Err("the bundle is busy (another writer holds it)".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(e) => return Err(format!("bundle lock: {e}")),
            }
        }
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The pointer file shared by tray/CLI: `<root>/bundles/active`.
fn active_file(root: &Path) -> PathBuf {
    root.join("bundles").join("active")
}

/// A file or folder name with no path in it.
fn plain_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', ':'])
}

/// Currently active bundle dir, if the pointer is valid (a bundle id,
/// never a path: SEC-08).
#[must_use]
pub fn active(root: &Path) -> Option<PathBuf> {
    let name = std::fs::read_to_string(active_file(root)).ok()?;
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let dir = root.join("bundles").join(name);
    dir.join("manifest.json").exists().then_some(dir)
}

/// Set or clear (`None`) the active session pointer.
pub fn set_active(root: &Path, dir: Option<&Path>) -> Result<(), String> {
    let f = active_file(root);
    match dir {
        Some(d) => {
            let name = d
                .file_name()
                .ok_or("bundle dir has no name")?
                .to_string_lossy();
            std::fs::write(&f, name.as_ref()).map_err(|e| e.to_string())
        }
        None => match std::fs::remove_file(&f) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        },
    }
}

fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(0)
}

/// SHA-256 of `bytes` as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(bytes);
    h.finalize().iter().fold(String::new(), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod race_tests {
    #[test]
    fn parallel_adds_all_land_with_distinct_files() {
        let root = tempfile::tempdir().expect("tmp");
        let b = super::Bundle::create(root.path(), "01RACE", None).expect("bundle");
        let dir = b.dir().to_path_buf();
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    // Each writer opens its own (soon stale) snapshot.
                    let mut b = super::Bundle::open(&dir).expect("open");
                    b.add_item(format!("png{i}").as_bytes(), super::Item::default())
                        .expect("add");
                })
            })
            .collect();
        for t in threads {
            t.join().expect("join");
        }
        let b = super::Bundle::open(&dir).expect("open");
        let mut files: Vec<_> = b.manifest().items.iter().map(|i| i.file.clone()).collect();
        assert_eq!(files.len(), 8);
        files.sort();
        files.dedup();
        assert_eq!(files.len(), 8);
        assert!(!dir.join(".lock").exists());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn manifest_paths_and_pointer_stay_inside() {
        let root = tempfile::tempdir().expect("tmp");
        let b = super::Bundle::create(root.path(), "01TESTBUNDLE", None).expect("bundle");
        let dir = b.dir().to_path_buf();
        let mut m: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).expect("read"))
                .expect("json");
        m["items"] = serde_json::json!([{"file": "../../x.png", "kind": "region", "w": 1, "h": 1, "scale": 1.0, "captured_ms": 0}]);
        std::fs::write(dir.join("manifest.json"), m.to_string()).expect("write");
        assert!(super::Bundle::open(&dir).is_err());
        std::fs::write(root.path().join("bundles").join("active"), "../evil").expect("write");
        assert!(super::active(root.path()).is_none());
    }

    use super::*;

    #[test]
    fn annotating_an_item_keeps_the_original() {
        let root = tempfile::tempdir().expect("tmp");
        let mut b = Bundle::create(root.path(), "B2", None).expect("create");
        b.add_item(b"png", Item::default()).expect("add");
        std::fs::write(b.dir().join("cap-0001-annot.png"), b"annot").expect("write");
        assert!(
            b.set_annotated("cap-0001.png", "cap-0001-annot.png", b"annot", vec![])
                .expect("set")
        );
        let item = &b.manifest().items[0];
        assert_eq!(item.file, "cap-0001-annot.png");
        assert_eq!(item.original.as_deref(), Some("cap-0001.png"));
        assert_eq!(item.sha256.as_deref(), Some(sha256_hex(b"annot").as_str()));
        // A second pass from the original updates the same item.
        assert!(
            b.set_annotated("cap-0001.png", "cap-0001-annot.png", b"annot2", vec![])
                .expect("again")
        );
        assert_eq!(b.manifest().items.len(), 1);
        assert_eq!(b.editable_images(), vec![b.dir().join("cap-0001.png")]);
        assert!(
            !b.set_annotated("nope.png", "x.png", b"", vec![])
                .expect("none")
        );
    }

    #[test]
    fn rotating_bundle_keeps_the_last_items() {
        let root = tempfile::tempdir().expect("tmp");
        let mut b = Bundle::create(root.path(), "W1", Some("watch")).expect("create");
        for i in 0..5u8 {
            b.add_item(&[i], Item::default()).expect("add");
            b.retain_last(3).expect("retain");
        }
        let files: Vec<&str> = b.manifest().items.iter().map(|i| i.file.as_str()).collect();
        assert_eq!(files, ["cap-0003.png", "cap-0004.png", "cap-0005.png"]);
        assert!(!b.dir().join("cap-0001.png").exists());
        assert_eq!(
            std::fs::read(b.dir().join("cap-0005.png")).expect("read"),
            [4]
        );
        // Reopened from disk, numbering continues.
        let mut again = Bundle::open(b.dir()).expect("open");
        again.add_item(b"x", Item::default()).expect("add");
        assert_eq!(
            again.manifest().items.last().map(|i| i.file.as_str()),
            Some("cap-0006.png")
        );
    }

    #[test]
    fn session_lifecycle() {
        let root = tempfile::tempdir().expect("tmp");
        let mut b = Bundle::create(root.path(), "B1", Some("demo")).expect("create");
        assert!(active(root.path()).is_none());
        set_active(root.path(), Some(b.dir())).expect("set active");
        assert_eq!(active(root.path()), Some(b.dir().to_path_buf()));

        b.add_item(
            b"pngbytes",
            Item {
                kind: "region".into(),
                w: 10,
                h: 5,
                scale: 1.0,
                ..Item::default()
            },
        )
        .expect("add");
        assert!(b.dir().join("cap-0001.png").exists());
        let re = Bundle::open(b.dir()).expect("reopen");
        assert_eq!(re.manifest().items.len(), 1);
        assert!(!re.manifest().sealed);

        b.seal().expect("seal");
        let m: Manifest =
            serde_json::from_slice(&std::fs::read(b.dir().join("manifest.json")).expect("mf"))
                .expect("parse");
        assert!(m.sealed);
        assert_eq!(m.items[0].sha256.as_deref().map(str::len), Some(64));

        set_active(root.path(), None).expect("clear");
        assert!(active(root.path()).is_none());
    }
}
