//! Agent audit journal (S4): one JSON object per line in
//! `audit/agents-YYYY-MM-DD.jsonl`. Parameters are logged without data
//! (no pixels, no base64, no OCR text).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One audited agent call.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AuditEntry {
    /// Unix ms.
    pub ts: i64,
    /// MCP client name (`claude-code`, `codex`, ...).
    pub client: String,
    /// Client version from `initialize`.
    #[serde(default)]
    pub client_version: String,
    /// Helper process id on our side of the pipe.
    #[serde(default)]
    pub pid: Option<u32>,
    /// Tool name.
    pub tool: String,
    /// Sanitised parameters (no payloads).
    pub params: serde_json::Value,
    /// What the target resolved to (window title redacted, display id...).
    #[serde(default)]
    pub target_resolved: Option<String>,
    /// `ok` or an error code.
    pub result: String,
    /// Bytes returned to the agent.
    #[serde(default)]
    pub bytes: u64,
    /// Regions masked before the agent saw the image.
    #[serde(default)]
    pub redactions_count: u32,
}

/// Append-only journal, safe to share between threads.
#[derive(Debug)]
pub struct AuditLog {
    dir: PathBuf,
    lock: Mutex<()>,
}

/// Keys whose values are payloads and never logged.
const DROP_KEYS: &[&str] = &["image", "data", "png", "bytes", "text", "content"];

/// Strip payload-like fields and long strings from tool parameters.
pub fn sanitize(params: &serde_json::Value) -> serde_json::Value {
    match params {
        serde_json::Value::Object(m) => serde_json::Value::Object(
            m.iter()
                .filter(|(k, _)| !DROP_KEYS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), sanitize(v)))
                .collect(),
        ),
        serde_json::Value::Array(a) => {
            serde_json::Value::Array(a.iter().take(20).map(sanitize).collect())
        }
        serde_json::Value::String(s) if s.len() > 200 => {
            serde_json::Value::String(format!("<{} chars>", s.len()))
        }
        other => other.clone(),
    }
}

impl AuditLog {
    /// Journal under `dir` (created on first write).
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            lock: Mutex::new(()),
        }
    }

    fn file_for(&self, ts_ms: i64) -> PathBuf {
        let days = ts_ms.div_euclid(86_400_000);
        let (y, m, d) = civil_from_days(days);
        self.dir.join(format!("agents-{y:04}-{m:02}-{d:02}.jsonl"))
    }

    /// Append one entry.
    pub fn append(&self, entry: &AuditEntry) -> std::io::Result<()> {
        let _g = self
            .lock
            .lock()
            .map_err(|_| std::io::Error::other("audit lock poisoned"))?;
        std::fs::create_dir_all(&self.dir)?;
        let mut line = serde_json::to_vec(entry).map_err(std::io::Error::other)?;
        line.push(b'\n');
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.file_for(entry.ts))?
            .write_all(&line)
    }

    /// Most recent `limit` entries across journal files (Settings view).
    pub fn recent(&self, limit: usize) -> Vec<AuditEntry> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("agents-"))
            })
            .collect();
        files.sort();
        let mut out = Vec::new();
        for f in files.iter().rev() {
            let Ok(s) = std::fs::read_to_string(f) else {
                continue;
            };
            let mut day: Vec<AuditEntry> = s
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect();
            day.reverse();
            out.extend(day);
            if out.len() >= limit {
                break;
            }
        }
        out.truncate(limit);
        out
    }
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian
/// (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_414), (2025, 11, 22));
    }

    #[test]
    fn append_and_read_back_without_payloads() {
        let dir = tempfile::tempdir().expect("tmp");
        let log = AuditLog::new(dir.path());
        for i in 0..3 {
            log.append(&AuditEntry {
                ts: 1_763_800_000_000 + i,
                client: "claude-code".into(),
                tool: "capture".into(),
                params: sanitize(&serde_json::json!({
                    "target": {"type": "screen"},
                    "image": "AAAA",
                    "label": "x".repeat(500),
                })),
                result: "ok".into(),
                ..AuditEntry::default()
            })
            .expect("append");
        }
        let recent = log.recent(2);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].ts, 1_763_800_000_002);
        assert!(recent[0].params.get("image").is_none());
        assert_eq!(recent[0].params["label"], "<500 chars>");
    }
}
