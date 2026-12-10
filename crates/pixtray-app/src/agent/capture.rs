//! Window listing, screen / region / window / element capture, and focus (`focus_window`, `restore_focus`).

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[cfg(target_os = "windows")]
use super::args::{FocusArgs, RestoreFocusArgs};
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    // ----- tools ----------------------------------------------------------

    pub(super) fn list_windows(&self, client: &str, cfg: &Config, args: &Value) -> ToolResult {
        let _ = self;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let filter = args
            .get("filter")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let process = args
            .get("process")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let include_min = args
            .get("include_minimized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(50)
            .clamp(1, 200) as usize;
        let backend = crate::capture::default_backend();
        let fg = foreground();
        let mut out = Vec::new();
        let mut wins = backend
            .windows()
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
        wins.sort_by_key(|w| w.z_order);
        for w in wins {
            if (w.minimized && !include_min) || policy.blocks(Some(client), &win_info(&w)) {
                continue;
            }
            let title = red.redact_text(&w.title).0;
            if let Some(f) = &filter
                && !title.to_lowercase().contains(f)
                && !w.process.to_lowercase().contains(f)
            {
                continue;
            }
            if let Some(p) = &process
                && w.process.to_lowercase() != *p
            {
                continue;
            }
            out.push(json!({
                "window_id": format!("0x{:X}", w.hwnd),
                "title": title,
                "process": w.process,
                "pid": w.pid,
                "bounds": rect_json(&w.bounds),
                "display_id": w.display_id,
                "is_focused": w.hwnd == fg,
                "is_minimized": w.minimized,
                "z": w.z_order,
            }));
            if out.len() >= limit {
                break;
            }
        }
        let n = out.len();
        Ok(answer(
            format!("{n} window(s)"),
            json!({ "windows": out }),
            vec![],
            vec![],
        ))
    }

    pub(super) fn resolve_window(
        client: &str,
        policy: &WindowPolicy,
        args: &Value,
        backend: &dyn CaptureBackend,
    ) -> Result<WindowInfo, ToolError> {
        let mut wins = backend
            .windows()
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
        wins.sort_by_key(|w| w.z_order);
        let id = args.get("window_id").and_then(Value::as_str);
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let process = args
            .get("process")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        if id.is_none() && title.is_none() && process.is_none() {
            return Err(err(
                "INVALID_ARGUMENT",
                "give window_id, title or process (see list_windows)",
            ));
        }
        let want_id = id.map(parse_hwnd).transpose()?;
        let mut blocked_match = false;
        for w in wins {
            let hit = want_id.is_none_or(|h| h == w.hwnd)
                && title
                    .as_ref()
                    .is_none_or(|t| w.title.to_lowercase().contains(t))
                && process
                    .as_ref()
                    .is_none_or(|p| w.process.to_lowercase() == *p);
            if !hit {
                continue;
            }
            if policy.blocks(Some(client), &win_info(&w)) {
                blocked_match = true;
                continue;
            }
            return Ok(w);
        }
        if blocked_match {
            Err(err(
                "DENIED_BY_POLICY",
                "the user's security policy hides this window from agents",
            ))
        } else {
            Err(err(
                "NOT_FOUND",
                "no such window (it may have been closed); call list_windows again",
            ))
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn capture(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        // Issue #10: an unknown format was silently replaced; refuse it
        // before anything is captured.
        match args.get("format") {
            None | Some(Value::Null) => {}
            Some(Value::String(f)) if matches!(f.as_str(), "png" | "jpeg" | "jpg" | "webp") => {}
            Some(other) => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("format {other}: png, jpeg or webp"),
                ));
            }
        }
        self.rate_check(client, cfg)?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let backend = crate::capture::default_backend();
        let target = args.get("target").cloned().unwrap_or(Value::Null);
        let kind = target
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "target.type is required"))?;
        let displays = backend
            .displays()
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;

        // Resolve the target before any delay so errors come back fast.
        // C6: an element target captures its window, then crops to it.
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut crop: Option<(Rect, String)> = None;
        // C6 fast path: an element nothing covers is grabbed directly (GDI,
        // a few ms) instead of capturing its whole window through WGC.
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut fast: Option<Rect> = None;
        let (ct, win, display): (CaptureTarget, Option<WindowInfo>, Option<Display>) = match kind {
            #[cfg(target_os = "windows")]
            "element" => {
                let w = Self::resolve_window(client, &policy, &target, backend.as_ref()).or_else(
                    |e| {
                        // A bare point: the topmost visible window under it.
                        let (Some(x), Some(y)) = (
                            target.get("x").and_then(Value::as_i64),
                            target.get("y").and_then(Value::as_i64),
                        ) else {
                            return Err(e);
                        };
                        let mut wins = backend
                            .windows()
                            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
                        wins.sort_by_key(|w| w.z_order);
                        let (x, y) = (i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0));
                        let w = wins
                            .into_iter()
                            .find(|w| {
                                !w.minimized
                                    && x >= w.bounds.left
                                    && x < w.bounds.right
                                    && y >= w.bounds.top
                                    && y < w.bounds.bottom
                            })
                            .ok_or_else(|| err("NOT_FOUND", "no window at this point"))?;
                        if policy.blocks(Some(client), &win_info(&w)) {
                            return Err(err(
                                "DENIED_BY_POLICY",
                                "the user's security policy hides this window from agents",
                            ));
                        }
                        Ok(w)
                    },
                )?;
                if w.minimized {
                    return Err(err("WINDOW_MINIMIZED", MINIMIZED));
                }
                let el = self.find_element(client, &w, &target)?;
                if el.offscreen {
                    return Err(err(
                        "OFFSCREEN",
                        "the element is scrolled or hidden out of view",
                    ));
                }
                let m = target
                    .get("margin")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .clamp(0, 200);
                let m = i32::try_from(m).unwrap_or(0);
                let (l, t, r, b) = el.bounds;
                if r <= l || b <= t {
                    return Err(err("OFFSCREEN", "the element has no visible size"));
                }
                let want = Rect::new(l - m, t - m, r + m, b + m);
                if let Some(vis) = want.intersection(&w.bounds) {
                    let covered = backend.windows().map_or(true, |all| {
                        all.iter().any(|o| {
                            o.hwnd != w.hwnd
                                && !o.minimized
                                && o.z_order < w.z_order
                                && o.bounds.intersection(&vis).is_some()
                        })
                    });
                    if !covered {
                        fast = Some(vis);
                    }
                }
                crop = Some((
                    Rect::new(l - m, t - m, r + m, b + m),
                    format!("{} \"{}\"", el.control_type, red.redact_text(&el.name).0),
                ));
                (CaptureTarget::Window(w.hwnd), Some(w), None)
            }
            #[cfg(not(target_os = "windows"))]
            "element" => {
                return Err(err(
                    "UNSUPPORTED_ON_PLATFORM",
                    "element capture needs Windows UI Automation (get_ui_elements)",
                ));
            }
            "screen" => {
                let d = pick_display(&displays, target.get("display_id").and_then(Value::as_str))?;
                if cfg.security.confirm.full_screen {
                    self.consent(
                        cfg,
                        &format!("{client}:full_screen"),
                        crate::i18n::t("PixTray: screen capture"),
                        &crate::i18n::tf(
                            "“{}” wants to capture the whole screen ({}).",
                            &[&client, &d.name],
                        ),
                        [
                            crate::i18n::t("Capture the whole screen"),
                            crate::i18n::t("Always let this agent capture the whole screen"),
                        ],
                    )?;
                }
                (CaptureTarget::Display(d.id.clone()), None, Some(d))
            }
            "region" => {
                let r = region_rect(&target, &displays)?;
                if !displays
                    .iter()
                    .any(|d| d.bounds_physical.intersection(&r).is_some())
                {
                    return Err(err("INVALID_ARGUMENT", "region is outside every display"));
                }
                (CaptureTarget::Region(r), None, None)
            }
            "window" => {
                let w = Self::resolve_window(client, &policy, &target, backend.as_ref())?;
                if w.minimized {
                    return Err(err("WINDOW_MINIMIZED", MINIMIZED));
                }
                (CaptureTarget::Window(w.hwnd), Some(w), None)
            }
            "focused_window" => {
                let fg = foreground();
                let w = Self::resolve_window(
                    client,
                    &policy,
                    &json!({ "window_id": format!("0x{fg:X}") }),
                    backend.as_ref(),
                )?;
                (CaptureTarget::Window(w.hwnd), Some(w), None)
            }
            other => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("unknown target type {other}"),
                ));
            }
        };
        tr.target = Some(match (&win, &display) {
            (Some(w), _) => format!("window {} ({})", w.process, red.redact_text(&w.title).0),
            (_, Some(d)) => format!("screen {}", d.id),
            _ => format!("{ct:?}"),
        });

        let delay = args
            .get("delay_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(10_000);
        if delay > 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        let opts = CaptureOpts {
            cursor: args
                .get("include_cursor")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            client_area: false,
        };
        let frame = {
            let _g = self.capture_lock.lock();
            AGENT_BUSY.fetch_add(1, Ordering::SeqCst);
            LAST_AGENT_CAPTURE.store(pixtray_store::Store::now_ms(), Ordering::SeqCst);
            let f = fast
                .and_then(|r| {
                    let scale = displays
                        .iter()
                        .find(|d| d.bounds_physical.intersection(&r).is_some())
                        .map_or(1.0, |d| d.scale);
                    grab_rect(r, scale, opts.cursor)
                })
                .map_or_else(|| backend.capture(&ct, &opts), Ok);
            AGENT_BUSY.fetch_sub(1, Ordering::SeqCst);
            f.map_err(|e| err(capture_code(&e), e.to_string()))?
        };
        // C8: before our own masks (they are black boxes too).
        let integrity = pixtray_capture::check(&frame, win.as_ref().map(|w| w.hwnd));
        let mut img = frame_image(&frame)?;
        let mut origin = frame.origin;

        // --- masking before anything is written or returned (S2 + S3) ---
        let mut redactions: Vec<Value> = Vec::new();
        let frame_rect = Rect::new(
            origin.0,
            origin.1,
            origin.0 + i32::try_from(img.w).unwrap_or(i32::MAX),
            origin.1 + i32::try_from(img.h).unwrap_or(i32::MAX),
        );
        // Fail closed (SEC-03): blocked windows cannot be hidden from a
        // screen or region capture without the window list.
        let mut all_wins = match backend.windows() {
            Ok(w) => w,
            Err(_) if win.is_some() => Vec::new(),
            Err(e) => {
                // On Linux a window capture needs the same list, so the
                // single-window hint would be a dead end (issue #48).
                let hint = if cfg!(target_os = "windows") {
                    "; capture a single window instead"
                } else {
                    ""
                };
                return Err(err(
                    "CAPTURE_FAILED",
                    format!("cannot list the windows to hide the blocked ones ({e}){hint}"),
                ));
            }
        };
        all_wins.sort_by_key(|w| w.z_order);
        let mut boxes: Vec<(String, Rect)> = Vec::new();
        if win.is_none() {
            // Whole screen / region: black out the visible part of every
            // blocked window (z-order aware).
            let zs: Vec<((i32, i32, i32, i32), bool)> = all_wins
                .iter()
                .filter(|w| !w.minimized)
                .map(|w| {
                    (
                        (w.bounds.left, w.bounds.top, w.bounds.right, w.bounds.bottom),
                        policy.blocks(Some(client), &win_info(w)),
                    )
                })
                .collect();
            for r in pixtray_security::blackout_regions(&zs) {
                boxes.push(("policy".into(), Rect::new(r.0, r.1, r.2, r.3)));
            }
        }
        let redact = cfg.security.redact.enabled
            || args.get("redact").and_then(Value::as_bool).unwrap_or(true);
        if redact {
            // Permanent per-app zones.
            let scope: Vec<&WindowInfo> = match &win {
                Some(w) => vec![w],
                None => all_wins
                    .iter()
                    .filter(|w| !w.minimized && w.bounds.intersection(&frame_rect).is_some())
                    .collect(),
            };
            for w in &scope {
                for z in &cfg.security.zones {
                    if z.process.eq_ignore_ascii_case(&w.process) {
                        let zw = if z.w == 0 { w.bounds.width() } else { z.w };
                        boxes.push((
                            "zone".into(),
                            Rect::new(
                                w.bounds.left + z.x,
                                w.bounds.top + z.y,
                                w.bounds.left + z.x + zw,
                                w.bounds.top + z.y + z.h,
                            ),
                        ));
                    }
                }
            }
            #[cfg(target_os = "windows")]
            if cfg.security.redact.password_fields {
                // Every window in the frame, not just the first few (SEC-03).
                for w in &scope {
                    for r in pixtray_security::win::password_fields(w.hwnd) {
                        boxes.push(("password_field".into(), Rect::new(r.0, r.1, r.2, r.3)));
                    }
                }
            }
            // No UI Automation on Linux. Skipping the check would share
            // password fields the user asked to mask (SEC-03).
            #[cfg(not(target_os = "windows"))]
            if cfg.security.redact.password_fields {
                return Err(err(
                    "REDACTION_FAILED",
                    "password-field masking needs Windows UI Automation, so this image is not shared. Set security.redact.password_fields = false in config.toml to capture without it. The window deny list still applies.",
                ));
            }
        }
        let mut rects = Vec::new();
        for (reason, r) in &boxes {
            if let Some(i) = r.intersection(&frame_rect) {
                let rf = RectF::new(
                    (i.left - origin.0) as f32,
                    (i.top - origin.1) as f32,
                    i.width() as f32,
                    i.height() as f32,
                );
                rects.push(rf);
                redactions.push(json!({"reason": reason, "bbox": rectf_json(&rf)}));
            }
        }
        redact_regions(&mut img, &rects, RedactMode::Box);

        // --- C6: crop to the element (before OCR: much less to read) ---
        if let Some((r, what)) = &crop {
            let full = Rect::new(
                origin.0,
                origin.1,
                origin.0 + i32::try_from(img.w).unwrap_or(i32::MAX),
                origin.1 + i32::try_from(img.h).unwrap_or(i32::MAX),
            );
            let c = r
                .intersection(&full)
                .ok_or_else(|| err("OFFSCREEN", "the element is outside its window"))?;
            let (dx, dy) = (c.left - origin.0, c.top - origin.1);
            img = crop_image(
                &img,
                u32::try_from(dx).unwrap_or(0),
                u32::try_from(dy).unwrap_or(0),
                u32::try_from(c.width()).unwrap_or(0),
                u32::try_from(c.height()).unwrap_or(0),
            )?;
            origin = (c.left, c.top);
            for v in &mut redactions {
                if let Some(b) = v.get_mut("bbox") {
                    for (k, d) in [("x", dx), ("y", dy)] {
                        if let Some(n) = b.get(k).and_then(Value::as_f64) {
                            b[k] = json!(n - f64::from(d));
                        }
                    }
                }
            }
            tr.target = Some(format!(
                "{} / {what}",
                tr.target.clone().unwrap_or_default()
            ));
        }

        if redact {
            // Fail closed (SEC-03): an image whose secrets could not be
            // looked for is neither stored nor returned.
            ocr_redact(&mut img, cfg, &red, &mut redactions).map_err(access::redaction_failed)?;
        }
        tr.redactions = u32::try_from(redactions.len()).unwrap_or(u32::MAX);

        // --- persist the (masked) full-resolution PNG in the sandbox ---
        let png = img
            .encode_png()
            .map_err(|e| err("INTERNAL", e.to_string()))?;
        let dir = self.root.join("captures").join("agent");
        std::fs::create_dir_all(&dir).map_err(|e| err("INTERNAL", e.to_string()))?;
        let capture_id = pixtray_store::Store::new_id();
        let path = dir.join(format!("{capture_id}.png"));
        std::fs::write(&path, &png).map_err(|e| err("INTERNAL", e.to_string()))?;
        let sha = pixtray_bundle::sha256_hex(&png);
        let label = args
            .get("label")
            .and_then(Value::as_str)
            .map(|l| l.chars().take(200).collect::<String>());
        let win_json = win.as_ref().map(|w| {
            json!({
                "title": red.redact_text(&w.title).0,
                "process": w.process,
                "pid": w.pid,
                "bounds": rect_json(&w.bounds),
            })
        });
        // A capture that cannot be catalogued is removed and reported,
        // never handed out under an id no tool can find (ROB-05).
        let store_id = pixtray_store::Store::open(&self.root)
            .and_then(|s| {
                s.insert_capture(&pixtray_store::NewCapture {
                    kind: pixtray_store::CaptureKind::Image,
                    path: path.clone(),
                    w: Some(img.w),
                    h: Some(img.h),
                    scale: Some(frame.scale),
                    window_title: win.as_ref().map(|w| red.redact_text(&w.title).0),
                    window_process: win.as_ref().map(|w| w.process.clone()),
                    window_pid: win.as_ref().map(|w| w.pid),
                    window_hwnd: win.as_ref().map(|w| w.hwnd),
                    window_bounds: win.as_ref().map(|w| rect_json(&w.bounds)),
                    sha256: Some(sha.clone()),
                    source: pixtray_store::Source::Agent(client.to_string()),
                    redactions_json: Some(Value::Array(redactions.clone())),
                    annotations_json: label.as_ref().map(|l| json!({ "label": l })),
                    size_bytes: Some(png.len() as u64),
                    ..Default::default()
                })
            })
            .map_err(|e| {
                let _ = std::fs::remove_file(&path);
                err(
                    "INTERNAL",
                    format!(
                        "the capture could not be added to the catalogue ({e}); nothing was kept"
                    ),
                )
            })?;

        // --- optional bundle append ---
        let mut bundle_id = None;
        if let Some(bid) = args.get("add_to_bundle").and_then(Value::as_str) {
            let dir = self.bundle_dir(bid)?;
            let mut b = pixtray_bundle::Bundle::open(&dir).map_err(|e| err("NOT_FOUND", e))?;
            if b.manifest().sealed {
                return Err(err("BUNDLE_SEALED", "this bundle is sealed"));
            }
            b.add_encoded(
                &png,
                "png",
                pixtray_bundle::Item {
                    kind: kind.to_string(),
                    w: img.w,
                    h: img.h,
                    scale: frame.scale,
                    window_title: win.as_ref().map(|w| red.redact_text(&w.title).0),
                    window_process: win.as_ref().map(|w| w.process.clone()),
                    captured_ms: pixtray_store::Store::now_ms(),
                    origin: Some(origin),
                    ..Default::default()
                },
            )
            .map_err(|e| err("INTERNAL", e))?;
            bundle_id = Some(b.manifest().id.clone());
        }

        // --- agent-facing copy: downscale, grid, encode, size cap ---
        let include_image = args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let max_size = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1568)
            .clamp(64, 8192) as u32;
        let format = args.get("format").and_then(Value::as_str).unwrap_or("webp");
        let quality = args
            .get("quality")
            .and_then(Value::as_u64)
            .unwrap_or(80)
            .clamp(1, 100) as u8;
        let grid = args
            .get("grid")
            .and_then(Value::as_str)
            .and_then(|g| g.parse::<u32>().ok());
        let (small, factor, images) = if include_image {
            let (small, factor, data, mime) = agent_copy(&img, max_size, format, quality, grid)?;
            tr.bytes = data.len() as u64;
            (small, factor, vec![json!({"data": data, "mime": mime})])
        } else {
            let f = (f64::from(max_size) / f64::from(img.w.max(img.h))).min(1.0);
            (
                (
                    (f64::from(img.w) * f).round() as u32,
                    (f64::from(img.h) * f).round() as u32,
                ),
                f,
                vec![],
            )
        };
        // Issue #10: only when the pointer is over the captured area, so
        // image_x / image_y always fall inside the returned image.
        let cursor = crate::agent::cursor()
            .filter(|&(x, y)| {
                let dx = i64::from(x) - i64::from(origin.0);
                let dy = i64::from(y) - i64::from(origin.1);
                dx >= 0 && dy >= 0 && dx < i64::from(img.w) && dy < i64::from(img.h)
            })
            .map(|(x, y)| {
                json!({"x": x, "y": y, "image_x": ((f64::from(x - origin.0)) * factor).round(), "image_y": ((f64::from(y - origin.1)) * factor).round()})
            });
        let structured = json!({
            "capture_id": store_id,
            "path": path.display().to_string(),
            "w": small.0,
            "h": small.1,
            "original_w": img.w,
            "original_h": img.h,
            "scale_factor_applied": factor,
            "dpi_scale": frame.scale,
            "origin": {"x": origin.0, "y": origin.1},
            "display_id": display.as_ref().map(|d| d.id.clone()).or_else(|| win.as_ref().and_then(|w| w.display_id.clone())),
            "window": win_json,
            "cursor": cursor,
            "captured_at": pixtray_store::Store::now_ms(),
            "backend": frame.backend,
            "protected_content": integrity.protected_content,
            "blank": integrity.blank,
            "hdr": integrity.hdr_tone_mapped,
            "protected_windows": integrity.shielded.iter().map(|s| json!({
                "process": s.process,
                "bounds": rect_json(&s.bounds),
                "mode": if s.excluded { "excluded" } else { "black" },
            })).collect::<Vec<_>>(),
            "warnings": integrity.warnings,
            "redactions": redactions,
            "sha256": sha,
            "bundle_id": bundle_id,
            "label": label,
        });
        if cfg.security.notify_agent_captures {
            let what = tr.target.clone().unwrap_or_default();
            notify(&crate::i18n::tf("{} captured {}", &[&client, &what]));
        }
        let mut text = format!(
            "Captured {} ({}x{} -> {}x{}), {} region(s) masked. Full PNG: {}",
            tr.target.as_deref().unwrap_or("target"),
            img.w,
            img.h,
            small.0,
            small.1,
            tr.redactions,
            path.display()
        );
        for w in &integrity.warnings {
            text.push_str("\nWARNING: ");
            text.push_str(w);
        }
        Ok(answer(
            text,
            structured,
            images,
            vec![link(&path, "image/png")],
        ))
    }

    pub(super) fn focus_window(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (self, client, cfg, args, tr);
            Err(err(
                "UNSUPPORTED_ON_PLATFORM",
                "focus_window is Windows-only. PixTray on Linux never raises a window.",
            ))
        }
        #[cfg(target_os = "windows")]
        {
            self.focus_window_win(client, cfg, args, tr)
        }
    }
}

#[cfg(target_os = "windows")]
impl Agents {
    fn focus_window_win(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let opts = FocusArgs::parse(args)?;
        let (restore, maximize) = (opts.restore_if_minimized(), opts.maximize());
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let backend = crate::capture::default_backend();
        let w = Self::resolve_window(client, &policy, args, backend.as_ref())?;
        let title = red.redact_text(&w.title).0;
        tr.target = Some(format!("window {} ({title})", w.process));
        if cfg.security.confirm.focus {
            self.consent(
                cfg,
                &format!("{client}:focus:{}", w.process.to_lowercase()),
                crate::i18n::t("PixTray: bring a window to the front"),
                &crate::i18n::tf(
                    "“{}” wants to bring “{}” ({}) to the front.",
                    &[&client, &title, &w.process],
                ),
                [
                    crate::i18n::t("Bring the window to the front"),
                    &crate::i18n::tf("Always let this agent bring {} to the front", &[&w.process]),
                ],
            )?;
        }
        #[cfg(target_os = "windows")]
        {
            // Grace period: never steal focus while the user is typing.
            let start = Instant::now();
            while crate::win_focus::idle_ms() < 700 && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let previous = crate::win_focus::foreground();
            let focused = crate::win_focus::focus(w.hwnd, restore, maximize);
            if focused
                && previous != 0
                && let Ok(mut f) = self.focus_back.lock()
            {
                f.retain(|(_, _, t)| t.elapsed() < Duration::from_secs(1800));
                f.push((
                    CONNECTION.with(std::cell::Cell::get),
                    previous,
                    Instant::now(),
                ));
            }
            let structured = json!({
                "focused": focused,
                "window": {"window_id": format!("0x{:X}", w.hwnd), "title": title, "process": w.process},
                "previous_window_id": (previous != 0).then(|| format!("0x{previous:X}")),
            });
            let text = if focused {
                format!("{title} is now in front")
            } else {
                "Windows refused the focus change (the window may run as administrator)."
                    .to_string()
            };
            if focused {
                Ok(answer(text, structured, vec![], vec![]))
            } else {
                Err(err("DENIED", text))
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (w, restore, maximize);
            Err(err(
                "UNSUPPORTED_ON_PLATFORM",
                "focus_window is Windows-only",
            ))
        }
    }
}

impl Agents {
    /// Give the focus back to the window `focus_window` took it from, in
    /// this session, once, and only if the policy still allows it (SEC-06).
    pub(super) fn restore_focus(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (self, client, cfg, args, tr);
            Err(err(
                "UNSUPPORTED_ON_PLATFORM",
                "restore_focus is Windows-only. PixTray on Linux never changes focus.",
            ))
        }
        #[cfg(target_os = "windows")]
        {
            self.restore_focus_win(client, cfg, args, tr)
        }
    }
}

#[cfg(target_os = "windows")]
impl Agents {
    fn restore_focus_win(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let opts = RestoreFocusArgs::parse(args)?;
        let hwnd = parse_hwnd(opts.previous_window_id()?)?;
        let conn = CONNECTION.with(std::cell::Cell::get);
        let known = self.focus_back.lock().is_ok_and(|mut f| {
            f.retain(|(_, _, t)| t.elapsed() < Duration::from_secs(1800));
            match f.iter().position(|(c, h, _)| *c == conn && *h == hwnd) {
                Some(i) => {
                    f.remove(i);
                    true
                }
                None => false,
            }
        });
        if !known {
            return Err(err(
                "DENIED",
                "restore_focus only takes the previous_window_id that focus_window returned in this session, once",
            ));
        }
        let policy = Self::policy(cfg)?;
        let backend = crate::capture::default_backend();
        if let Some(w) = backend
            .windows()
            .unwrap_or_default()
            .into_iter()
            .find(|w| w.hwnd == hwnd)
        {
            if policy.blocks(Some(client), &win_info(&w)) {
                return Err(err("DENIED_BY_POLICY", "that window is hidden from agents"));
            }
            tr.target = Some(format!("window {}", w.process));
        }
        restore_focus_to(hwnd)
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn restore_focus_to(hwnd: u64) -> ToolResult {
    #[cfg(target_os = "windows")]
    {
        if !crate::win_focus::exists(hwnd) {
            return Err(err("NOT_FOUND", "that window no longer exists"));
        }
        let focused = crate::win_focus::focus(hwnd, true, false);
        Ok(answer(
            if focused {
                "focus restored"
            } else {
                "Windows refused the focus change"
            }
            .into(),
            json!({ "focused": focused }),
            vec![],
            vec![],
        ))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Err(err(
            "UNSUPPORTED_ON_PLATFORM",
            "restore_focus is Windows-only",
        ))
    }
}
