//! L1: the MCP tool reference (`docs/reference/mcp-tools.md`), generated
//! from the same tool definitions the server sends, with one example call
//! per tool. A test keeps the committed file in sync, so the docs cannot
//! drift from the contract.

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::tools::{self, ToolDef};

/// One example `arguments` object per tool (every tool must have one).
#[must_use]
pub fn example(name: &str) -> Option<Value> {
    Some(match name {
        "list_displays" => json!({}),
        "list_windows" => json!({"filter": "code"}),
        "capture" => json!({"target": {"type": "window", "process": "Code.exe"}, "max_size": 1280}),
        "get_ui_elements" => json!({"process": "explorer.exe", "control_type": "Button"}),
        "focus_window" => json!({"title": "Chrome"}),
        "restore_focus" => json!({"previous_window_id": "0x2A0B14"}),
        "get_latest" => json!({"n": 3, "source": "user"}),
        "get_capture" => json!({"capture_id": "01M920SM61WK77WKCBRCKB675G", "max_size": 1024}),
        "bundle_create" => json!({"title": "Login bug, steps 1-4"}),
        "bundle_add" => {
            json!({"bundle_id": "01M921A3B7X4Q9", "capture_id": "01M920SM61WK77WKCBRCKB675G"})
        }
        "bundle_finalize" => json!({"bundle_id": "01M921A3B7X4Q9"}),
        "bundle_get" => json!({"bundle_id": "active"}),
        "bundle_list" => json!({"limit": 10}),
        "get_annotations" => json!({"capture_id": "01M920SM61WK77WKCBRCKB675G"}),
        "annotate_capture" => json!({
            "capture_id": "01M920SM61WK77WKCBRCKB675G",
            "shapes": [
                {"type": "rect", "rect": {"x": 120, "y": 340, "w": 180, "h": 48}},
                {"type": "step", "at": {"x": 110, "y": 330}, "comment": "This button does nothing"},
                {"type": "blur", "rect": {"x": 20, "y": 20, "w": 300, "h": 30}}
            ]
        }),
        "wait_for_stable" => {
            json!({"target": {"type": "window", "process": "msedge.exe"}, "timeout_ms": 8000, "capture": true})
        }
        "diff_captures" => {
            json!({"a": "01M920SM61WK77WKCBRCKB675G", "b": "01M920TG6N8V58M7N4M6TPN8R5"})
        }
        "get_watch_latest" => json!({"watch_id": "watch-myapp"}),
        "ocr" => json!({"target": {"type": "focused_window"}, "lang": "auto"}),
        "start_recording" => {
            json!({"target": {"type": "region", "x": 300, "y": 200, "w": 800, "h": 500}, "format": "gif", "max_duration_s": 15})
        }
        "stop_recording" => json!({"recording_id": "01M920F9FQMQGBH3C4GYE3JGZ0"}),
        "extract_frames" => {
            json!({"capture_id": "01M920FM0G0N0RD626EYZGVZFY", "mode": "scene", "max_frames": 6})
        }
        "report_bug" => json!({
            "title": "capture returns a black image of the second screen",
            "what_happened": "capture with target screen DISPLAY2 returned an all-black image; DISPLAY1 works.",
            "tool": "capture",
            "error": "none, but the image is black",
            "agent": "Claude Code",
            "model": "claude-opus-5-5"
        }),
        _ => return None,
    })
}

fn type_of(p: &Value) -> String {
    if let Some(t) = p.get("type") {
        return match t {
            Value::String(s) => s.clone(),
            Value::Array(a) => a
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" | "),
            _ => "any".into(),
        };
    }
    if p.get("oneOf").is_some() {
        return "object (see shapes)".into();
    }
    "any".into()
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn details(p: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(d) = p.get("description").and_then(Value::as_str) {
        parts.push(d.to_string());
    }
    if let Some(e) = p.get("enum").and_then(Value::as_array) {
        let v: Vec<String> = e
            .iter()
            .map(|x| format!("`{}`", x.as_str().unwrap_or("?")))
            .collect();
        parts.push(format!("One of {}.", v.join(", ")));
    }
    match (p.get("minimum"), p.get("maximum")) {
        (Some(a), Some(b)) => parts.push(format!("{a} to {b}.")),
        (Some(a), None) => parts.push(format!("At least {a}.")),
        _ => {}
    }
    if let Some(one) = p.get("oneOf").and_then(Value::as_array) {
        let kinds: Vec<String> = one
            .iter()
            .filter_map(|o| o.pointer("/properties/type/const").and_then(Value::as_str))
            .map(|k| format!("`{k}`"))
            .collect();
        if !kinds.is_empty() {
            parts.push(format!("`type`: {}.", kinds.join(", ")));
        }
    }
    cell(&parts.join(" "))
}

fn tool_section(out: &mut String, t: &ToolDef) {
    let _ = writeln!(out, "## `{}`\n", t.name);
    let _ = writeln!(
        out,
        "**{}**{}\n",
        t.title,
        if t.read_only { " · read-only" } else { "" }
    );
    let _ = writeln!(out, "{}\n", t.description);
    let props = t.input.get("properties").and_then(Value::as_object);
    let required: Vec<&str> = t
        .input
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    match props {
        Some(p) if !p.is_empty() => {
            let _ = writeln!(
                out,
                "| Argument | Type | Default | Details |\n|---|---|---|---|"
            );
            for (k, v) in p {
                let name = if required.contains(&k.as_str()) {
                    format!("`{k}` (required)")
                } else {
                    format!("`{k}`")
                };
                let def = v
                    .get("default")
                    .map_or_else(String::new, |d| format!("`{d}`"));
                let _ = writeln!(out, "| {name} | {} | {def} | {} |", type_of(v), details(v));
            }
            out.push('\n');
        }
        _ => out.push_str("No arguments.\n\n"),
    }
    if let Some(ex) = example(t.name) {
        let call = json!({"name": t.name, "arguments": ex});
        let _ = writeln!(
            out,
            "Example `tools/call` params:\n\n```json\n{}\n```\n",
            serde_json::to_string_pretty(&call).unwrap_or_default()
        );
    }
    if let Some(o) = &t.output
        && let Some(p) = o.get("properties").and_then(Value::as_object)
    {
        let keys: Vec<String> = p.keys().map(|k| format!("`{k}`")).collect();
        let _ = writeln!(out, "`structuredContent`: {}.\n", keys.join(", "));
    }
}

/// The whole reference page.
#[must_use]
pub fn reference_markdown() -> String {
    let tools = tools::all();
    let mut out = String::new();
    out.push_str(
        "# PixTray MCP tool reference\n\n\
         <!-- Generated from crates/pixtray-mcp/src/tools.rs by crates/pixtray-mcp/src/docs.rs. \
         Do not edit by hand: run `PIXTRAY_UPDATE_SNAPSHOTS=1 cargo test -p pixtray-mcp --test reference_doc`. -->\n\n",
    );
    let _ = writeln!(
        out,
        "{} tools, served by `pixtray mcp` (stdio). Agents are **off by default**: \
         until the user turns them on, every call answers `MCP_DISABLED`. \
         PixTray sees, it never clicks or types. Set up a client: [docs/clients](../clients/README.md).\n",
        tools.len()
    );
    out.push_str("## Server instructions\n\nSent to the client at `initialize`:\n\n```text\n");
    out.push_str(tools::INSTRUCTIONS);
    out.push_str("\n```\n\n## Tools\n\n");
    for t in &tools {
        let _ = writeln!(out, "- [`{}`](#{}): {}", t.name, t.name, t.title);
    }
    out.push('\n');
    for t in &tools {
        tool_section(&mut out, t);
    }
    out.push_str(
        "## Resources\n\n`pixtray://history/recent` (the 20 latest captures, JSON) can be \
         subscribed to: the server sends `notifications/resources/updated` within 2 s of any \
         new capture (by the user or an agent). `resources/list` also lists the recent captures and bundles. Templates:\n\n",
    );
    for t in crate::server::resource_templates() {
        let _ = writeln!(
            out,
            "- `{}`: {}",
            t.uri_template,
            t.description.as_deref().unwrap_or("")
        );
    }
    out.push_str(
        "\nReads go through the same policy, masking and audit as the tools.\n\n## Prompts\n\n",
    );
    for p in crate::server::prompts() {
        let args: Vec<String> = p
            .arguments
            .iter()
            .flatten()
            .map(|a| format!("`{}`", a.name))
            .collect();
        let _ = writeln!(
            out,
            "- `{}` (arguments: {}): {}",
            p.name,
            if args.is_empty() {
                "none".to_string()
            } else {
                args.join(", ")
            },
            p.description.as_deref().unwrap_or("")
        );
    }
    out.push('\n');
    out.push_str(
        "## Linux\n\n\
         `pixtray mcp` also runs on Linux (x86_64). The tray, the gallery, Studio and the \
         capture overlay stay Windows-only.\n\n\
         | Tool | Linux |\n\
         |---|---|\n\
         | `list_displays` | X11 monitors |\n\
         | `list_windows` | X11 top-level windows (`WM_CLASS` as the process name, `z` 0 = topmost). Needs an EWMH window manager (any desktop session; a bare X server has none). Hidden by the same deny list as Windows, matched with or without `.exe` |\n\
         | `capture` `screen`, `region`, `window`, `focused_window` | PNG. Needs `DISPLAY` (X11). On a Wayland session only `window` captures of X11 (XWayland) apps work: `screen` and `region` are refused, because native Wayland windows cannot be listed and so cannot be hidden |\n\
         | `capture` `element`, `get_ui_elements` | `UNSUPPORTED_ON_PLATFORM` (no UI Automation) |\n\
         | `ocr` | `UNSUPPORTED_ON_PLATFORM` (no Windows OCR) |\n\
         | `focus_window`, `restore_focus` | `UNSUPPORTED_ON_PLATFORM` (PixTray never raises a window on Linux) |\n\
         | `start_recording`, `stop_recording` | `UNSUPPORTED_ON_PLATFORM` |\n\
         | `extract_frames` | GIF captures from the history only (recorded on Windows; Linux cannot record). MP4 needs Windows |\n\
         | history, bundles, annotations, `report_bug`, `wait_for_stable`, `diff_captures` | same rules as Windows, on files and on X11 captures |\n\n\
         Security stays fail closed. OCR redaction and password-field masking default to on, and Linux cannot run either check, so a capture is `REDACTION_FAILED` and nothing is shared until the user sets `security.redact.ocr` and `security.redact.password_fields` to false. The window deny list, title masking, quotas, the audit log and the first-contact prompt still apply. The prompt is `zenity` when it is installed, or `pixtray consent allow`, `pixtray consent always` or `pixtray consent deny`. No answer in 45 s is a refusal. IPC is a Unix socket, mode 0600, under `$XDG_RUNTIME_DIR`.\n\n",
    );
    out.push_str(
        "## Errors\n\nA failed call returns `isError: true` with a code: \
         `MCP_DISABLED`, `USER_DECLINED`, `CONSENT_TIMEOUT` (nobody answered the permission prompt in 45 s), `DENIED_BY_POLICY`, `RATE_LIMITED`, `NOT_FOUND`, \
         `INVALID_ARGUMENT`, `WINDOW_MINIMIZED`, `OFFSCREEN`, `SIZE_MISMATCH`, `BUSY`, `TIMEOUT`, \
         `OCR_LANGUAGE_MISSING`, `CAPTURE_FAILED`, `REDACTION_FAILED` (secrets could not be checked, so nothing \
         was shared), `BUNDLE_SEALED`, `DENIED` (Windows refused a \
         focus change), `UNSUPPORTED_ON_PLATFORM`, `INTERNAL`. \
         Policy refusals are the user's choice: do not work around them. \
         An `INTERNAL` or `CAPTURE_FAILED` that looks like a PixTray bug: offer `report_bug`.\n",
    );
    out
}
