//! Permission prompts on Linux (S4).
//!
//! There is no tray dialog. The app asks with `zenity` when it is installed
//! and `DISPLAY` is set, and always accepts an answer from another process:
//! `pixtray consent allow`, `pixtray consent always` or `pixtray consent deny`
//! (IPC `consent.reply`, same user only: the socket is mode 0600).
//! No answer within 45 s is a refusal. Nothing here clicks or types into
//! other windows.

use std::io::Read as _;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long a prompt waits. Same bound as the Windows dialog.
const WAIT: Duration = Duration::from_secs(45);

/// Three-way answer, plus a timeout (treated as a refusal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Allow for this MCP session.
    Once,
    /// Allow and remember for this client.
    Always,
    /// Deny.
    Deny,
    /// Nobody answered in time.
    Timeout,
}

struct Pending {
    title: String,
    text: String,
    allow: String,
    always: String,
    tx: Sender<Answer>,
}

fn slot() -> &'static Mutex<Option<Pending>> {
    static SLOT: OnceLock<Mutex<Option<Pending>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn lock() -> std::sync::MutexGuard<'static, Option<Pending>> {
    slot()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The question currently on screen, or `null`.
#[must_use]
pub fn pending_json() -> Value {
    lock().as_ref().map_or(Value::Null, |p| {
        json!({
            "title": p.title,
            "text": p.text,
            "allow": p.allow,
            "always": p.always,
        })
    })
}

/// Answer the waiting prompt. `allow` / `once`, `always`, or `deny`.
pub fn reply(choice: &str) -> Result<(), String> {
    let answer = match choice {
        "allow" | "once" => Answer::Once,
        "always" => Answer::Always,
        "deny" => Answer::Deny,
        _ => {
            return Err("answer must be allow, always or deny".into());
        }
    };
    let pending = lock().take();
    let Some(p) = pending else {
        return Err("no permission prompt is waiting".into());
    };
    p.tx.send(answer)
        .map_err(|_| "the prompt already finished".to_string())
}

/// Ask the user. Blocks up to 45 s. Default is a timeout (fail closed).
pub fn ask(title: &str, text: &str, allow: &str, always: &str) -> Answer {
    let (tx, rx) = mpsc::channel();
    {
        let mut g = lock();
        *g = Some(Pending {
            title: title.to_string(),
            text: text.to_string(),
            allow: allow.to_string(),
            always: always.to_string(),
            tx,
        });
    }
    tracing::warn!(
        "{title}: {text} Answer with `pixtray consent allow`, `pixtray consent always` or `pixtray consent deny` within 45 s."
    );
    eprintln!(
        "pixtray: {title}\n{text}\nAnswer: `pixtray consent allow` | `pixtray consent always` | `pixtray consent deny` (45 s, otherwise refused)"
    );
    let mut zenity = spawn_zenity(title, text, allow, always);
    let deadline = Instant::now() + WAIT;
    let answer = loop {
        if let Ok(a) = rx.try_recv() {
            break a;
        }
        if let Some(child) = zenity.as_mut()
            && let Some(a) = child.try_answer(allow, always)
        {
            break a;
        }
        if Instant::now() >= deadline {
            break Answer::Timeout;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    {
        let mut g = lock();
        *g = None;
    }
    if let Some(mut child) = zenity {
        let _ = child.child.kill();
        let _ = child.child.wait();
    }
    answer
}

struct Zenity {
    child: Child,
}

fn spawn_zenity(title: &str, text: &str, allow: &str, always: &str) -> Option<Zenity> {
    // Unit tests must not open a dialog.
    if cfg!(test) {
        return None;
    }
    if std::env::var_os("DISPLAY").is_none_or(|v| v.is_empty()) {
        return None;
    }
    let child = Command::new("zenity")
        .args([
            "--list",
            "--hide-header",
            "--title",
            title,
            "--text",
            text,
            "--column",
            "choice",
            "--timeout",
            "45",
            allow,
            always,
            "Deny",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    Some(Zenity { child })
}

impl Zenity {
    fn try_answer(&mut self, allow: &str, always: &str) -> Option<Answer> {
        let status = self.child.try_wait().ok()??;
        let mut out = String::new();
        if let Some(mut stdout) = self.child.stdout.take() {
            let _ = stdout.read_to_string(&mut out);
        }
        let line = out.lines().next().unwrap_or("").trim();
        // zenity --timeout exits 5 with no selection.
        if !status.success() && line.is_empty() {
            return Some(Answer::Timeout);
        }
        Some(match line {
            s if s == allow => Answer::Once,
            s if s == always => Answer::Always,
            _ => Answer::Deny,
        })
    }
}

/// `pixtray consent` from a terminal: show or answer the app's prompt.
pub fn run_cli(answer: Option<&str>) -> Result<(), String> {
    let name = pixtray_ipc::endpoint_name();
    let mut stream = pixtray_ipc::connect(&name).map_err(|e| {
        format!("PixTray is not running ({e}). Start `pixtray` in the background first.")
    })?;
    if let Some(answer) = answer {
        let res = pixtray_ipc::call(&mut stream, "consent.reply", json!({ "answer": answer }))
            .map_err(|e| e.to_string())?;
        if let Some(err) = res.error {
            return Err(format!("{}: {}", err.code, err.message));
        }
        println!("answered ({answer})");
        return Ok(());
    }
    let res =
        pixtray_ipc::call(&mut stream, "consent.pending", json!({})).map_err(|e| e.to_string())?;
    if let Some(err) = res.error {
        return Err(format!("{}: {}", err.code, err.message));
    }
    let v = res.result.unwrap_or(Value::Null);
    if v.is_null() {
        println!("no permission prompt is waiting");
        return Ok(());
    }
    let title = v.get("title").and_then(Value::as_str).unwrap_or("PixTray");
    let text = v.get("text").and_then(Value::as_str).unwrap_or("");
    println!("{title}\n{text}");
    println!("pixtray consent allow | always | deny");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn reply_unblocks_a_waiting_prompt() {
        let _guard = one_at_a_time();
        let worker =
            std::thread::spawn(|| ask("PixTray: new agent", "see the screen", "Allow", "Always"));
        let ready = (0..100).any(|_| {
            if pending_json().is_null() {
                std::thread::sleep(Duration::from_millis(10));
                false
            } else {
                true
            }
        });
        assert!(ready, "prompt was not published");
        reply("deny").expect("reply");
        assert_eq!(worker.join().expect("ask thread"), Answer::Deny);
        assert!(pending_json().is_null());
    }

    #[test]
    fn reply_without_a_prompt_fails() {
        let _guard = one_at_a_time();
        assert!(reply("allow").is_err());
    }
}
