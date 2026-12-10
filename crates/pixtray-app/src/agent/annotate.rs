//! `annotate_capture`: agent shapes drawn on a copy, editable in the editor.

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    /// Draw agent shapes on a capture (same engine and document as the
    /// editor). Never touches the user's apps: it writes an annotated
    /// copy and the editable `.pixtray.json` next to the capture.
    #[allow(clippy::too_many_lines)]
    pub(super) fn annotate_capture(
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
        let shapes = args
            .get("shapes")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty() && a.len() <= 200)
            .ok_or_else(|| err("INVALID_ARGUMENT", "shapes: 1 to 200 objects"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let store = self.store()?;
        let c = store
            .get_capture(id)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", "no capture with this id"))?;
        if !Self::capture_allowed(client, &policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        // Annotating an annotated copy edits its source document instead
        // (#51: found through the catalog even after a rename or a move).
        // `listed` is the catalog's path (lookups); `source` the checked,
        // canonical one (file reads and writes).
        let listed = crate::annot_link::editable_source(Some(&store), &c.path);
        // Only files inside the PixTray folder are read or written next
        // to (SEC-08): a capture saved elsewhere with `--out` stays as is.
        let source = access::inside(&self.root, &listed)?;
        let src = image::open(&source)
            .map_err(|e| err("INTERNAL", format!("cannot read the capture: {e}")))?
            .to_rgba8();
        let (w, h) = src.dimensions();
        let img = Image::new(w, h, src.into_raw()).map_err(|e| err("INTERNAL", e.to_string()))?;
        let doc_file = crate::editor::doc_path(&source);
        let replace = args
            .get("replace")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut doc = (!replace)
            .then(|| std::fs::read_to_string(&doc_file).ok())
            .flatten()
            .and_then(|s| pixtray_annotate::Document::from_json(&s).ok())
            .filter(|d| (d.source.w, d.source.h) == (w, h))
            .unwrap_or_else(|| pixtray_annotate::Document::new(w, h));
        for (i, v) in shapes.iter().enumerate() {
            let next = doc
                .objects
                .iter()
                .filter(|o| matches!(o.shape, pixtray_annotate::Shape::Step { .. }))
                .count() as u32
                + 1;
            let (shape, style) = agent_shape(v, next)
                .map_err(|e| err("INVALID_ARGUMENT", format!("shapes[{i}]: {e}")))?;
            let o = doc.make(shape, style);
            doc.objects.push(o);
        }
        let out_img =
            pixtray_annotate::render(&doc, &img).map_err(|e| err("INTERNAL", e.to_string()))?;
        // The existing copy, even renamed or moved, as long as it is still
        // inside the PixTray folder (SEC-08); else `<stem>-annot.png`.
        let out = Some(crate::annot_link::copy_path(Some(&store), &listed))
            .filter(|p| p.is_file())
            .and_then(|p| access::inside(&self.root, &p).ok().map(|_| p))
            .unwrap_or_else(|| crate::annot_link::default_copy(&listed));
        let png = out_img
            .encode_png()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        std::fs::write(&out, &png).map_err(|e| err("INTERNAL", e.to_string()))?;
        let json = doc.to_json().map_err(|e| err("INTERNAL", e.to_string()))?;
        std::fs::write(&doc_file, json).map_err(|e| err("INTERNAL", e.to_string()))?;
        // One gallery row per annotated file: reuse it on re-annotation.
        let existing = store
            .list_captures(u32::MAX)
            .unwrap_or_default()
            .into_iter()
            .find(|x| crate::annot_link::same_file(&x.path, &out))
            .map(|x| x.id);
        let new_id = match existing {
            Some(id) => {
                let _ = store.set_capture_file_meta(
                    &id,
                    out_img.w,
                    out_img.h,
                    &pixtray_bundle::sha256_hex(&png),
                    png.len() as u64,
                );
                id
            }
            None => store
                .insert_capture(&pixtray_store::NewCapture {
                    kind: pixtray_store::CaptureKind::Image,
                    path: out.clone(),
                    w: Some(out_img.w),
                    h: Some(out_img.h),
                    scale: c.scale,
                    window_title: c.window_title.clone(),
                    window_process: c.window_process.clone(),
                    // The pixels come from the source capture: a user
                    // capture stays a user capture, so it is masked for
                    // agents like the original (SEC-01).
                    source: match &c.source {
                        pixtray_store::Source::Agent(_) => {
                            pixtray_store::Source::Agent(client.to_string())
                        }
                        other @ pixtray_store::Source::User => other.clone(),
                    },
                    sha256: pixtray_store::Store::sha256_file(&out).ok(),
                    ..Default::default()
                })
                .map_err(|e| err("INTERNAL", e.to_string()))?,
        };
        crate::annot_link::link_path(&store, &out, &listed);
        let _ = std::fs::remove_file(crate::gallery::thumb_path(&self.root, &new_id));
        tr.target = Some(format!("capture {id}"));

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
        let mut small = (out_img.w, out_img.h);
        let mut factor = 1.0;
        if include {
            // The agent sees the annotated copy through the same masking.
            let (masked, rcount) = self.load_masked(&out, cfg, &red)?;
            tr.redactions = rcount;
            let (s, f, data, mime) = agent_copy(&masked, max, "webp", 80, None)?;
            (small, factor) = (s, f);
            tr.bytes = data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
        }
        if cfg.security.notify_agent_captures {
            notify(&crate::i18n::tf("{} annotated a capture", &[&client]));
        }
        // What the agent may open: a masked copy unless the source was the
        // agent's own (already masked) capture or redaction is off.
        let file = if matches!(c.source, pixtray_store::Source::Agent(_))
            || !cfg.security.redact.enabled
        {
            out.clone()
        } else {
            let sha = pixtray_bundle::sha256_hex(&png);
            access::masked_file(
                &self.root,
                &out,
                &format!("{new_id}-{}", &sha[..12]),
                cfg,
                &red,
            )?
        };
        Ok(answer(
            format!(
                "{} shape(s) drawn. Annotated copy: {}",
                shapes.len(),
                file.display()
            ),
            json!({
                "capture_id": new_id,
                "source_capture_id": id,
                "path": file.display().to_string(),
                "objects": doc.objects.len(),
                "w": small.0,
                "h": small.1,
                "original_w": out_img.w,
                "original_h": out_img.h,
                "scale_factor_applied": factor,
                "annotations": pixtray_annotate::steps::annotations(&doc),
            }),
            images,
            vec![link(&file, "image/png")],
        ))
    }
}

/// One agent shape (`{"type": "rect", "rect": {...}, "color": "#ff0000"}`)
/// to the editor model. Colours may be `#RRGGBB(AA)` strings; steps are
/// numbered from `next_step` when `n` is absent.
pub(super) fn agent_shape(
    v: &Value,
    next_step: u32,
) -> Result<(pixtray_annotate::Shape, pixtray_annotate::Style), String> {
    use pixtray_annotate::{Color, Style};
    let mut o = v.as_object().cloned().ok_or("expected an object")?;
    let color = |v: Option<Value>| -> Result<Option<Color>, String> {
        match v {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Color::parse_hex(&s)
                .map(Some)
                .ok_or(format!("bad colour {s}")),
            Some(other) => serde_json::from_value(other)
                .map(Some)
                .map_err(|e| e.to_string()),
        }
    };
    let mut style = Style::default();
    if let Some(c) = color(o.remove("color"))? {
        style.color = c;
    }
    if let Some(wd) = o.remove("width").and_then(|w| w.as_f64()) {
        style.width = (wd as f32).clamp(1.0, 40.0);
    }
    style.fill = color(o.remove("fill"))?;
    for key in ["bubble", "outline"] {
        if let Some(c) = color(o.remove(key))? {
            o.insert(
                key.into(),
                serde_json::to_value(c).map_err(|e| e.to_string())?,
            );
        }
    }
    match o.get("type").and_then(Value::as_str) {
        Some("step") => {
            o.entry("n").or_insert(json!(next_step));
        }
        Some("text") => {
            o.entry("size").or_insert(json!(28.0));
        }
        Some("blur") => {
            o.entry("sigma").or_insert(json!(12.0));
        }
        Some("pixelate") => {
            o.entry("block").or_insert(json!(14));
        }
        Some("magnifier") => {
            let zoom = o.get("zoom").and_then(Value::as_f64).unwrap_or(2.0);
            o.insert("zoom".into(), json!(zoom.clamp(2.0, 4.0)));
            if !o.contains_key("at")
                && let Ok(r) =
                    serde_json::from_value::<RectF>(o.get("rect").cloned().unwrap_or_default())
            {
                // Lens to the right of the area by default.
                #[allow(clippy::cast_possible_truncation)]
                let rad = pixtray_annotate::lens_radius(&r, zoom as f32);
                o.insert(
                    "at".into(),
                    json!({"x": r.x + r.w + rad + 16.0, "y": r.y + r.h / 2.0}),
                );
            }
        }
        _ => {}
    }
    let shape: pixtray_annotate::Shape =
        serde_json::from_value(Value::Object(o)).map_err(|e| e.to_string())?;
    // Issue #10: empty shapes were drawn as nothing and left empty layers.
    match &shape {
        pixtray_annotate::Shape::Text { text, .. } if text.trim().is_empty() => {
            return Err("text is empty".into());
        }
        pixtray_annotate::Shape::Stroke { points, .. }
        | pixtray_annotate::Shape::Highlighter { points }
            if points.len() < 2 =>
        {
            return Err("points: at least 2".into());
        }
        _ => {}
    }
    Ok((shape, style))
}
