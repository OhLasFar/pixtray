//! Agent permission prompt in `PixTray`'s own style (#25): a small
//! `WebView2` window (`web/consent.html`) run as `pixtray consent` in its
//! own process. The app writes the question as JSON on its stdin and reads
//! the answer (`once`, `always`, `deny` or `timeout`) as one JSON line on
//! stdout. A separate process keeps the tray's threads free and gives the
//! prompt its own window and message loop.


use std::cell::Cell;
use std::io::Read as _;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::webhost;

const PAGE: &str = include_str!("web/consent.html");
const CLASS: &str = "PixTrayConsent";

/// The question, as sent by the app.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ask {
    /// Window title.
    pub title: String,
    /// What the agent wants.
    pub text: String,
    /// "Allow for this session" label.
    pub allow: String,
    /// "Always allow" label, with its scope.
    pub always: String,
    /// Seconds before it counts as a refusal.
    pub seconds: u32,
}

thread_local! {
    static ANSWERED: Cell<bool> = const { Cell::new(false) };
}

/// Print the answer, once.
fn print_answer(answer: &str) {
    if !ANSWERED.with(|a| a.replace(true)) {
        println!("{}", json!({ "answer": answer }));
    }
}

fn reply(answer: &str) {
    print_answer(answer);
    webhost::destroy();
}

/// `pixtray consent`: read the question on stdin, show it, print the
/// answer. Closing the window counts as a refusal.
pub fn run() -> Result<(), String> {
    let mut raw = String::new();
    std::io::stdin()
        .read_to_string(&mut raw)
        .map_err(|e| e.to_string())?;
    let ask: Ask = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if !webhost::runtime_available() {
        return Err("WebView2 is not available".into());
    }
    let root = pixtray_store::default_root().map_err(|e| e.to_string())?;
    let init = json!({
        "type": "init",
        "title": ask.title,
        "text": ask.text,
        "allow": ask.allow,
        "always": ask.always,
        "deny": crate::i18n::t("Deny"),
        "footer": crate::i18n::t(
            "Undo “Always” in PixTray > Agents > Permanent permissions; Ctrl+Alt+Shift+K turns every agent off. No answer counts as a refusal."
        ),
        "seconds": ask.seconds,
        "lang": crate::i18n::code(),
        "light": crate::win_ui::light_theme_setting(),
    });
    let hwnd = webhost::open(webhost::Spec {
        class: CLASS,
        title: ask.title.clone(),
        size: (520, 360),
        min: (440, 320),
        maximized: false,
        page: webhost::with_fonts(PAGE),
        mappings: Vec::new(),
        data_dir: root.join("WebView2"),
        on_message: Box::new(move |m| {
            let v: Value = serde_json::from_str(m).unwrap_or(Value::Null);
            match v.get("type").and_then(Value::as_str) {
                Some("ready") => webhost::post(&init),
                Some("answer") => {
                    let a = v.get("answer").and_then(Value::as_str).unwrap_or("deny");
                    let a = if matches!(a, "once" | "always" | "timeout") {
                        a
                    } else {
                        "deny"
                    };
                    reply(a);
                }
                _ => {}
            }
        }),
        on_copydata: Box::new(|_| {}),
        on_app: Box::new(|| {}),
        on_close: Box::new(|| {
            print_answer("deny");
            true
        }),
        on_fail: Box::new(|| std::process::exit(2)),
    })?;
    crate::win_ui::bring_to_front(hwnd);
    webhost::run_loop();
    Ok(())
}
