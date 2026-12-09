//! MCP resources (M8) and `get_watch_latest` (M13).

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    /// M8: `resources/list`: the recent captures and the bundles.
    pub(super) fn resources_list(&self, client: &str, cfg: &Config, tr: &mut Trace) -> ToolResult {
        let mut out = vec![json!({
            "uri": "pixtray://history/recent",
            "name": "Recent captures",
            "description": "The 20 latest captures (metadata). Subscribe to hear about new ones.",
            "mime": "application/json",
        })];
        let latest = self.get_latest(client, cfg, &json!({"n": 20}), tr)?;
        for it in latest["structured"]["items"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(id) = it.get("capture_id").and_then(Value::as_str) {
                let name = it
                    .get("path")
                    .and_then(Value::as_str)
                    .and_then(|p| Path::new(p).file_name())
                    .map_or_else(|| id.to_string(), |n| n.to_string_lossy().into_owned());
                let path = it.get("path").and_then(Value::as_str).unwrap_or("");
                // `resources/read` returns a masked webp copy (the first
                // frame for a video), so that is what is announced.
                let video = is_video(Path::new(path));
                out.push(json!({
                    "uri": format!("pixtray://captures/{id}"),
                    "name": if video { format!("{name} (first frame)") } else { name },
                    "mime": "image/webp",
                }));
            }
        }
        let bundles = self.bundle_list(cfg, &json!({"limit": 20}))?;
        for b in bundles["structured"]["bundles"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(id) = b.get("bundle_id").and_then(Value::as_str) {
                out.push(json!({
                    "uri": format!("pixtray://bundles/{id}"),
                    "name": b.get("name").and_then(Value::as_str).unwrap_or(id),
                    "mime": "application/json",
                }));
            }
        }
        tr.target = Some("resources/list".into());
        Ok(json!({"resources": out}))
    }

    /// M8: `resources/read` for the `pixtray://` URIs.
    pub(super) fn resource_read(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let uri = args
            .get("uri")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "uri is required"))?;
        let text = |v: &Value| json!({"contents": [{"uri": uri, "mime": "application/json", "text": v.to_string()}]});
        let rest = uri
            .strip_prefix("pixtray://")
            .ok_or_else(|| err("NOT_FOUND", "unknown resource"))?;
        let parts: Vec<&str> = rest.split('/').collect();
        tr.target = Some(format!("resource {uri}"));
        match parts.as_slice() {
            ["history", "recent"] => {
                let v = self.get_latest(client, cfg, &json!({"n": 20}), tr)?;
                Ok(text(&v["structured"]))
            }
            ["captures", id, "meta"] => {
                let v = self.get_capture(
                    client,
                    cfg,
                    &json!({"capture_id": id, "include_image": false}),
                    tr,
                )?;
                Ok(text(&v["structured"]))
            }
            ["captures", id] => {
                let v = self.get_capture(
                    client,
                    cfg,
                    &json!({"capture_id": id, "include_image": true}),
                    tr,
                )?;
                let img = &v["images"][0];
                Ok(json!({"contents": [{
                    "uri": uri,
                    "mime": img["mime"].as_str().unwrap_or("image/webp"),
                    "blob": img["data"].as_str().unwrap_or(""),
                }]}))
            }
            ["bundles", id, "manifest"] => {
                // The filtered manifest, never the raw file (SEC-09).
                let (view, _) = self.bundle_view_of(client, cfg, id)?;
                let m = serde_json::to_string_pretty(&view.manifest)
                    .map_err(|e| err("INTERNAL", e.to_string()))?;
                Ok(json!({"contents": [{"uri": uri, "mime": "application/json", "text": m}]}))
            }
            ["bundles", id] => {
                let v = self.bundle_get(client, cfg, &json!({"bundle_id": id}), tr)?;
                Ok(text(&v["structured"]))
            }
            _ => Err(err("NOT_FOUND", format!("unknown resource {uri}"))),
        }
    }

    /// M8: id of the newest capture, by the user or an agent: what
    /// `pixtray://history/recent` lists, so a subscriber hears about every
    /// change to it (issue #24). Subscriptions poll this cheaply; nothing
    /// about the capture is returned.
    pub fn latest_capture(&self) -> Option<String> {
        if !self.cfg.get().mcp.enabled {
            return None;
        }
        self.store()
            .ok()?
            .list_captures(1)
            .ok()?
            .into_iter()
            .next()
            .map(|c| c.id)
    }
}

impl Agents {
    /// M13: the newest capture of a `pixtray watch`, or the list of watches.
    pub(super) fn get_watch_latest(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let watches = crate::script::list_watches(&self.root);
        let now = pixtray_store::Store::now_ms();
        let summary = |w: &crate::script::WatchState| {
            json!({
                "watch_id": w.watch_id,
                "window": w.window,
                "trigger": w.trigger,
                "count": w.count,
                "latest_ms": w.latest_ms,
                "bundle_id": w.bundle_dir.file_name().map(|n| n.to_string_lossy().into_owned()),
                "running": now - w.updated_ms < 24 * 3600 * 1000 && pid_alive(w.pid),
            })
        };
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let hidden = |w: &crate::script::WatchState| {
            let info = pixtray_security::WinInfo {
                hwnd: 0,
                process: w.process.clone(),
                title: w.title.clone(),
                bounds: (0, 0, 0, 0),
                excluded_from_capture: false,
            };
            !w.process.is_empty() && policy.blocks(Some(client), &info)
        };
        let Some(id) = args.get("watch_id").and_then(Value::as_str) else {
            // Watches of hidden apps are not even listed (SEC-09).
            let list: Vec<Value> = watches.iter().filter(|w| !hidden(w)).map(summary).collect();
            return Ok(answer(
                format!(
                    "{} watch(es); start one with `pixtray watch --window <app> --on-file-change <dist>`",
                    list.len()
                ),
                json!({"watches": list}),
                vec![],
                vec![],
            ));
        };
        let w = watches.iter().find(|w| w.watch_id == id).ok_or_else(|| {
            err(
                "NOT_FOUND",
                format!("no watch {id}; call get_watch_latest without watch_id"),
            )
        })?;
        if hidden(w) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this watch captures a window hidden from agents",
            ));
        }
        let path = w
            .latest
            .clone()
            .ok_or_else(|| err("NOT_FOUND", "this watch has no capture yet"))?;
        let mut images = Vec::new();
        if args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            let max = args
                .get("max_size")
                .and_then(Value::as_u64)
                .unwrap_or(1568)
                .clamp(64, 8192) as u32;
            let (img, n) = self.load_masked(&path, cfg, &red)?;
            tr.redactions = n;
            let (_, _, data, mime) = agent_copy(&img, max, "webp", 80, None)?;
            tr.bytes = data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
        }
        tr.target = Some(format!("watch {id}"));
        // A masked copy, not the watch's own file (SEC-01).
        let file = if cfg.security.redact.enabled {
            access::masked_file(
                &self.root,
                &path,
                &format!("{id}-{}", w.latest_ms),
                cfg,
                &red,
            )?
        } else {
            path.clone()
        };
        let mut sc = summary(w);
        sc["path"] = json!(file.display().to_string());
        sc["title"] = json!(red.redact_text(&w.title).0);
        Ok(answer(
            format!(
                "latest capture of {id} (#{}, {} s ago)",
                w.count,
                (now - w.latest_ms) / 1000
            ),
            sc,
            images,
            vec![link(&file, mime_for(&file))],
        ))
    }
}
