//! "Connect an agent" (M11): one-click setup for MCP clients.
//!
//! For each client: the setup command to copy, and for file-configured
//! clients a write plan (backup + before/after shown to the user) that
//! adds a `pixtray` stdio server entry. [`test_server`] launches
//! `pixtray mcp` and runs a real `tools/list`.
//!
//! Config formats were checked against each client's documentation on
//! 2026-11-22; links are in `docs/clients/`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};

/// How a client is configured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Only a CLI command (the client owns its config file).
    Command,
    /// JSON file with an `mcpServers` object.
    JsonMcpServers(PathBuf),
    /// VS Code's user `mcp.json`: a `servers` object whose entries carry
    /// a `type`. Written as a file because `code --add-mcp '<json>'` needs
    /// quoting that `cmd.exe` and Windows `PowerShell` 5.1 both break (#9).
    VsCodeMcp(PathBuf),
    /// `config.toml` with `[mcp_servers.<name>]` (Codex, Grok Build).
    CodexToml(PathBuf),
}

/// One supported client.
#[derive(Debug, Clone)]
pub struct Client {
    /// Stable id (`claude-code`, `codex`, ...).
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Command to paste in a terminal.
    pub command: String,
    /// File-based configuration, if any.
    pub kind: Kind,
    /// Official documentation.
    pub doc: &'static str,
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

/// Per-user application config folder: `%APPDATA%` on Windows,
/// `~/Library/Application Support` on macOS, `$XDG_CONFIG_HOME` (or
/// `~/.config`) on Linux, where VS Code keeps `Code/User` (issue #46).
fn appdata() -> PathBuf {
    if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map_or_else(|| home().join("AppData/Roaming"), PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home().join(".config"))
    }
}

/// Every supported client for `exe` (the `pixtray` binary).
pub fn clients(exe: &Path) -> Vec<Client> {
    let e = exe.display().to_string();
    let mut all = vec![
        Client {
            id: "claude-code",
            name: "Claude Code",
            command: format!("claude mcp add --scope user pixtray -- \"{e}\" mcp"),
            kind: Kind::Command,
            doc: "https://docs.claude.com/en/docs/claude-code/mcp",
        },
        Client {
            id: "claude-desktop",
            name: "Claude Desktop",
            command: String::new(),
            kind: Kind::JsonMcpServers(appdata().join("Claude").join("claude_desktop_config.json")),
            doc: "https://modelcontextprotocol.io/quickstart/user",
        },
        Client {
            id: "codex",
            name: "Codex CLI",
            command: format!("codex mcp add pixtray -- \"{e}\" mcp"),
            kind: Kind::CodexToml(home().join(".codex").join("config.toml")),
            doc: "https://github.com/openai/codex/blob/main/docs/config.md",
        },
        Client {
            id: "cursor",
            name: "Cursor",
            command: String::new(),
            kind: Kind::JsonMcpServers(home().join(".cursor").join("mcp.json")),
            doc: "https://docs.cursor.com/context/model-context-protocol",
        },
        Client {
            id: "gemini",
            name: "Gemini CLI",
            command: format!("gemini mcp add --scope user pixtray \"{e}\" mcp"),
            kind: Kind::JsonMcpServers(home().join(".gemini").join("settings.json")),
            doc: "https://github.com/google-gemini/gemini-cli/blob/main/docs/tools/mcp-server.md",
        },
        Client {
            id: "vscode",
            name: "VS Code",
            command: String::new(),
            kind: Kind::VsCodeMcp(appdata().join("Code").join("User").join("mcp.json")),
            doc: "https://code.visualstudio.com/docs/copilot/chat/mcp-servers",
        },
        Client {
            id: "grok",
            name: "Grok Build",
            command: format!("grok mcp add pixtray -- \"{e}\" mcp"),
            kind: Kind::CodexToml(home().join(".grok").join("config.toml")),
            doc: "https://docs.x.ai/build/features/mcp-servers",
        },
    ];
    // Claude Desktop has no Linux build: `--write` would create a file
    // nothing reads.
    if cfg!(target_os = "linux") {
        all.retain(|c| c.id != "claude-desktop");
    }
    all
}

/// A pending config write, shown to the user before it happens.
#[derive(Debug, Clone)]
pub struct WritePlan {
    /// Target file.
    pub path: PathBuf,
    /// Current content (empty when the file does not exist).
    pub before: String,
    /// Content after adding/updating the `pixtray` entry.
    pub after: String,
    /// Where the current file is copied first (when it exists).
    pub backup: Option<PathBuf>,
}

/// Add or update the `pixtray` entry under `key` in a JSON config file,
/// keeping everything else. Returns `(path, before, after)`.
fn json_plan(p: &Path, key: &str, entry: Value) -> Result<(PathBuf, String, String), String> {
    let before = std::fs::read_to_string(p).unwrap_or_default();
    let mut v: Value = if before.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&before)
            .map_err(|e| crate::i18n::tf("{} is not valid JSON: {}", &[&p.display(), &e]))?
    };
    let root = v
        .as_object_mut()
        .ok_or_else(|| crate::i18n::tf("{}: a JSON object was expected", &[&p.display()]))?;
    let servers = root
        .entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| crate::i18n::tf("{} is not an object", &[&key]))?;
    servers.insert("pixtray".into(), entry);
    let after = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())? + "\n";
    Ok((p.to_path_buf(), before, after))
}

/// Build the write plan for a file-configured client.
pub fn plan(client: &Client, exe: &Path) -> Result<WritePlan, String> {
    let (path, before, after) = match &client.kind {
        Kind::Command => {
            return Err(crate::i18n::tf(
                "{} is set up with a command",
                &[&client.name],
            ));
        }
        Kind::JsonMcpServers(p) => json_plan(
            p,
            "mcpServers",
            json!({"command": exe.display().to_string(), "args": ["mcp"]}),
        )?,
        Kind::VsCodeMcp(p) => json_plan(
            p,
            "servers",
            json!({"type": "stdio", "command": exe.display().to_string(), "args": ["mcp"]}),
        )?,
        Kind::CodexToml(p) => {
            let before = std::fs::read_to_string(p).unwrap_or_default();
            let mut t: toml::Table = if before.trim().is_empty() {
                toml::Table::new()
            } else {
                before
                    .parse()
                    .map_err(|e| crate::i18n::tf("{} is not valid TOML: {}", &[&p.display(), &e]))?
            };
            let servers = t
                .entry("mcp_servers")
                .or_insert_with(|| toml::Value::Table(toml::Table::new()))
                .as_table_mut()
                .ok_or_else(|| crate::i18n::t("mcp_servers is not a table").to_string())?;
            let mut entry = toml::Table::new();
            entry.insert("command".into(), exe.display().to_string().into());
            entry.insert(
                "args".into(),
                toml::Value::Array(vec![toml::Value::String("mcp".into())]),
            );
            servers.insert("pixtray".into(), toml::Value::Table(entry));
            let after = toml::to_string_pretty(&t).map_err(|e| e.to_string())?;
            (p.clone(), before, after)
        }
    };
    let backup = path.exists().then(|| {
        let ts = pixtray_store::Store::now_ms();
        path.with_extension(format!(
            "{}.bak-{ts}",
            path.extension()
                .map_or("cfg".into(), |e| e.to_string_lossy().into_owned())
        ))
    });
    Ok(WritePlan {
        path,
        before,
        after,
        backup,
    })
}

/// Back up the current file, then write the new content.
pub fn apply(plan: &WritePlan) -> Result<(), String> {
    if let Some(parent) = plan.path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if let Some(b) = &plan.backup {
        std::fs::copy(&plan.path, b).map_err(|e| crate::i18n::tf("backup: {}", &[&e]))?;
    }
    std::fs::write(&plan.path, &plan.after).map_err(|e| e.to_string())
}

/// Minimal line diff for display: `-` removed, `+` added (LCS).
#[allow(clippy::many_single_char_names)]
pub fn diff(before: &str, after: &str) -> String {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = String::new();
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if i < n && (j == m || lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push_str("- ");
            out.push_str(a[i]);
            out.push('\n');
            i += 1;
        } else {
            out.push_str("+ ");
            out.push_str(b[j]);
            out.push('\n');
            j += 1;
        }
    }
    out
}

/// Launch `exe mcp`, run `initialize` + `tools/list`, return the tool
/// count (M11 "Tester" button).
pub fn test_server(exe: &Path) -> Result<usize, String> {
    let mut child = crate::child(exe)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| crate::i18n::tf("cannot start pixtray mcp: {}", &[&e]))?;
    let mut stdin = child.stdin.take().ok_or("stdin")?;
    let stdout = child.stdout.take().ok_or("stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut send = |v: &Value| -> Result<(), String> {
        let mut l = serde_json::to_vec(v).map_err(|e| e.to_string())?;
        l.push(b'\n');
        stdin.write_all(&l).map_err(|e| e.to_string())?;
        stdin.flush().map_err(|e| e.to_string())
    };
    let wait = |id: u64| -> Result<Value, String> {
        loop {
            let line = rx
                .recv_timeout(Duration::from_secs(15))
                .map_err(|_| crate::i18n::t("no answer from pixtray mcp (15 s)").to_string())?;
            let v: Value = serde_json::from_str(&line)
                .map_err(|_| crate::i18n::tf("non-MCP output on stdout: {}", &[&line]))?;
            if v.get("id") == Some(&json!(id)) {
                return Ok(v);
            }
        }
    };
    let result = (|| {
        send(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "pixtray-settings-test", "version": env!("CARGO_PKG_VERSION")}}}),
        )?;
        wait(1)?;
        send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        send(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}))?;
        let r = wait(2)?;
        r["result"]["tools"]
            .as_array()
            .map(Vec::len)
            .ok_or_else(|| crate::i18n::tf("unexpected answer: {}", &[&r]))
    })();
    let _ = child.kill();
    let _ = child.wait();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #46: no Windows paths, and no Claude Desktop, on Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_paths_are_linux_paths() {
        let all = clients(Path::new("/usr/local/bin/pixtray"));
        assert!(all.iter().all(|c| c.id != "claude-desktop"));
        let c = all.iter().find(|c| c.id == "vscode").expect("vscode");
        let Kind::VsCodeMcp(p) = &c.kind else {
            panic!("vscode writes mcp.json");
        };
        let s = p.display().to_string();
        assert!(s.ends_with("Code/User/mcp.json"), "{s}");
        assert!(!s.contains("AppData"), "{s}");
    }

    #[test]
    fn vscode_is_written_as_a_servers_file_not_a_quoted_command() {
        let exe = Path::new("C:/Program Files/PixTray/pixtray.exe");
        let all = clients(exe);
        let c = all.iter().find(|c| c.id == "vscode").expect("vscode");
        assert!(c.command.is_empty(), "no shell-quoted command");
        let dir = tempfile::tempdir().expect("tmp");
        let p = dir.path().join("mcp.json");
        std::fs::write(&p, r#"{"servers":{"other":{"type":"http","url":"x"}}}"#).expect("seed");
        let c = Client {
            kind: Kind::VsCodeMcp(p),
            ..c.clone()
        };
        let v: Value = serde_json::from_str(&plan(&c, exe).expect("plan").after).expect("json");
        assert_eq!(v["servers"]["other"]["url"], "x");
        assert_eq!(v["servers"]["pixtray"]["type"], "stdio");
        assert_eq!(v["servers"]["pixtray"]["args"], json!(["mcp"]));
    }

    #[test]
    fn json_plan_merges_and_keeps_other_servers() {
        let dir = tempfile::tempdir().expect("tmp");
        let p = dir.path().join("mcp.json");
        std::fs::write(
            &p,
            r#"{"mcpServers":{"other":{"command":"x"}},"theme":"dark"}"#,
        )
        .expect("seed");
        let c = Client {
            id: "cursor",
            name: "Cursor",
            command: String::new(),
            kind: Kind::JsonMcpServers(p.clone()),
            doc: "",
        };
        let exe = Path::new("C:/Program Files/PixTray/pixtray.exe");
        let plan = plan(&c, exe).expect("plan");
        let v: Value = serde_json::from_str(&plan.after).expect("json");
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"]["pixtray"]["args"], json!(["mcp"]));
        assert_eq!(v["theme"], "dark");
        assert!(plan.backup.is_some());
        apply(&plan).expect("apply");
        assert!(plan.backup.as_ref().is_some_and(|b| b.exists()));
        assert!(diff(&plan.before, &plan.after).contains("+ "));
    }

    #[test]
    fn codex_toml_plan() {
        let dir = tempfile::tempdir().expect("tmp");
        let p = dir.path().join("config.toml");
        std::fs::write(&p, "model = \"o3\"\n").expect("seed");
        let c = Client {
            id: "codex",
            name: "Codex",
            command: String::new(),
            kind: Kind::CodexToml(p),
            doc: "",
        };
        let plan = plan(&c, Path::new("pixtray.exe")).expect("plan");
        let t: toml::Table = plan.after.parse().expect("toml");
        assert_eq!(t["model"].as_str(), Some("o3"));
        assert_eq!(
            t["mcp_servers"]["pixtray"]["command"].as_str(),
            Some("pixtray.exe")
        );
    }

    #[test]
    fn invalid_existing_file_is_refused_not_overwritten() {
        let dir = tempfile::tempdir().expect("tmp");
        let p = dir.path().join("settings.json");
        std::fs::write(&p, "{ not json").expect("seed");
        let c = Client {
            id: "gemini",
            name: "Gemini",
            command: String::new(),
            kind: Kind::JsonMcpServers(p),
            doc: "",
        };
        assert!(plan(&c, Path::new("x")).is_err());
    }

    #[test]
    fn diff_marks_changes() {
        assert_eq!(diff("a\nb\n", "a\nc\n"), "- b\n+ c\n");
    }
}
