//! The user's capture history: `get_latest`, `get_capture`.

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    // ----- history (M7) ---------------------------------------------------

    pub(super) fn store(&self) -> Result<pixtray_store::Store, ToolError> {
        pixtray_store::Store::open(&self.root).map_err(|e| err("INTERNAL", e.to_string()))
    }

    /// `file`: what the agent may open (see `access::capture_file`);
    /// `None` = no path is handed out.
    pub(super) fn capture_json(
        c: &pixtray_store::Capture,
        red: &Redactor,
        file: Option<&Path>,
    ) -> Value {
        json!({
            "capture_id": c.id,
            "created_at": c.created_at,
            "kind": c.kind.as_str(),
            "path": file.map(|f| f.display().to_string()),
            "w": c.w,
            "h": c.h,
            "scale": c.scale,
            "window_title": c.window_title.as_deref().map(|t| red.redact_text(t).0),
            "window_process": c.window_process,
            "source": c.source.as_str(),
        })
    }

    pub(super) fn capture_allowed(
        client: &str,
        policy: &WindowPolicy,
        c: &pixtray_store::Capture,
    ) -> bool {
        access::capture_visible(client, policy, c)
    }

    pub(super) fn get_latest(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let n = args
            .get("n")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .clamp(1, 20) as usize;
        let kind = args.get("kind").and_then(Value::as_str);
        let source = args.get("source").and_then(Value::as_str).unwrap_or("any");
        let include = args
            .get("include_images")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1024)
            .clamp(64, 4096) as u32;
        if kind == Some("bundle") {
            return self.bundle_list(cfg, &json!({ "limit": n }));
        }
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let store = self.store()?;
        let rows = store
            .list_captures(u32::try_from(n * 10).unwrap_or(200))
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        let mut items = Vec::new();
        let mut images = Vec::new();
        let mut links = Vec::new();
        for c in rows {
            if kind.is_some_and(|k| k != c.kind.as_str()) {
                continue;
            }
            let src = c.source.as_str();
            let ok_src = match source {
                "user" => src == "user",
                "agent" => src.starts_with("agent:"),
                _ => true,
            };
            if !ok_src || !Self::capture_allowed(client, &policy, &c) || !c.path.exists() {
                continue;
            }
            if include && c.kind == pixtray_store::CaptureKind::Image {
                let (img, rcount) = self.load_masked(&c.path, cfg, &red)?;
                tr.redactions += rcount;
                let (_, _, data, mime) = agent_copy(&img, max, "webp", 80, None)?;
                tr.bytes += data.len() as u64;
                images.push(json!({"data": data, "mime": mime}));
            }
            let file = access::capture_file(&self.root, &c, cfg, &red)?;
            if let Some(f) = &file {
                links.push(link(f, mime_for(f)));
            }
            items.push(Self::capture_json(&c, &red, file.as_deref()));
            if items.len() >= n {
                break;
            }
        }
        let count = items.len();
        Ok(answer(
            format!("{count} capture(s)"),
            json!({ "items": items }),
            images,
            links,
        ))
    }

    /// Decode a capture from disk and apply S3 masking for agents.
    pub(super) fn load_masked(
        &self,
        path: &Path,
        cfg: &Config,
        red: &Redactor,
    ) -> Result<(Image, u32), ToolError> {
        access::load_masked(&self.root, path, cfg, red)
    }

    pub(super) fn get_capture(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let id = args
            .get("capture_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "capture_id is required"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let c = self
            .store()?
            .get_capture(id)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let include = args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1568)
            .clamp(64, 8192) as u32;
        let mut images = Vec::new();
        if include {
            let (img, rcount) = self.load_masked(&c.path, cfg, &red)?;
            tr.redactions = rcount;
            let (_, _, data, mime) = agent_copy(&img, max, "webp", 80, None)?;
            tr.bytes = data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
        }
        tr.target = Some(format!("capture {id}"));
        let file = access::capture_file(&self.root, &c, cfg, &red)?;
        Ok(answer(
            format!("capture {id}"),
            Self::capture_json(&c, &red, file.as_deref()),
            images,
            file.iter().map(|f| link(f, mime_for(f))).collect(),
        ))
    }
}
