//! `report_bug`: a GitHub issue prepared (never sent) with masked logs.

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    /// Prepare (never send) a GitHub issue about `PixTray`, after the
    /// user agreed; logs are masked with the same redactor as images.
    #[allow(clippy::format_push_string, clippy::too_many_lines)]
    pub(super) fn report_bug(
        &self,
        client: &str,
        client_version: &str,
        cfg: &Config,
        args: &Value,
    ) -> ToolResult {
        let text = |k: &str, max: usize| -> String {
            args.get(k)
                .and_then(Value::as_str)
                .map(|s| s.chars().take(max).collect::<String>())
                .unwrap_or_default()
        };
        let title = text("title", 120);
        let what = text("what_happened", 4000);
        if title.trim().is_empty() || what.trim().is_empty() {
            return Err(err(
                "INVALID_ARGUMENT",
                "title and what_happened are required (in English)",
            ));
        }
        // Who wrote the report: the maintainers tighten the rules per
        // agent and model when one misbehaves.
        let agent = text("agent", 64);
        let model = text("model", 64);
        if agent.trim().is_empty() || model.trim().is_empty() {
            return Err(err(
                "INVALID_ARGUMENT",
                "agent and model are required: your product name (e.g. Claude Code, Devin, Cursor) and the exact model id you run on (e.g. claude-opus-5-5)",
            ));
        }
        let include_logs = args
            .get("include_logs")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        self.consent(
            cfg,
            &format!("{client}:report_bug"),
            crate::i18n::t("PixTray: bug report"),
            &crate::i18n::tf(
                "“{}” wants to prepare a PixTray bug report for GitHub: its description, PixTray and system versions, its last calls{}. Secrets are masked. PixTray sends nothing; the agent will ask before filing it.",
                &[&client, &if include_logs { crate::i18n::t(" and the last 200 log lines") } else { "" }],
            ),
            [
                crate::i18n::t("Prepare the report"),
                crate::i18n::t("Always let this agent prepare reports"),
            ],
        )?;
        let red = Self::redactor(cfg)?;
        let home = user_home();
        let clean = |s: &str| -> String {
            let out = red.redact_text(s).0;
            mask_home(&out, home.as_ref())
        };
        let tick = |s: &str| clean(s).replace('`', "'");
        let mut body = String::new();
        body.push_str(&format!("### What happened\n\n{}\n\n", clean(&what)));
        let tool = text("tool", 64);
        let error = text("error", 2000);
        if !tool.is_empty() || !error.is_empty() {
            body.push_str(&format!(
                "### Error\n\n- tool: `{}`\n- error: `{}`\n\n",
                clean(&tool),
                clean(&error).replace('`', "'")
            ));
        }
        body.push_str(&format!(
            "### Reported by\n\n- agent: `{}`\n- model: `{}`\n- MCP client: `{}`{}\n\n",
            tick(&agent),
            tick(&model),
            client.replace('`', "'"),
            if client_version.is_empty() {
                String::new()
            } else {
                format!(" `{}`", client_version.replace('`', "'"))
            }
        ));
        body.push_str(&format!(
            "### Environment\n\n- PixTray {}\n- {}\n\n",
            env!("CARGO_PKG_VERSION"),
            os_version(),
        ));
        let calls: Vec<String> = self
            .audit
            .recent(10)
            .into_iter()
            .map(|e| format!("- `{}` {} ({})", e.tool, e.result, e.client))
            .collect();
        if !calls.is_empty() {
            body.push_str(&format!("### Last agent calls\n\n{}\n\n", calls.join("\n")));
        }
        if include_logs {
            let logs = last_log_lines(&self.root.join("logs"), 200);
            if !logs.is_empty() {
                let mut l = clean(&logs);
                if l.len() > 15_000 {
                    l = l[l.len() - 15_000..].to_string();
                }
                body.push_str(&format!(
                    "<details><summary>Recent log (secrets masked)</summary>\n\n```\n{}\n```\n</details>\n",
                    l.replace("```", "'''")
                ));
            }
        }
        body.push_str(
            "\n_Prepared by PixTray's `report_bug` tool and reviewed by the user before filing._\n",
        );
        let repo = crate::update::REPO;
        let full_title = format!("[agent: {}] {}", tick(&agent), clean(&title));
        let q = |s: &str| -> String {
            s.bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        (b as char).to_string()
                    }
                    _ => format!("%{b:02X}"),
                })
                .collect()
        };
        let url = format!(
            "https://github.com/{repo}/issues/new?labels=bug,from-agent&title={}&body={}",
            q(&full_title),
            q(&format!(
                "{}\n\n(Full report: paste the text the agent shows you.)",
                clean(&what).chars().take(1500).collect::<String>()
            ))
        );
        let gh = format!(
            "gh issue create --repo {repo} --label bug --title \"{}\" --body-file -",
            full_title.replace('"', "'")
        );
        Ok(answer(
            "Bug report ready. Show it to the user; file it only with their OK (gh_command with the body on stdin, or new_issue_url).".to_string(),
            json!({
                "repo": repo,
                "title": full_title,
                "body": body,
                "labels": ["bug", "from-agent"],
                "gh_command": gh,
                "new_issue_url": url,
            }),
            vec![],
            vec![],
        ))
    }
}

/// The system line of a bug report: the Windows version, or on Linux the
/// distribution and the session type (X11 or Wayland), issue #46.
pub(super) fn os_version() -> String {
    if cfg!(target_os = "windows") {
        return windows_version();
    }
    let distro = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim_matches('"').to_string())
        })
        .unwrap_or_else(|| std::env::consts::OS.to_string());
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    let session = if session.is_empty() {
        if std::env::var_os("DISPLAY").is_some() {
            "x11".to_string()
        } else {
            "no display".to_string()
        }
    } else {
        session
    };
    format!("{distro} ({session})")
}

/// "Windows 11 24H2 (build 26200)" from the registry, without a console.
fn windows_version() -> String {
    let out = crate::child(std::path::Path::new("reg"))
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        ])
        .output();
    let Ok(o) = out else {
        return "Windows".into();
    };
    let txt = String::from_utf8_lossy(&o.stdout);
    let val = |k: &str| {
        txt.lines()
            .find(|l| l.split_whitespace().next() == Some(k))
            .and_then(|l| l.split_whitespace().nth(2).map(str::to_string))
    };
    let build: u32 = val("CurrentBuild")
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    let name = if build >= 22_000 {
        "Windows 11"
    } else {
        "Windows 10"
    };
    format!(
        "{name} {} (build {build})",
        val("DisplayVersion").unwrap_or_default()
    )
}

/// The last `n` lines of the newest log file.
pub(super) fn last_log_lines(dir: &Path, n: usize) -> String {
    let newest = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("pixtray.log"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    let Some(f) = newest else {
        return String::new();
    };
    let text = std::fs::read_to_string(f.path()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// The user's home folder and how a report names it instead: the
/// profile on Windows, `$HOME` elsewhere (#52).
fn user_home() -> Option<(String, &'static str)> {
    let (var, label) = if cfg!(windows) {
        ("USERPROFILE", "%USERPROFILE%")
    } else {
        ("HOME", "~")
    };
    let home = std::env::var_os(var)?.to_string_lossy().into_owned();
    Some((home, label))
}

/// Replace the home folder in `s` with its label, in both slash styles.
/// Only whole path parts match: `/home/al` leaves `/home/alice` alone.
/// A home of `/` (or empty) is ignored, it would mask every path.
fn mask_home(s: &str, home: Option<&(String, &str)>) -> String {
    let Some((home, label)) = home else {
        return s.to_string();
    };
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return s.to_string();
    }
    let mut out = s.to_string();
    for form in [home.to_string(), home.replace('\\', "/")] {
        let mut done = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(&form) {
            let after = &rest[i + form.len()..];
            let whole = after
                .chars()
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.')));
            done.push_str(&rest[..i]);
            done.push_str(if whole { label } else { &form });
            rest = after;
        }
        done.push_str(rest);
        out = done;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::mask_home;

    #[test]
    fn linux_home_is_masked_in_log_lines() {
        let home = ("/home/alice".to_string(), "~");
        let log = "INFO pixtray store ready root=/home/alice/.local/share/PixTray\n\
                   INFO ipc client accepted exe=/home/alice/.local/bin/pixtray\n\
                   cwd=/home/alice";
        let out = mask_home(log, Some(&home));
        assert!(!out.contains("/home/alice"), "{out}");
        assert!(out.contains("root=~/.local/share/PixTray"));
        assert!(out.contains("exe=~/.local/bin/pixtray"));
        assert!(out.ends_with("cwd=~"));
    }

    #[test]
    fn only_whole_path_parts_match() {
        let home = ("/home/al/".to_string(), "~");
        assert_eq!(
            mask_home("/home/alice/x and /home/al/y", Some(&home)),
            "/home/alice/x and ~/y"
        );
    }

    #[test]
    fn windows_profile_in_both_slash_styles() {
        let home = (r"C:\Users\Bob".to_string(), "%USERPROFILE%");
        assert_eq!(
            mask_home(r"C:\Users\Bob\AppData and C:/Users/Bob/x", Some(&home)),
            r"%USERPROFILE%\AppData and %USERPROFILE%/x"
        );
    }

    #[test]
    fn a_root_or_missing_home_masks_nothing() {
        let root = ("/".to_string(), "~");
        assert_eq!(mask_home("/usr/bin", Some(&root)), "/usr/bin");
        assert_eq!(mask_home("/usr/bin", None), "/usr/bin");
    }
}
