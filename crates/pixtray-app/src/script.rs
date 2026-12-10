//! M13: helpers for scripted captures (`pixtray capture --window`,
//! `pixtray watch`): find a window by title or program, wait until it
//! stops changing, capture it, and keep the state of a watch for agents.

use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(target_os = "windows")]
use std::time::Instant;

use pixtray_capture::{CaptureOpts, CaptureTarget, Frame, WindowInfo};
use serde::{Deserialize, Serialize};

/// The topmost visible window whose title contains `query` or whose
/// program is `query` (with or without `.exe`), case-insensitive. A
/// rebuilt app gets a new window: it is looked up again every time.
#[must_use]
pub fn find_window(query: &str) -> Option<WindowInfo> {
    match_window(query, false)
}

/// The window `find_window` would have picked if it were not minimized,
/// so the caller can say "minimized" instead of "no match" (issue #5).
#[must_use]
pub fn find_minimized_window(query: &str) -> Option<WindowInfo> {
    match_window(query, true)
}

fn match_window(query: &str, minimized: bool) -> Option<WindowInfo> {
    let backend = crate::capture::default_backend();
    let mut wins = backend.windows().ok()?;
    wins.retain(|w| w.minimized == minimized);
    pick_window(wins, query)
}

/// A program-name match wins over a title match; topmost first.
fn pick_window(mut wins: Vec<WindowInfo>, query: &str) -> Option<WindowInfo> {
    let q = query.to_lowercase();
    let exe = if std::path::Path::new(&q)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        q.clone()
    } else {
        format!("{q}.exe")
    };
    wins.sort_by_key(|w| w.z_order);
    let i = wins
        .iter()
        .position(|w| w.process.to_lowercase() == exe)
        .or_else(|| {
            wins.iter()
                .position(|w| w.title.to_lowercase().contains(&q))
        })?;
    Some(wins.swap_remove(i))
}

/// Wait until the window's screen area stops changing (two calm checks
/// in a row, 70 ms apart) or `timeout`. `true` when it settled.
#[must_use]
pub fn wait_stable(w: &WindowInfo, timeout: Duration) -> bool {
    #[cfg(target_os = "windows")]
    {
        let b = w.bounds;
        let Ok(mut g) = pixtray_media::grab::Grabber::with(
            pixtray_media::Area {
                x: b.left,
                y: b.top,
                w: u32::try_from(b.width()).unwrap_or(1).max(1),
                h: u32::try_from(b.height()).unwrap_or(1).max(1),
            },
            false,
            false,
        ) else {
            return false;
        };
        let t0 = Instant::now();
        let mut prev: Option<(Vec<u8>, u32, u32)> = None;
        let mut calm = 0;
        while t0.elapsed() < timeout {
            let (gw, gh) = g.size();
            let Ok(px) = g.grab() else { return false };
            let small = crate::vdiff::shrink(px, gw, gh, 320);
            if let Some((p, pw, ph)) = &prev
                && (*pw, *ph) == (small.1, small.2)
                && crate::vdiff::changed_ratio(p, &small.0, *pw, *ph, &[]) <= 0.002
            {
                calm += 1;
                if calm >= 2 {
                    return true;
                }
            } else {
                calm = 0;
            }
            prev = Some(small);
            std::thread::sleep(Duration::from_millis(70));
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (w, timeout);
        true
    }
}

/// Capture a window (works when it is behind others).
pub fn capture_window(w: &WindowInfo) -> pixtray_capture::Result<Frame> {
    let backend = crate::capture::default_backend();
    backend.capture(
        &CaptureTarget::Window(w.hwnd),
        &CaptureOpts {
            cursor: false,
            client_area: false,
        },
    )
}

/// State of a `pixtray watch` run, read by the MCP `get_watch_latest`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WatchState {
    /// Slug of the window query.
    pub watch_id: String,
    /// What is watched (`--window`).
    pub window: String,
    /// Trigger: `file:<dir>` or `window`.
    pub trigger: String,
    /// The rotating bundle.
    pub bundle_dir: PathBuf,
    /// Newest capture file (inside the bundle).
    pub latest: Option<PathBuf>,
    /// When it was taken (Unix ms).
    pub latest_ms: i64,
    /// Program and title of the captured window (policy checks).
    pub process: String,
    /// Window title.
    pub title: String,
    /// Captures taken since the watch started.
    pub count: u64,
    /// Watcher process id, and when it last wrote this file.
    pub pid: u32,
    /// Unix ms of the last update.
    pub updated_ms: i64,
}

/// `watch-myapp` style id from a window query.
#[must_use]
pub fn watch_id(query: &str) -> String {
    let mut s: String = query
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let s = s.trim_matches('-');
    format!("watch-{}", if s.is_empty() { "window" } else { s })
}

/// Folder of the watch state files.
#[must_use]
pub fn watches_dir(root: &Path) -> PathBuf {
    root.join("watches")
}

/// Write a watch state (atomically).
pub fn save_watch(root: &Path, st: &WatchState) -> std::io::Result<()> {
    let dir = watches_dir(root);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{}.json.tmp", st.watch_id));
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(st).map_err(std::io::Error::other)?,
    )?;
    std::fs::rename(tmp, dir.join(format!("{}.json", st.watch_id)))
}

/// All watch states, newest first.
#[must_use]
pub fn list_watches(root: &Path) -> Vec<WatchState> {
    let mut v: Vec<WatchState> = std::fs::read_dir(watches_dir(root))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .collect();
    v.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(process: &str, title: &str, z: u32) -> WindowInfo {
        WindowInfo {
            hwnd: u64::from(z),
            title: title.into(),
            process: process.into(),
            pid: 1,
            bounds: pixtray_capture::Rect::new(0, 0, 10, 10),
            minimized: false,
            maximized: false,
            z_order: z,
            display_id: None,
        }
    }

    #[test]
    fn program_name_beats_title_then_topmost() {
        let wins = vec![
            win("chrome.exe", "Discord in a tab", 0),
            win("Discord.exe", "@someone - Discord", 3),
            win("Discord.exe", "Discord updater", 2),
        ];
        let w = pick_window(wins.clone(), "discord.exe").expect("match");
        assert_eq!(w.z_order, 2);
        let w = pick_window(wins.clone(), "Discord").expect("match");
        assert_eq!(w.process, "Discord.exe");
        let w = pick_window(wins, "in a tab").expect("match");
        assert_eq!(w.process, "chrome.exe");
        assert!(pick_window(Vec::new(), "x").is_none());
    }

    #[test]
    fn watch_ids_are_slugs() {
        assert_eq!(watch_id("My App: Dev!"), "watch-my-app-dev");
        assert_eq!(watch_id("vite.exe"), "watch-vite-exe");
        assert_eq!(watch_id("***"), "watch-window");
    }

    #[test]
    fn watch_state_round_trip() {
        let d = tempfile::tempdir().expect("tmp");
        let st = WatchState {
            watch_id: "watch-a".into(),
            window: "A".into(),
            updated_ms: 5,
            ..Default::default()
        };
        save_watch(d.path(), &st).expect("save");
        let all = list_watches(d.path());
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].window, "A");
    }
}
