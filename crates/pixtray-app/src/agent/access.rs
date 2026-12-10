//! Who may see what, and which file an agent is handed (audit SEC-01 to
//! SEC-04, SEC-09). Every agent-facing read of a stored capture or a
//! bundle goes through here, so the window policy, the masking and the
//! file handed out cannot drift apart between tools, resources and links.
//!
//! Three kinds of files:
//! - originals: the user's captures, never handed to an agent while
//!   redaction is on;
//! - agent copies: masked PNGs under `<root>/agent-copies/`, cached per
//!   redaction settings, which is what an agent may open;
//! - bundle views: `<root>/agent-copies/bundles/<id>/`, the items the
//!   agent may see, masked, with a filtered `manifest.json`.

use std::path::{Path, PathBuf};

use pixtray_annotate::Image;
use pixtray_bundle::{Item, Manifest};
use pixtray_core::Config;
use pixtray_security::{Redactor, WinInfo, WindowPolicy};
use pixtray_store::{Capture, CaptureKind, Source};

use super::{ToolError, decode_any, err, ocr_redact};

fn win(process: Option<&str>, title: Option<&str>) -> WinInfo {
    WinInfo {
        hwnd: 0,
        process: process.unwrap_or_default().to_string(),
        title: title.unwrap_or_default().to_string(),
        bounds: (0, 0, 0, 0),
        excluded_from_capture: false,
    }
}

/// SEC-04: may `client` see stored capture `c`? A capture without a
/// window (screen, region, CLI) can show any app: in allowlist mode only
/// the agent's own captures, blacked out when they were taken, pass.
pub(super) fn capture_visible(client: &str, policy: &WindowPolicy, c: &Capture) -> bool {
    let process = c.window_process.as_deref().unwrap_or_default();
    if process.is_empty() {
        return !policy.is_allowlist() || matches!(c.source, Source::Agent(_));
    }
    !policy.blocks(
        Some(client),
        &win(c.window_process.as_deref(), c.window_title.as_deref()),
    )
}

/// SEC-02: may `client` see bundle item `it`? Same rule as captures; an
/// item has no provenance, so in allowlist mode an item without a
/// window is hidden.
pub(super) fn item_visible(client: &str, policy: &WindowPolicy, it: &Item) -> bool {
    let process = it.window_process.as_deref().unwrap_or_default();
    if process.is_empty() {
        return !policy.is_allowlist();
    }
    !policy.blocks(
        Some(client),
        &win(it.window_process.as_deref(), it.window_title.as_deref()),
    )
}

/// Decode a file under `root` and mask it for an agent. Fails closed
/// (SEC-03): when OCR redaction is on and OCR fails, nothing is returned.
pub(super) fn load_masked(
    root: &Path,
    path: &Path,
    cfg: &Config,
    red: &Redactor,
) -> Result<(Image, u32), ToolError> {
    let canon = inside(root, path)?;
    let mut img = decode_any(&canon)?;
    let mut list = Vec::new();
    if cfg.security.redact.enabled {
        ocr_redact(&mut img, cfg, red, &mut list).map_err(redaction_failed)?;
    }
    Ok((img, u32::try_from(list.len()).unwrap_or(u32::MAX)))
}

/// The error for a masking step that could not run (SEC-03).
pub(super) fn redaction_failed(e: String) -> ToolError {
    err(
        "REDACTION_FAILED",
        format!(
            "PixTray could not check this image for secrets ({e}), so it is not shared; retry, or ask the user to {}",
            super::where_to_set(
                "look at OCR in PixTray > Agents",
                "the [security.redact] options",
                None
            )
        ),
    )
}

/// Canonical `path`, refused unless it is inside `root` (SEC-08).
pub(super) fn inside(root: &Path, path: &Path) -> Result<PathBuf, ToolError> {
    let canon = path
        .canonicalize()
        .map_err(|e| err("NOT_FOUND", e.to_string()))?;
    let root = root
        .canonicalize()
        .map_err(|e| err("INTERNAL", e.to_string()))?;
    if !canon.starts_with(&root) {
        return Err(err(
            "DENIED_BY_POLICY",
            "file is outside the PixTray folder",
        ));
    }
    Ok(canon)
}

/// Short key of the settings that shape a masked copy: a change to them
/// makes new copies instead of reusing stale ones.
fn settings_key(cfg: &Config) -> String {
    let s = serde_json::to_vec(&cfg.security.redact).unwrap_or_default();
    pixtray_bundle::sha256_hex(&s)[..10].to_string()
}

fn copies(root: &Path) -> PathBuf {
    root.join("agent-copies")
}

/// Write (once) the masked PNG of `src` as `<root>/agent-copies/<name>-<key>.png`.
pub(super) fn masked_file(
    root: &Path,
    src: &Path,
    name: &str,
    cfg: &Config,
    red: &Redactor,
) -> Result<PathBuf, ToolError> {
    let dir = copies(root);
    let dst = dir.join(format!("{name}-{}.png", settings_key(cfg)));
    if dst.is_file() {
        return Ok(dst);
    }
    let (img, _) = load_masked(root, src, cfg, red)?;
    let png = img
        .encode_png()
        .map_err(|e| err("INTERNAL", e.to_string()))?;
    std::fs::create_dir_all(&dir).map_err(|e| err("INTERNAL", e.to_string()))?;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, &png).map_err(|e| err("INTERNAL", e.to_string()))?;
    std::fs::rename(&tmp, &dst).map_err(|e| err("INTERNAL", e.to_string()))?;
    Ok(dst)
}

/// SEC-01: the file an agent may open for capture `c`, or `None` when
/// none can be handed out.
///
/// - Captures an agent took are stored masked: the file itself.
/// - Redaction off: the file itself (the user chose so).
/// - A user image: a masked copy.
/// - A user recording: nothing (it cannot be masked frame by frame here;
///   `extract_frames` gives masked key frames).
pub(super) fn capture_file(
    root: &Path,
    c: &Capture,
    cfg: &Config,
    red: &Redactor,
) -> Result<Option<PathBuf>, ToolError> {
    if matches!(c.source, Source::Agent(_)) || !cfg.security.redact.enabled {
        return Ok(Some(c.path.clone()));
    }
    if c.kind != CaptureKind::Image {
        return Ok(None);
    }
    masked_file(root, &c.path, &c.id, cfg, red).map(Some)
}

/// What an agent sees of a bundle.
pub(super) struct BundleView {
    /// Folder handed to the agent: the bundle itself, or its masked view.
    pub dir: PathBuf,
    /// Filtered manifest (titles and comments masked, hidden items gone).
    pub manifest: Manifest,
    /// Items left out by the window policy.
    pub withheld: usize,
}

impl BundleView {
    /// Path of item `it` of the view.
    pub fn file(&self, it: &Item) -> PathBuf {
        self.dir.join(&it.file)
    }
}

fn mask_item_text(it: &mut Item, red: &Redactor) {
    if let Some(t) = &it.window_title {
        it.window_title = Some(red.redact_text(t).0);
    }
    for a in &mut it.annotations {
        if let Some(c) = &a.comment {
            a.comment = Some(red.redact_text(c).0);
        }
    }
    it.original = None;
}

/// SEC-01/02/09: the agent's view of the bundle in `dir`. With redaction
/// on, or when items are withheld, the agent gets
/// `<root>/agent-copies/bundles/<id>/`: only the items it may see, as
/// masked PNGs, and a filtered manifest. Recordings are left out of a
/// masked view.
pub(super) fn bundle_view(
    root: &Path,
    dir: &Path,
    m: &Manifest,
    client: &str,
    policy: &WindowPolicy,
    cfg: &Config,
    red: &Redactor,
) -> Result<BundleView, ToolError> {
    let mut manifest = m.clone();
    manifest.items.retain(|it| item_visible(client, policy, it));
    let mut withheld = m.items.len() - manifest.items.len();
    if !cfg.security.redact.enabled && withheld == 0 {
        for it in &mut manifest.items {
            mask_item_text(it, red);
        }
        return Ok(BundleView {
            dir: dir.to_path_buf(),
            manifest,
            withheld,
        });
    }
    let view = copies(root).join("bundles").join(&m.id);
    let _ = std::fs::remove_dir_all(&view);
    std::fs::create_dir_all(&view).map_err(|e| err("INTERNAL", e.to_string()))?;
    let mut kept = Vec::new();
    for mut it in manifest.items {
        let src = dir.join(&it.file);
        let image = Path::new(&it.file)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .is_some_and(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp"));
        if !image {
            withheld += 1;
            continue;
        }
        let name = format!(
            "item-{}",
            it.sha256
                .clone()
                .unwrap_or_else(|| pixtray_bundle::sha256_hex(it.file.as_bytes()))
        );
        let copy = masked_file(root, &src, &name, cfg, red)?;
        let file = format!(
            "{}.png",
            Path::new(&it.file)
                .file_stem()
                .map_or_else(|| "item".into(), |s| s.to_string_lossy())
        );
        std::fs::copy(&copy, view.join(&file)).map_err(|e| err("INTERNAL", e.to_string()))?;
        it.file = file;
        it.sha256 = std::fs::read(view.join(&it.file))
            .ok()
            .map(|b| pixtray_bundle::sha256_hex(&b));
        mask_item_text(&mut it, red);
        kept.push(it);
    }
    manifest.items = kept;
    let json =
        serde_json::to_string_pretty(&manifest).map_err(|e| err("INTERNAL", e.to_string()))?;
    std::fs::write(view.join("manifest.json"), json).map_err(|e| err("INTERNAL", e.to_string()))?;
    Ok(BundleView {
        dir: view,
        manifest,
        withheld,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(mode: &str) -> Config {
        let mut c = Config::default();
        c.security.mode = mode.into();
        c.security.allow_processes = vec!["code.exe".into()];
        c
    }

    fn cap(process: Option<&str>, source: Source) -> Capture {
        Capture {
            id: "x".into(),
            created_at: 0,
            kind: CaptureKind::Image,
            path: PathBuf::from("x.png"),
            w: None,
            h: None,
            scale: None,
            display_id: None,
            window_title: None,
            window_process: process.map(str::to_string),
            window_pid: None,
            window_hwnd: None,
            window_bounds: None,
            cursor: None,
            sha256: None,
            source,
            ocr_text: None,
            annotations_json: None,
            redactions_json: None,
            pinned: false,
            size_bytes: None,
        }
    }

    #[test]
    fn allowlist_hides_user_captures_without_a_window() {
        let p = WindowPolicy::from_config(&cfg("allowlist").security).expect("policy");
        assert!(!capture_visible("a", &p, &cap(None, Source::User)));
        assert!(capture_visible(
            "a",
            &p,
            &cap(None, Source::Agent("a".into()))
        ));
        assert!(capture_visible(
            "a",
            &p,
            &cap(Some("Code.exe"), Source::User)
        ));
        assert!(!capture_visible(
            "a",
            &p,
            &cap(Some("chrome.exe"), Source::User)
        ));
        let d = WindowPolicy::from_config(&cfg("denylist").security).expect("policy");
        assert!(capture_visible("a", &d, &cap(None, Source::User)));
        assert!(!capture_visible(
            "a",
            &d,
            &cap(Some("KeePass.exe"), Source::User)
        ));
    }

    #[test]
    fn bundle_items_follow_the_window_policy() {
        let d = WindowPolicy::from_config(&cfg("denylist").security).expect("policy");
        let it = |p: &str| Item {
            window_process: Some(p.into()),
            ..Item::default()
        };
        assert!(item_visible("a", &d, &it("Code.exe")));
        assert!(!item_visible("a", &d, &it("1Password.exe")));
    }
}
