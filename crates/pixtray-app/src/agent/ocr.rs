//! `ocr` (M6): text with positions, secrets masked.

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    /// M6: the text of a capture (or of a fresh capture of `target`) with
    /// positions, secrets masked; far fewer tokens than an image.
    #[allow(clippy::too_many_lines)]
    #[cfg_attr(
        not(target_os = "windows"),
        allow(unused_variables, unreachable_code, unused_assignments)
    )]
    pub(super) fn ocr_tool(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (self, client, cfg, args, tr);
            return Err(err(
                "UNSUPPORTED_ON_PLATFORM",
                "ocr needs Windows OCR. On Linux there is no local OCR engine; capture is refused while security.redact.ocr is true.",
            ));
        }
        let red = Self::redactor(cfg)?;
        let (capture_id, path, origin) = if let Some(id) =
            args.get("capture_id").and_then(Value::as_str)
        {
            let policy = Self::policy(cfg)?;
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
            (id.to_string(), c.path.clone(), None)
        } else if let Some(target) = args.get("target") {
            // A real capture first: same policy, masking, quota and audit.
            let mut sub = Trace::default();
            let v = self.capture(
                client,
                cfg,
                &json!({"target": target, "include_image": false}),
                &mut sub,
            )?;
            tr.target = sub.target;
            let sc = v.get("structured").cloned().unwrap_or(v);
            let id = sc
                .get("capture_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let path = PathBuf::from(sc.get("path").and_then(Value::as_str).unwrap_or_default());
            (id, path, sc.get("origin").cloned())
        } else {
            return Err(err("INVALID_ARGUMENT", "give capture_id or target"));
        };
        let canon = path
            .canonicalize()
            .map_err(|e| err("NOT_FOUND", e.to_string()))?;
        let root = self
            .root
            .canonicalize()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        if !canon.starts_with(&root) {
            return Err(err(
                "DENIED_BY_POLICY",
                "file is outside the PixTray folder",
            ));
        }
        let img = decode_any(&canon)?;
        let lang = args
            .get("lang")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty() && *l != "auto");
        #[cfg(target_os = "windows")]
        let lines =
            pixtray_security::win::ocr_lang(&img.rgba, img.w, img.h, lang).map_err(|e| {
                if e.starts_with("OCR_LANGUAGE_MISSING") {
                    err(
                        "OCR_LANGUAGE_MISSING",
                        e.trim_start_matches("OCR_LANGUAGE_MISSING: "),
                    )
                } else {
                    err("INTERNAL", format!("OCR failed: {e}"))
                }
            })?;
        #[cfg(not(target_os = "windows"))]
        let lines: Vec<pixtray_security::OcrLine> = {
            let _ = (&img, lang);
            return Err(err("UNSUPPORTED_ON_PLATFORM", "OCR needs Windows for now"));
        };
        // Secrets: whole words covered by a secret match are replaced, and
        // every line text goes through the text rules as well.
        let secret_boxes: Vec<pixtray_security::BoxF> =
            red.boxes(&lines).into_iter().map(|(_, b)| b).collect();
        let hit = |r: &pixtray_security::BoxF| {
            secret_boxes
                .iter()
                .any(|b| r.x < b.x + b.w && b.x < r.x + r.w && r.y < b.y + b.h && b.y < r.y + r.h)
        };
        let include_words = args
            .get("include_words")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // Word boxes are about 60 bytes each: a busy full screen gives
        // thousands, more than clients accept in one tool result.
        let max_words = args
            .get("max_words")
            .and_then(Value::as_u64)
            .map_or(OCR_MAX_WORDS, |n| {
                usize::try_from(n.clamp(1, 2000)).unwrap_or(OCR_MAX_WORDS)
            });
        let mut words_truncated = false;
        let bbox = |b: &pixtray_security::BoxF| json!({"x": b.x.round(), "y": b.y.round(), "w": b.w.round(), "h": b.h.round()});
        let mut masked = 0u32;
        let mut text = String::new();
        let mut out_lines = Vec::new();
        let mut out_words = Vec::new();
        for l in &lines {
            let words: Vec<String> = l
                .words
                .iter()
                .map(|w| {
                    if hit(&w.rect) {
                        masked += 1;
                        "[redacted]".to_string()
                    } else {
                        w.text.clone()
                    }
                })
                .collect();
            let (line_text, kinds) = red.redact_text(&words.join(" "));
            masked += u32::try_from(kinds.len()).unwrap_or(0);
            if include_words {
                for (w, shown) in l.words.iter().zip(&words) {
                    if out_words.len() < max_words {
                        out_words.push(json!({"text": shown, "bbox": bbox(&w.rect)}));
                    } else {
                        words_truncated = true;
                    }
                }
            }
            out_lines.push(json!({"text": line_text, "bbox": bbox(&l.bbox())}));
            text.push_str(&line_text);
            text.push('\n');
        }
        tr.redactions = masked;
        tr.bytes = text.len() as u64;
        if tr.target.is_none() {
            tr.target = Some(format!("ocr of capture {capture_id}"));
        }
        let n = out_lines.len();
        // #67: a small region was magnified for the engine; when it still
        // finds nothing, tell the agent a larger crop may read better.
        let note = (n == 0 && pixtray_security::scale::ocr_scale_factor(img.w, img.h) > 1.0).then(
            || {
                format!(
                    "the region is small ({}x{} px) and OCR may still miss small text: retry with a larger crop",
                    img.w, img.h
                )
            },
        );
        let mut sc = json!({
            "capture_id": capture_id,
            "w": img.w,
            "h": img.h,
            "text": text,
            "lines": out_lines,
            "masked": masked,
        });
        if include_words {
            sc["words"] = json!(out_words);
            sc["words_truncated"] = json!(words_truncated);
        }
        if let Some(o) = origin {
            sc["origin"] = o;
        }
        if let Some(h) = &note {
            sc["hint"] = json!(h);
        }
        Ok(answer(
            if n == 0 {
                match &note {
                    Some(h) => format!("no text found; {h}"),
                    None => "no text found".to_string(),
                }
            } else {
                format!("{n} line(s) of text (bbox in capture pixels):\n{text}")
            },
            sc,
            vec![],
            vec![],
        ))
    }
}
