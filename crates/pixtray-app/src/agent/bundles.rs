//! Bundles (M7): create, add, finalize, get, list, signed links, annotations.

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    // ----- bundles (M7) ---------------------------------------------------

    /// Bundle directory for an agent-supplied id (S5 sandbox: ids are
    /// tokens, never paths). `active` = the user's session.
    pub(super) fn bundle_dir(&self, id: &str) -> Result<PathBuf, ToolError> {
        if id == "active" {
            return pixtray_bundle::active(&self.root)
                .ok_or_else(|| err("NOT_FOUND", "no active bundle session"));
        }
        if !valid_bundle_id(id) {
            return Err(err(
                "INVALID_ARGUMENT",
                "bundle_id is a bundle id (letters and digits, like \"01J...\", or a watch id like \"watch-myapp\") or \"active\"",
            ));
        }
        let dir = pixtray_security::resolve_in_sandbox(&self.root.join("bundles"), id)
            .map_err(|e| err("DENIED_BY_POLICY", e.to_string()))?;
        if !dir.join("manifest.json").exists() {
            return Err(err("NOT_FOUND", "no bundle with this id"));
        }
        Ok(dir)
    }

    pub(super) fn bundle_create(&self, client: &str, args: &Value) -> ToolResult {
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .map(|t| t.chars().take(120).collect::<String>());
        let id = pixtray_store::Store::new_id();
        let mut b = pixtray_bundle::Bundle::create(&self.root, &id, title.as_deref())
            .map_err(|e| err("INTERNAL", e))?;
        b.set_source(&format!("agent:{client}"))
            .map_err(|e| err("INTERNAL", e))?;
        let path = b.dir().display().to_string();
        Ok(answer(
            format!("bundle {id} created at {path}"),
            json!({"bundle_id": id, "path": path}),
            vec![],
            vec![],
        ))
    }

    pub(super) fn bundle_add(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let bid = args
            .get("bundle_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "bundle_id is required"))?;
        let dir = self.bundle_dir(bid)?;
        if let Some(target) = args.get("target") {
            let real_id = pixtray_bundle::Bundle::open(&dir)
                .map_err(|e| err("NOT_FOUND", e))?
                .manifest()
                .id
                .clone();
            let v = self.capture(
                client,
                cfg,
                &json!({"target": target, "include_image": false, "add_to_bundle": real_id}),
                tr,
            )?;
            let b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
            let file = b.manifest().items.last().map(|i| i.file.clone());
            let _ = v;
            return Ok(answer(
                format!("added to bundle {bid}"),
                json!({"bundle_id": real_id, "items": b.manifest().items.len(), "file": file}),
                vec![],
                vec![],
            ));
        }
        let cid = args
            .get("capture_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "give capture_id or target"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let c = self
            .store()?
            .get_capture(cid)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let (img, rcount) = self.load_masked(&c.path, cfg, &red)?;
        tr.redactions = rcount;
        let png = img
            .encode_png()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        let mut b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
        if b.manifest().sealed {
            return Err(err("BUNDLE_SEALED", "this bundle is sealed"));
        }
        let file = b
            .add_encoded(
                &png,
                "png",
                pixtray_bundle::Item {
                    kind: "capture".into(),
                    w: img.w,
                    h: img.h,
                    scale: c.scale.unwrap_or(1.0),
                    window_title: c.window_title.as_deref().map(|t| red.redact_text(t).0),
                    window_process: c.window_process.clone(),
                    captured_ms: c.created_at,
                    ..Default::default()
                },
            )
            .map_err(|e| err("INTERNAL", e))?;
        Ok(answer(
            format!("added {cid} to bundle"),
            json!({"bundle_id": b.manifest().id, "items": b.manifest().items.len(), "file": file}),
            vec![],
            vec![],
        ))
    }

    pub(super) fn bundle_finalize(&self, args: &Value) -> ToolResult {
        let bid = args
            .get("bundle_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "bundle_id is required"))?;
        let dir = self.bundle_dir(bid)?;
        let mut b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
        b.seal().map_err(|e| err("INTERNAL", e))?;
        if pixtray_bundle::active(&self.root).as_deref() == Some(dir.as_path()) {
            let _ = pixtray_bundle::set_active(&self.root, None);
        }
        if let Ok(s) = self.store() {
            let _ = s.insert_bundle(
                b.manifest().name.as_deref(),
                &dir,
                serde_json::to_value(b.manifest()).ok().as_ref(),
                true,
            );
        }
        Ok(answer(
            format!("bundle sealed: {}", dir.display()),
            json!({"bundle_id": b.manifest().id, "path": dir.display().to_string()}),
            vec![],
            vec![],
        ))
    }

    /// The agent's view of a bundle (`access::bundle_view`).
    pub(super) fn bundle_view_of(
        &self,
        client: &str,
        cfg: &Config,
        id: &str,
    ) -> Result<(access::BundleView, String), ToolError> {
        let dir = self.bundle_dir(id)?;
        let b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let view = access::bundle_view(&self.root, &dir, b.manifest(), client, &policy, cfg, &red)?;
        let note = if view.withheld == 0 {
            String::new()
        } else {
            format!(
                " ({} item(s) withheld: hidden from agents or recordings)",
                view.withheld
            )
        };
        Ok((view, note))
    }

    pub(super) fn bundle_get(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let bid = args
            .get("bundle_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "bundle_id is required"))?;
        let (view, note) = self.bundle_view_of(client, cfg, bid)?;
        let include = args
            .get("include_images")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1024)
            .clamp(64, 4096) as u32;
        let red = Self::redactor(cfg)?;
        let m = &view.manifest;
        let manifest = serde_json::to_value(m).unwrap_or(Value::Null);
        let share = self.share_links(cfg, m, args)?;
        let wsl = wsl_path(&view.dir);
        let mut images = Vec::new();
        let mut links = Vec::new();
        // View files are already masked when redaction is on; the plain
        // bundle (redaction off) is shown as is, like before.
        let load = |p: &Path| -> Result<Image, ToolError> {
            access::inside(&self.root, p).and_then(|c| decode_any(&c))
        };
        // B4: one numbered picture of every item instead of N images.
        if args
            .get("contact_sheet")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let mut items = Vec::new();
            for it in &m.items {
                let p = view.file(it);
                links.push(link(&p, mime_for(&p)));
                items.push(pixtray_annotate::sheet::SheetItem {
                    image: load(&p)?,
                    caption: it
                        .window_title
                        .as_deref()
                        .map_or_else(|| it.file.clone(), |t| red.redact_text(t).0)
                        .chars()
                        .take(80)
                        .collect::<String>(),
                });
            }
            let sheets =
                pixtray_annotate::sheet::contact_sheets(&items, pixtray_annotate::sheet::SHEET_MAX)
                    .map_err(|e| err("INTERNAL", e.to_string()))?;
            for s in &sheets {
                let (_, _, data, mime) = agent_copy(s, max.max(1568), "webp", 82, None)?;
                tr.bytes += data.len() as u64;
                images.push(json!({"data": data, "mime": mime}));
            }
            let n = m.items.len();
            tr.target = Some(format!("bundle {} (contact sheet)", m.id));
            return Ok(answer(
                format!(
                    "bundle {} with {n} item(s) as {} contact sheet(s), numbered like the manifest items{note}",
                    m.id,
                    sheets.len()
                ),
                json!({"bundle_id": m.id, "path": view.dir.display().to_string(), "wsl_path": wsl, "manifest": manifest, "share": share, "withheld": view.withheld}),
                images,
                links,
            ));
        }
        let mut budget: usize = 6 * 1024 * 1024;
        for it in &m.items {
            let p = view.file(it);
            links.push(link(&p, mime_for(&p)));
            if include {
                let (_, _, data, mime) = agent_copy(&load(&p)?, max, "webp", 80, None)?;
                if data.len() > budget {
                    break;
                }
                budget -= data.len();
                tr.bytes += data.len() as u64;
                images.push(json!({"data": data, "mime": mime}));
            }
        }
        let n = m.items.len();
        tr.target = Some(format!("bundle {}", m.id));
        Ok(answer(
            format!(
                "bundle {} with {n} item(s) at {}{note}",
                m.id,
                view.dir.display()
            ),
            json!({"bundle_id": m.id, "path": view.dir.display().to_string(), "wsl_path": wsl, "manifest": manifest, "share": share, "withheld": view.withheld}),
            images,
            links,
        ))
    }

    /// B5: signed links to the bundle over the local HTTP server, for an
    /// agent that cannot read this disk (SSH tunnel, remote box).
    pub(super) fn share_links(
        &self,
        cfg: &Config,
        m: &pixtray_bundle::Manifest,
        args: &Value,
    ) -> Result<Option<Value>, ToolError> {
        if !args
            .get("share_link")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(None);
        }
        if !cfg.mcp.http.enabled {
            return Err(err(
                "HTTP_OFF",
                format!(
                    "bundle links need PixTray's local HTTP server: ask the user to {}",
                    where_to_set(
                        "turn it on (PixTray > Agents > HTTP access)",
                        "[mcp.http] enabled = true",
                        Some(self.cfg.path()),
                    )
                ),
            ));
        }
        let key = crate::mcp_http::link_key(&self.cfg).map_err(|e| err("INTERNAL", e))?;
        let minutes = args
            .get("link_minutes")
            .and_then(Value::as_u64)
            .unwrap_or(60)
            .clamp(1, 60);
        let exp = unix_secs() + minutes * 60;
        let t = pixtray_mcp::links::sign(&key, &m.id, exp);
        let port = cfg.mcp.http.port;
        let base = format!("http://127.0.0.1:{port}/b/{}", m.id);
        Ok(Some(json!({
            "manifest_url": format!("{base}?t={t}"),
            "items": m.items.iter().enumerate().map(|(i, it)| json!({
                "n": i + 1,
                "file": it.file,
                "url": format!("{base}/{}?t={t}", i + 1),
            })).collect::<Vec<_>>(),
            "expires_at": exp * 1000,
            "ssh_tunnel": format!("ssh -R {port}:127.0.0.1:{port} <host where the agent runs>"),
            "note": "Images are masked like bundle_get. The links stop working at expires_at or when the user revokes them.",
        })))
    }

    /// B5: IPC `bundle.link_read`, called by the HTTP server for
    /// `/b/<id>[/<n>]?t=...`. The signed token is the credential; the
    /// manifest and images go through the same masking as `bundle_get`.
    pub fn link_read(&self, params: &Value) -> Result<Value, ToolError> {
        let id = params
            .get("bundle_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let file = params
            .get("file")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut tr = Trace {
            target: Some(format!("bundle {id} via link")),
            ..Trace::default()
        };
        let res = self.link_read_inner(&id, file.as_deref(), params, &mut tr);
        let _ = self.audit.append(&AuditEntry {
            ts: pixtray_store::Store::now_ms(),
            client: "bundle-link".into(),
            client_version: String::new(),
            pid: None,
            session: 0,
            tool: "bundle_link".into(),
            params: json!({"bundle_id": id, "item": file}),
            target_resolved: tr.target,
            result: match &res {
                Ok(_) => "ok".into(),
                Err(e) => e.code.to_string(),
            },
            bytes: tr.bytes,
            redactions_count: tr.redactions,
            bypassed_consents: Vec::new(),
        });
        res
    }

    pub(super) fn link_read_inner(
        &self,
        id: &str,
        file: Option<&str>,
        params: &Value,
        tr: &mut Trace,
    ) -> Result<Value, ToolError> {
        let cfg = self.cfg.get();
        if !cfg.mcp.enabled {
            return Err(err("MCP_DISABLED", "agents are off in PixTray"));
        }
        let t = params.get("t").and_then(Value::as_str).unwrap_or("");
        let key = cfg
            .mcp
            .http
            .link_key
            .clone()
            .filter(|k| k.len() >= 32)
            .ok_or_else(|| err("LINK_INVALID", "no link was handed out"))?;
        match pixtray_mcp::links::verify(&key, id, t, unix_secs()) {
            Ok(()) => {}
            Err(pixtray_mcp::links::Refusal::Expired) => {
                return Err(err("LINK_EXPIRED", "this link has expired"));
            }
            Err(pixtray_mcp::links::Refusal::Invalid) => {
                return Err(err("LINK_INVALID", "this link is not valid"));
            }
        }
        if id == "active" {
            return Err(err("INVALID_ARGUMENT", "links name a bundle id"));
        }
        // Rebuilt and re-checked at every read (SEC-02): an app hidden
        // after the link was handed out disappears from it.
        let (view, _) = self.bundle_view_of("bundle-link", &cfg, id)?;
        let Some(n) = file else {
            let mut manifest = serde_json::to_value(&view.manifest).unwrap_or(Value::Null);
            if let Some(items) = manifest.get_mut("items").and_then(Value::as_array_mut) {
                for (i, it) in items.iter_mut().enumerate() {
                    it["url"] = json!(format!("/b/{id}/{}?t={t}", i + 1));
                }
            }
            let text = serde_json::to_string_pretty(&manifest).unwrap_or_default();
            tr.bytes = text.len() as u64;
            return Ok(json!({"mime": "application/json", "text": text}));
        };
        let idx: usize = n
            .parse()
            .ok()
            .filter(|i| (1..=view.manifest.items.len()).contains(i))
            .ok_or_else(|| err("NOT_FOUND", "no such item"))?;
        let path = view.file(&view.manifest.items[idx - 1]);
        let image = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .is_some_and(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp"));
        if !image {
            // Recordings cannot be masked frame by frame here: not shared.
            return Err(err("NOT_FOUND", "only images are shared by link"));
        }
        let img = access::inside(&self.root, &path).and_then(|c| decode_any(&c))?;
        let (_, _, data, mime) = agent_copy(&img, img.w.max(img.h), "png", 100, None)?;
        tr.bytes = data.len() as u64;
        tr.target = Some(format!("bundle {id} item {idx} via link"));
        Ok(json!({"mime": mime, "data": data}))
    }

    pub(super) fn bundle_list(&self, cfg: &Config, args: &Value) -> ToolResult {
        let red = Self::redactor(cfg)?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .clamp(1, 100) as usize;
        let active = pixtray_bundle::active(&self.root);
        let mut rows = Vec::new();
        if let Ok(rd) = std::fs::read_dir(self.root.join("bundles")) {
            for e in rd.filter_map(Result::ok) {
                let dir = e.path();
                if let Ok(b) = pixtray_bundle::Bundle::open(&dir) {
                    let m = b.manifest();
                    rows.push((
                        m.created_ms,
                        json!({
                            "bundle_id": m.id,
                            "name": m.name.as_deref().map(|n| red.redact_text(n).0),
                            "items": m.items.len(),
                            "sealed": m.sealed,
                            "source": m.source,
                            "created_ms": m.created_ms,
                            "active": active.as_deref() == Some(dir.as_path()),
                        }),
                    ));
                }
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        let bundles: Vec<Value> = rows.into_iter().take(limit).map(|r| r.1).collect();
        let n = bundles.len();
        Ok(answer(
            format!("{n} bundle(s)"),
            json!({ "bundles": bundles }),
            vec![],
            vec![],
        ))
    }

    /// Policy and text masking apply as for the images (SEC-09).
    pub(super) fn get_annotations(&self, client: &str, cfg: &Config, args: &Value) -> ToolResult {
        if let Some(bid) = args.get("bundle_id").and_then(Value::as_str) {
            let (view, _) = self.bundle_view_of(client, cfg, bid)?;
            let anns: Vec<Value> = view
                .manifest
                .items
                .iter()
                .flat_map(|it| {
                    it.annotations.iter().map(|a| {
                        let mut v = serde_json::to_value(a).unwrap_or(Value::Null);
                        v["file"] = json!(it.file);
                        v
                    })
                })
                .collect();
            let n = anns.len();
            return Ok(answer(
                format!("{n} annotation(s)"),
                json!({ "annotations": anns }),
                vec![],
                vec![],
            ));
        }
        let cid = args
            .get("capture_id")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "give capture_id or bundle_id"))?;
        let c = self
            .store()?
            .get_capture(cid)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &Self::policy(cfg)?, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let red = Self::redactor(cfg)?;
        // Editor sidecar of the source capture (or of the annotated export).
        let mut candidates = vec![crate::editor::doc_path(&c.path)];
        if let Some(stem) = c.path.file_stem().and_then(|s| s.to_str())
            && let Some(base) = stem.strip_suffix("-annot")
        {
            candidates.push(c.path.with_file_name(format!("{base}.pixtray.json")));
        }
        let doc = candidates
            .iter()
            .find_map(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| pixtray_annotate::Document::from_json(&s).ok());
        let mut anns = doc
            .map(|d| pixtray_annotate::steps::annotations(&d))
            .unwrap_or_default();
        for a in &mut anns {
            if let Some(c) = &a.comment {
                a.comment = Some(red.redact_text(c).0);
            }
        }
        let n = anns.len();
        Ok(answer(
            format!("{n} annotation(s)"),
            json!({ "annotations": anns }),
            vec![],
            vec![],
        ))
    }
}

/// A bundle id an agent may name: what `bundle_create` makes (letters and
/// digits) or what `pixtray watch` makes (`watch-` + lowercase words joined
/// by single dashes, issue #37). Never a path: no dot, slash or backslash.
pub(super) fn valid_bundle_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 {
        return false;
    }
    if id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return true;
    }
    id.strip_prefix("watch-").is_some_and(|rest| {
        !rest.is_empty()
            && rest.split('-').all(|w| {
                !w.is_empty()
                    && w.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            })
    })
}
