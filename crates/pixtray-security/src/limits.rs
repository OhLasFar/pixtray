//! Quotas and the path sandbox (S5).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Sliding-window rate limiter keyed by client.
#[derive(Debug)]
pub struct RateLimiter {
    per_window: u32,
    window: Duration,
    hits: Mutex<HashMap<String, Vec<Instant>>>,
}

impl RateLimiter {
    /// `per_window` calls per `window` and per key. `0` disables the limit.
    pub fn new(per_window: u32, window: Duration) -> Self {
        Self {
            per_window,
            window,
            hits: Mutex::new(HashMap::new()),
        }
    }

    /// Record a call; `Err(retry_after)` when over quota.
    pub fn check(&self, key: &str) -> Result<(), Duration> {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: &str, now: Instant) -> Result<(), Duration> {
        if self.per_window == 0 {
            return Ok(());
        }
        let Ok(mut map) = self.hits.lock() else {
            return Err(self.window);
        };
        let v = map.entry(key.to_string()).or_default();
        v.retain(|t| now.duration_since(*t) < self.window);
        if v.len() >= self.per_window as usize {
            let oldest = v.first().copied().unwrap_or(now);
            return Err(self.window.saturating_sub(now.duration_since(oldest)));
        }
        v.push(now);
        Ok(())
    }
}

/// Sandbox violations.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SandboxError {
    /// Absolute path, drive prefix or `..` component.
    #[error("path escapes the PixTray folder: {0}")]
    Escape(String),
    /// A component is a symlink / junction.
    #[error("symbolic links are not allowed: {0}")]
    Symlink(String),
}

/// Resolve an agent-supplied relative path inside `root`. Rejects
/// absolute paths, drive/UNC prefixes, `..`, and any existing component
/// that is a symlink or junction (no TOCTOU-free guarantee is claimed;
/// the data root is user-only so another user cannot race it).
pub fn resolve_in_sandbox(root: &Path, user: &str) -> Result<PathBuf, SandboxError> {
    // On Unix, `\` is not a separator, so `..\x` and `C:\...` would be
    // ordinary file names. Refuse them: they are Windows escapes, and a
    // backslash is never part of a PixTray relative path.
    #[cfg(not(target_os = "windows"))]
    if user.contains('\\') {
        return Err(SandboxError::Escape(user.to_string()));
    }
    let p = Path::new(user);
    let mut out = root.to_path_buf();
    for c in p.components() {
        match c {
            Component::Normal(seg) => {
                out.push(seg);
                if let Ok(md) = std::fs::symlink_metadata(&out)
                    && md.file_type().is_symlink()
                {
                    return Err(SandboxError::Symlink(user.to_string()));
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SandboxError::Escape(user.to_string()));
            }
        }
    }
    if user.contains(':') || out == root {
        // Alternate data streams (`a.png:evil`) and empty paths.
        return Err(SandboxError::Escape(user.to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_per_client() {
        let rl = RateLimiter::new(3, Duration::from_secs(60));
        let t0 = Instant::now();
        for _ in 0..3 {
            assert!(rl.check_at("a", t0).is_ok());
        }
        assert!(rl.check_at("a", t0).is_err());
        assert!(rl.check_at("b", t0).is_ok(), "separate bucket");
        assert!(rl.check_at("a", t0 + Duration::from_secs(61)).is_ok());
        assert!(
            RateLimiter::new(0, Duration::from_secs(1))
                .check("x")
                .is_ok()
        );
    }

    #[test]
    fn traversal_is_impossible() {
        let root = tempfile::tempdir().expect("tmp");
        let r = root.path();
        for bad in [
            "../x.png",
            "a/../../x.png",
            "..\\x.png",
            "C:\\Windows\\x.png",
            "\\\\server\\share\\x.png",
            "/etc/passwd",
            "a.png:stream",
            "",
            ".",
        ] {
            assert!(resolve_in_sandbox(r, bad).is_err(), "accepted {bad:?}");
        }
        let ok = resolve_in_sandbox(r, "captures/agent/x.png").expect("ok");
        assert!(ok.starts_with(r));
    }

    #[test]
    #[cfg(unix)]
    fn symlinks_are_refused() {
        let root = tempfile::tempdir().expect("tmp");
        let outside = tempfile::tempdir().expect("tmp2");
        std::os::unix::fs::symlink(outside.path(), root.path().join("link")).expect("link");
        assert!(matches!(
            resolve_in_sandbox(root.path(), "link/x.png"),
            Err(SandboxError::Symlink(_))
        ));
    }
}
