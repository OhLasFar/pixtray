//! Window allow/deny policy (S2) and the blackout geometry for
//! whole-screen captures.

use pixtray_core::SecurityConfig;
use regex::{Regex, RegexBuilder};

/// Executables agents never see, whatever the configuration.
pub const BUILTIN_DENY_PROCESSES: &[&str] = &[
    "1password.exe",
    "bitwarden.exe",
    "keepass.exe",
    "keepassxc.exe",
    "dashlane.exe",
    "lastpass.exe",
    "enpass.exe",
    "protonpass.exe",
    "credentialuibroker.exe",
    "consent.exe",
    "sechealthui.exe",
    "securityhealthhost.exe",
    "pixtray.exe",
    // Linux credential UI (no `.exe`). WM_CLASS is matched with or
    // without a desktop-id prefix (`org.keepassxc.KeePassXC`).
    "seahorse",
    "kwalletmanager",
    "kwalletmanager5",
    "gcr-prompter",
];

/// Titles agents never see (case-insensitive regex).
pub const BUILTIN_DENY_TITLES: &[&str] = &[
    r"gestionnaire d'identification",
    r"credential manager",
    r"^windows security$",
    r"^sécurité windows$",
    r"keepass",
    r"bitwarden",
    r"1password",
];

/// Minimal window description the policy needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinInfo {
    /// OS handle.
    pub hwnd: u64,
    /// Executable name (`Code.exe`).
    pub process: String,
    /// Window title.
    pub title: String,
    /// Bounds `(left, top, right, bottom)` in virtual-desktop pixels.
    pub bounds: (i32, i32, i32, i32),
    /// The window opted out of capture (`WDA_EXCLUDEFROMCAPTURE`).
    pub excluded_from_capture: bool,
}

/// Compiled policy.
#[derive(Debug)]
pub struct WindowPolicy {
    allowlist: bool,
    deny_processes: Vec<String>,
    deny_titles: Vec<Regex>,
    allow_processes: Vec<String>,
    by_client: Vec<(String, Vec<String>)>,
}

fn ci(pattern: &str) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .map_err(|e| format!("regex {pattern:?}: {e}"))
}

fn lower(v: &[String]) -> Vec<String> {
    v.iter().map(|s| s.trim().to_lowercase()).collect()
}

/// Comparable process name: basename, lower case, no trailing `.exe`.
/// `Code.exe`, `code` and `org.gnome.Code` share tokens so a Windows deny
/// list still hides the same apps on X11 (`WM_CLASS`).
fn proc_key(s: &str) -> String {
    let base = s.rsplit(['/', '\\']).next().unwrap_or(s).trim();
    let lower = base.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

fn same_proc(rule: &str, process: &str) -> bool {
    let rule = proc_key(rule);
    let process = proc_key(process);
    if rule.is_empty() || process.is_empty() {
        return false;
    }
    if rule == process {
        return true;
    }
    let token = |s: &str, needle: &str| {
        s.split(['.', '-', '_'])
            .any(|part| !part.is_empty() && part == needle)
    };
    token(&process, &rule) || token(&rule, &process)
}

impl WindowPolicy {
    /// Compile from config. Invalid regexes are an error (never silently
    /// dropped: a dropped deny rule would leak).
    pub fn from_config(cfg: &SecurityConfig) -> Result<Self, String> {
        let mut deny_processes: Vec<String> = BUILTIN_DENY_PROCESSES
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        deny_processes.extend(lower(&cfg.deny_processes));
        let mut deny_titles = Vec::new();
        for p in BUILTIN_DENY_TITLES {
            deny_titles.push(ci(p)?);
        }
        for p in &cfg.deny_titles {
            deny_titles.push(ci(p)?);
        }
        Ok(Self {
            allowlist: cfg.mode == "allowlist",
            deny_processes,
            deny_titles,
            allow_processes: lower(&cfg.allow_processes),
            by_client: cfg
                .deny_by_client
                .iter()
                .map(|(k, v)| (k.to_lowercase(), lower(v)))
                .collect(),
        })
    }

    /// Allowlist mode: agents only see the allowed processes.
    pub fn is_allowlist(&self) -> bool {
        self.allowlist
    }

    /// Strict allowlist mode with nothing allowed: agents see nothing.
    /// Surfaced as a warning in Settings (U1 edge case).
    pub fn allowlist_is_empty(&self) -> bool {
        self.allowlist && self.allow_processes.is_empty()
    }

    /// Whether `client` may see this window. Deny rules always win over
    /// the allowlist.
    pub fn blocks(&self, client: Option<&str>, w: &WinInfo) -> bool {
        if w.excluded_from_capture {
            return true;
        }
        let proc = &w.process;
        if self.deny_processes.iter().any(|d| same_proc(d, proc)) {
            return true;
        }
        if self.deny_titles.iter().any(|r| r.is_match(&w.title)) {
            return true;
        }
        if let Some(c) = client.map(str::to_lowercase)
            && self
                .by_client
                .iter()
                .any(|(k, v)| *k == c && v.iter().any(|p| same_proc(p, proc)))
        {
            return true;
        }
        // Allow rules match the name exactly (only `.exe` and case are
        // ignored): the token match above is fine for deny rules, where
        // hiding more is safe, but here it would let `evil-code` through
        // an allowlist that names `code`.
        self.allowlist
            && !self
                .allow_processes
                .iter()
                .any(|p| proc_key(p) == proc_key(proc))
    }
}

/// Rectangle `(left, top, right, bottom)`, exclusive right/bottom.
pub type R = (i32, i32, i32, i32);

fn empty(r: &R) -> bool {
    r.2 <= r.0 || r.3 <= r.1
}

/// `a` minus `b` as up to four disjoint rectangles.
pub fn subtract(a: R, b: R) -> Vec<R> {
    let i = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    if empty(&i) {
        return vec![a];
    }
    let mut out = Vec::with_capacity(4);
    let parts = [
        (a.0, a.1, a.2, i.1), // above
        (a.0, i.3, a.2, a.3), // below
        (a.0, i.1, i.0, i.3), // left
        (i.2, i.1, a.2, i.3), // right
    ];
    for p in parts {
        if !empty(&p) {
            out.push(p);
        }
    }
    out
}

/// Visible parts of every blocked window, given all top-level windows in
/// z-order (topmost first). These are blacked out of whole-screen agent
/// captures; windows above a blocked one stay visible.
pub fn blackout_regions(windows_topmost_first: &[(R, bool)]) -> Vec<R> {
    let mut out = Vec::new();
    for (i, (rect, blocked)) in windows_topmost_first.iter().enumerate() {
        if !blocked {
            continue;
        }
        let mut visible = vec![*rect];
        for (above, _) in &windows_topmost_first[..i] {
            visible = visible
                .into_iter()
                .flat_map(|v| subtract(v, *above))
                .collect();
            if visible.is_empty() {
                break;
            }
        }
        out.extend(visible);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(process: &str, title: &str) -> WinInfo {
        WinInfo {
            hwnd: 1,
            process: process.into(),
            title: title.into(),
            bounds: (0, 0, 100, 100),
            excluded_from_capture: false,
        }
    }

    #[test]
    fn keepass_is_always_blocked() {
        let p = WindowPolicy::from_config(&SecurityConfig::default()).expect("policy");
        assert!(p.blocks(None, &win("KeePass.exe", "db.kdbx - KeePass")));
        assert!(p.blocks(None, &win("explorer.exe", "Gestionnaire d'identification")));
        assert!(p.blocks(Some("claude-code"), &win("KeePassXC.exe", "x")));
        assert!(p.blocks(None, &win("keepassxc", "db")));
        assert!(p.blocks(None, &win("org.keepassxc.KeePassXC", "db")));
        assert!(p.blocks(None, &win("pixtray", "PixTray")));
        assert!(p.blocks(None, &win("seahorse", "Passwords")));
        assert!(!p.blocks(None, &win("Code.exe", "main.rs - PixTray")));
        let mut excluded = win("Teams.exe", "call");
        excluded.excluded_from_capture = true;
        assert!(p.blocks(None, &excluded));
    }

    #[test]
    fn allowlist_mode_hides_everything_else_but_deny_still_wins() {
        let cfg = SecurityConfig {
            mode: "allowlist".into(),
            allow_processes: vec!["Code.exe".into(), "keepass.exe".into()],
            ..SecurityConfig::default()
        };
        let p = WindowPolicy::from_config(&cfg).expect("policy");
        assert!(!p.blocks(None, &win("code.exe", "x")));
        assert!(p.blocks(None, &win("chrome.exe", "x")));
        assert!(p.blocks(None, &win("keepass.exe", "x")), "deny wins");
        assert!(!p.allowlist_is_empty());
        // Same app on X11 (`WM_CLASS`, no `.exe`) is allowed...
        assert!(!p.blocks(None, &win("Code", "x")));
        // ...but an allow rule never matches a different, longer name.
        assert!(p.blocks(None, &win("evil-code.exe", "x")));
        assert!(p.blocks(None, &win("org.evil.Code", "x")));
    }

    #[test]
    fn per_client_and_title_rules() {
        let mut cfg = SecurityConfig::default();
        cfg.deny_titles.push(r"token=".into());
        cfg.deny_by_client
            .insert("codex".into(), vec!["slack.exe".into()]);
        let p = WindowPolicy::from_config(&cfg).expect("policy");
        assert!(p.blocks(None, &win("chrome.exe", "Reset password - token=abc")));
        assert!(p.blocks(Some("Codex"), &win("Slack.exe", "general")));
        assert!(!p.blocks(Some("claude-code"), &win("Slack.exe", "general")));
    }

    #[test]
    fn bad_regex_is_an_error() {
        let mut cfg = SecurityConfig::default();
        cfg.deny_titles.push("(".into());
        assert!(WindowPolicy::from_config(&cfg).is_err());
    }

    #[test]
    fn blackout_respects_z_order() {
        // Top: normal window covering the left half of the blocked one.
        let wins = [((0, 0, 50, 100), false), ((0, 0, 100, 100), true)];
        let regions = blackout_regions(&wins);
        assert_eq!(regions, vec![(50, 0, 100, 100)]);
        // Fully covered blocked window: nothing to black out.
        let covered = [((0, 0, 200, 200), false), ((10, 10, 20, 20), true)];
        assert!(blackout_regions(&covered).is_empty());
        // Blocked on top: whole rect.
        let top = [((0, 0, 10, 10), true), ((0, 0, 100, 100), false)];
        assert_eq!(blackout_regions(&top), vec![(0, 0, 10, 10)]);
    }

    #[test]
    fn subtract_produces_disjoint_parts() {
        let parts = subtract((0, 0, 10, 10), (3, 3, 6, 6));
        let area: i32 = parts.iter().map(|r| (r.2 - r.0) * (r.3 - r.1)).sum();
        assert_eq!(area, 100 - 9);
    }
}
