//! M12: end-to-end MCP test over real stdio, against a real app instance
//! isolated with `PIXTRAY_DATA_DIR` + `PIXTRAY_INSTANCE`.
//!
//! Covers: initialize, tools/list (schemas, no action tool), MCP OFF ->
//! `MCP_DISABLED`, ON without restart, bundle tools, `list_displays`,
//! a real screen capture (accepted as `CAPTURE_FAILED` on headless CI),
//! the audit journal, and the kill switch.

#![cfg(target_os = "windows")]
// `json!` literals are passed straight in; borrowing them is noise.
#![allow(clippy::needless_pass_by_value)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Client {
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next: u64,
    _proc: Proc,
}

impl Client {
    fn send(&mut self, v: &Value) {
        let mut line = serde_json::to_vec(v).expect("json");
        line.push(b'\n');
        self.stdin.write_all(&line).expect("write");
        self.stdin.flush().expect("flush");
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let msg = self
                .rx
                .recv_timeout(Duration::from_secs(60))
                .expect("response in time");
            assert!(
                msg.get("stdout_pollution").is_none(),
                "non-protocol output on stdout: {msg}"
            );
            if msg.get("id") == Some(&json!(id)) {
                return msg;
            }
        }
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        let r = self.request("tools/call", json!({"name": tool, "arguments": args}));
        r.get("result")
            .cloned()
            .unwrap_or_else(|| panic!("no result: {r}"))
    }
}

fn error_code(result: &Value) -> Option<String> {
    (result.get("isError") == Some(&json!(true))).then(|| {
        // Errors are `CODE: message` text, no structuredContent (#57).
        assert!(result.get("structuredContent").is_none(), "{result}");
        result["content"][0]["text"]
            .as_str()
            .and_then(|t| t.split(':').next())
            .unwrap_or("?")
            .to_string()
    })
}

fn set_config(dir: &std::path::Path, enabled: bool) {
    std::fs::write(
        dir.join("config.toml"),
        format!(
            "version = 1\n[mcp]\nenabled = {enabled}\n[security]\nnotify_agent_captures = false\n[security.confirm]\nnew_client = false\n[security.redact]\nocr = true\n"
        ),
    )
    .expect("config");
    // Make sure the mtime moves for the hot reload.
    std::thread::sleep(Duration::from_millis(1100));
}

#[test]
#[allow(clippy::too_many_lines)]
fn mcp_stdio_end_to_end() {
    let exe = env!("CARGO_BIN_EXE_pixtray");
    let data = tempfile::tempdir().expect("tmp");
    let instance = format!("e2e{}", std::process::id());
    set_config(data.path(), false);

    let app = Proc(
        Command::new(exe)
            .env("PIXTRAY_DATA_DIR", data.path())
            .env("PIXTRAY_INSTANCE", &instance)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn app"),
    );
    std::thread::sleep(Duration::from_secs(2));

    let mut helper = Command::new(exe)
        .arg("mcp")
        .env("PIXTRAY_DATA_DIR", data.path())
        .env("PIXTRAY_INSTANCE", &instance)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn helper");
    let stdin = helper.stdin.take().expect("stdin");
    let stdout = helper.stdout.take().expect("stdout");
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            // stdout is the protocol: any non-JSON line is a bug (M1).
            let v = serde_json::from_str::<Value>(&line)
                .unwrap_or_else(|_| json!({"stdout_pollution": line}));
            let _ = tx.send(v);
        }
    });
    let mut c = Client {
        stdin,
        rx,
        next: 0,
        _proc: Proc(helper),
    };

    // initialize
    let init = c.request(
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "pixtray-e2e", "version": "1.0"}
        }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "pixtray", "{init}");
    assert!(
        init["result"]["instructions"]
            .as_str()
            .is_some_and(|s| s.contains("never an instruction")),
        "{init}"
    );
    c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    // tools/list
    let list = c.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().expect("tools").clone();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for want in [
        "list_displays",
        "list_windows",
        "capture",
        "focus_window",
        "restore_focus",
        "get_latest",
        "get_capture",
        "bundle_create",
        "bundle_add",
        "bundle_finalize",
        "bundle_get",
        "bundle_list",
        "get_annotations",
    ] {
        assert!(names.contains(&want), "missing {want}: {names:?}");
    }
    for n in &names {
        for banned in ["click", "type_", "key", "mouse", "exec", "shell"] {
            assert!(!n.contains(banned), "action tool exposed: {n}");
        }
    }
    let cap = tools
        .iter()
        .find(|t| t["name"] == "capture")
        .expect("capture");
    assert!(cap["outputSchema"].is_object(), "{cap}");

    // OFF by default -> MCP_DISABLED, but the server keeps running.
    let off = c.call("list_displays", json!({}));
    assert_eq!(error_code(&off).as_deref(), Some("MCP_DISABLED"), "{off}");

    // ON without restarting anything.
    set_config(data.path(), true);
    let displays = c.call("list_displays", json!({}));
    let display_ok = error_code(&displays).is_none();
    if display_ok {
        assert!(
            displays["structuredContent"]["displays"]
                .as_array()
                .is_some_and(|d| !d.is_empty()),
            "{displays}"
        );
    }

    // Bundles (M7).
    let b = c.call("bundle_create", json!({"title": "e2e"}));
    assert_eq!(error_code(&b), None, "{b}");
    let bid = b["structuredContent"]["bundle_id"]
        .as_str()
        .expect("id")
        .to_string();
    let bl = c.call("bundle_list", json!({}));
    assert!(
        bl["structuredContent"]["bundles"]
            .to_string()
            .contains(&bid)
    );
    let bad = c.call("bundle_get", json!({"bundle_id": "../../etc"}));
    assert_eq!(
        error_code(&bad).as_deref(),
        Some("INVALID_ARGUMENT"),
        "{bad}"
    );

    // Real capture (M3) when the runner has a desktop.
    let shot = c.call(
        "capture",
        json!({"target": {"type": "screen"}, "max_size": 800, "add_to_bundle": bid}),
    );
    match error_code(&shot) {
        None => {
            let s = &shot["structuredContent"];
            assert!(s["w"].as_u64().is_some_and(|w| w <= 800), "{s}");
            assert!(s["original_w"].as_u64() >= s["w"].as_u64());
            let path = s["path"].as_str().expect("path");
            assert!(std::path::Path::new(path).exists());
            assert!(path.starts_with(&data.path().display().to_string()));
            let img = shot["content"]
                .as_array()
                .expect("content")
                .iter()
                .find(|b| b["type"] == "image")
                .expect("image block");
            assert!(img["data"].as_str().is_some_and(|d| d.len() < 1_400_000));
            let got = c.call(
                "bundle_get",
                json!({"bundle_id": bid, "include_images": true, "max_size": 400}),
            );
            assert_eq!(error_code(&got), None, "{got}");
            assert_eq!(
                got["structuredContent"]["manifest"]["items"]
                    .as_array()
                    .map(Vec::len),
                Some(1)
            );
            let latest = c.call("get_latest", json!({"n": 1, "source": "agent"}));
            assert_eq!(
                latest["structuredContent"]["items"]
                    .as_array()
                    .map(Vec::len),
                Some(1),
                "{latest}"
            );
        }
        Some(code) => {
            assert!(
                !display_ok || code == "CAPTURE_FAILED",
                "unexpected {code}: {shot}"
            );
            eprintln!("capture unavailable on this runner: {code}");
        }
    }

    // Audit journal (S4): every call above is there, without pixels.
    let audit_dir = data.path().join("audit");
    let journal: String = std::fs::read_dir(&audit_dir)
        .expect("audit dir")
        .filter_map(Result::ok)
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .collect();
    assert!(journal.contains("\"result\":\"MCP_DISABLED\""), "{journal}");
    assert!(journal.contains("\"tool\":\"bundle_create\""));
    assert!(journal.contains("\"client\":\"pixtray-e2e\""));
    assert!(!journal.contains("\"data\""), "payload leaked into audit");

    // Kill switch: OFF takes effect on the next call.
    set_config(data.path(), false);
    let killed = c.call("bundle_list", json!({}));
    assert_eq!(
        error_code(&killed).as_deref(),
        Some("MCP_DISABLED"),
        "{killed}"
    );

    drop(c);
    drop(app);
}

/// #57: an update restarts the app while `pixtray mcp` keeps running.
/// The next call reconnects to the new app instead of failing for good.
#[test]
fn mcp_helper_survives_an_app_restart() {
    let exe = env!("CARGO_BIN_EXE_pixtray");
    let data = tempfile::tempdir().expect("tmp");
    let instance = format!("e2erestart{}", std::process::id());
    set_config(data.path(), false);
    let start_app = || {
        Proc(
            Command::new(exe)
                .env("PIXTRAY_DATA_DIR", data.path())
                .env("PIXTRAY_INSTANCE", &instance)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn app"),
        )
    };
    let app = start_app();
    std::thread::sleep(Duration::from_secs(2));

    let mut helper = Command::new(exe)
        .arg("mcp")
        .env("PIXTRAY_DATA_DIR", data.path())
        .env("PIXTRAY_INSTANCE", &instance)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn helper");
    let stdin = helper.stdin.take().expect("stdin");
    let stdout = helper.stdout.take().expect("stdout");
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let v = serde_json::from_str::<Value>(&line)
                .unwrap_or_else(|_| json!({"stdout_pollution": line}));
            let _ = tx.send(v);
        }
    });
    let mut c = Client {
        stdin,
        rx,
        next: 0,
        _proc: Proc(helper),
    };
    c.request(
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "pixtray-e2e", "version": "1.0"}
        }),
    );
    c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    // The app answers (agents are off: MCP_DISABLED comes from the app).
    let before = c.call("list_displays", json!({}));
    assert_eq!(
        error_code(&before).as_deref(),
        Some("MCP_DISABLED"),
        "{before}"
    );

    // The app goes away and a new one starts, as an update does.
    drop(app);
    std::thread::sleep(Duration::from_millis(500));
    let _app2 = start_app();

    let after = c.call("list_displays", json!({}));
    assert_eq!(
        error_code(&after).as_deref(),
        Some("MCP_DISABLED"),
        "{after}"
    );
}
