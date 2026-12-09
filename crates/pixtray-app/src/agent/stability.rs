//! `wait_for_stable` and `diff_captures` (M5).

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    /// Raw pixels of a capture the agent may see (path sandbox + policy).
    /// A stored capture's pixels, masked like any agent read: diffs are
    /// computed on what the agent may see (SEC-13).
    pub(super) fn capture_pixels(
        &self,
        client: &str,
        policy: &WindowPolicy,
        cfg: &Config,
        red: &Redactor,
        id: &str,
    ) -> Result<(PathBuf, Image), ToolError> {
        let c = self
            .store()?
            .get_capture(id)
            .map_err(|e| err("INTERNAL", e.to_string()))?
            .ok_or_else(|| err("NOT_FOUND", format!("no capture with id {id}")))?;
        if !Self::capture_allowed(client, policy, &c) {
            return Err(err(
                "DENIED_BY_POLICY",
                "this capture shows a window hidden from agents",
            ));
        }
        let (img, _) = self.load_masked(&c.path, cfg, red)?;
        Ok((c.path, img))
    }

    /// M5: capture small frames of `target` until two in a row match.
    #[allow(clippy::too_many_lines)]
    pub(super) fn wait_for_stable(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        const SMALL: u32 = 320;
        self.rate_check(client, cfg)?;
        let target = args.get("target").cloned().unwrap_or(Value::Null);
        let (area, label) = Self::record_area(client, cfg, &target)?;
        tr.target = Some(format!("wait for {label}"));
        let timeout = Duration::from_millis(
            args.get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(5000)
                .clamp(100, 60_000),
        );
        let interval = Duration::from_millis(
            args.get("interval_ms")
                .and_then(Value::as_u64)
                .unwrap_or(70)
                .clamp(30, 2000),
        );
        let threshold = args
            .get("threshold")
            .and_then(Value::as_f64)
            .unwrap_or(0.002)
            .clamp(0.0, 1.0);
        let scale = f64::from(SMALL) / f64::from(area.w.max(area.h).max(1));
        let scale = scale.min(1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ignore: Vec<(u32, u32, u32, u32)> = args
            .get("ignore_regions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|r| {
                        let g = |k: &str| r.get(k).and_then(Value::as_f64).unwrap_or(0.0).max(0.0);
                        (
                            (g("x") * scale) as u32,
                            (g("y") * scale) as u32,
                            (g("w") * scale).ceil() as u32,
                            (g("h") * scale).ceil() as u32,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Hidden windows and masked zones never count as a change: their
        // activity would leak through the timing (SEC-13).
        let mut ignore = ignore;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        for (l, t, r, b) in blocked_rects(client, cfg) {
            let ax = i64::from(area.x);
            let ay = i64::from(area.y);
            let (l, t) = ((i64::from(l) - ax).max(0), (i64::from(t) - ay).max(0));
            let (r, b) = (
                (i64::from(r) - ax).min(i64::from(area.w)),
                (i64::from(b) - ay).min(i64::from(area.h)),
            );
            if r > l && b > t {
                ignore.push((
                    (l as f64 * scale) as u32,
                    (t as f64 * scale) as u32,
                    ((r - l) as f64 * scale).ceil() as u32,
                    ((b - t) as f64 * scale).ceil() as u32,
                ));
            }
        }
        // GDI grabs: fresh every time and ~15 ms each. A new WGC session
        // per frame can hand back an older composed frame, which reads as
        // "stable" in the middle of an animation.
        #[cfg(target_os = "windows")]
        let mut grabber = pixtray_media::grab::Grabber::new(area)
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
        #[cfg(not(target_os = "windows"))]
        let (backend, rect, opts) = (
            crate::capture::default_backend(),
            Rect::new(
                area.x,
                area.y,
                area.x + i32::try_from(area.w).unwrap_or(i32::MAX),
                area.y + i32::try_from(area.h).unwrap_or(i32::MAX),
            ),
            CaptureOpts {
                cursor: false,
                client_area: false,
            },
        );
        let t0 = Instant::now();
        let mut prev: Option<(Vec<u8>, u32, u32)> = None;
        let mut checks = 0u32;
        let mut last_ratio = 1.0f64;
        let mut stable = false;
        // Unchanged comparisons in a row needed: one short pause in an
        // animation (a dropped frame) is not the end of it.
        let need = args
            .get("stable_checks")
            .and_then(Value::as_u64)
            .unwrap_or(2)
            .clamp(1, 20);
        let mut calm = 0u64;
        AGENT_BUSY.fetch_add(1, Ordering::SeqCst);
        let result = (|| -> Result<(), ToolError> {
            loop {
                let tick = Instant::now();
                // BGRA or RGBA: the diff treats channels alike.
                #[cfg(target_os = "windows")]
                let small = {
                    let (gw, gh) = grabber.size();
                    let px = grabber
                        .grab()
                        .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
                    crate::vdiff::shrink(px, gw, gh, SMALL)
                };
                #[cfg(not(target_os = "windows"))]
                let small = {
                    let frame = backend
                        .capture(&CaptureTarget::Region(rect), &opts)
                        .map_err(|e| err(capture_code(&e), e.to_string()))?;
                    let img = frame_image(&frame)?;
                    crate::vdiff::shrink(&img.rgba, img.w, img.h, SMALL)
                };
                checks += 1;
                if let Some((p, pw, ph)) = &prev
                    && (*pw, *ph) == (small.1, small.2)
                {
                    last_ratio = crate::vdiff::changed_ratio(p, &small.0, *pw, *ph, &ignore);
                    if last_ratio <= threshold {
                        calm += 1;
                        if calm >= need {
                            stable = true;
                            return Ok(());
                        }
                    } else {
                        calm = 0;
                    }
                }
                prev = Some(small);
                if t0.elapsed() >= timeout {
                    return Ok(());
                }
                let spent = tick.elapsed();
                if let Some(rest) = interval.checked_sub(spent) {
                    std::thread::sleep(rest);
                }
            }
        })();
        AGENT_BUSY.fetch_sub(1, Ordering::SeqCst);
        LAST_AGENT_CAPTURE.store(pixtray_store::Store::now_ms(), Ordering::SeqCst);
        result?;
        let waited = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut sc = json!({
            "stable": stable,
            "waited_ms": waited,
            "checks": checks,
            "last_change_ratio": last_ratio,
        });
        let text = if stable {
            format!("stable after {waited} ms")
        } else {
            format!(
                "still changing after {waited} ms (last change {:.2} %)",
                last_ratio * 100.0
            )
        };
        if args
            .get("capture")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let mut cargs = json!({"target": target});
            if let Some(m) = args.get("max_size") {
                cargs["max_size"] = m.clone();
            }
            let mut sub = Trace::default();
            let mut v = self.capture(client, cfg, &cargs, &mut sub)?;
            tr.bytes = sub.bytes;
            tr.redactions = sub.redactions;
            if let Some(s) = v.get("structured").cloned() {
                sc["capture"] = s;
            }
            v["structured"] = sc;
            v["text"] = json!(format!("{text}; {}", v["text"].as_str().unwrap_or("")));
            return Ok(v);
        }
        Ok(answer(text, sc, vec![], vec![]))
    }

    /// M5: what changed between two captures, boxed on the second one.
    pub(super) fn diff_captures(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        let id_a = args
            .get("a")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "a (capture_id) is required"))?;
        let id_b = args
            .get("b")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "b (capture_id) is required"))?;
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let (_, a) = self.capture_pixels(client, &policy, cfg, &red, id_a)?;
        let (path_b, b) = self.capture_pixels(client, &policy, cfg, &red, id_b)?;
        if (a.w, a.h) != (b.w, b.h) {
            return Err(err(
                "SIZE_MISMATCH",
                format!(
                    "captures differ in size ({}x{} vs {}x{}); capture the same target twice",
                    a.w, a.h, b.w, b.h
                ),
            ));
        }
        let min_area = args
            .get("min_area")
            .and_then(Value::as_u64)
            .unwrap_or(64)
            .min(u64::from(u32::MAX)) as u32;
        let max = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1568)
            .clamp(64, 8192) as u32;
        let ratio = crate::vdiff::changed_ratio(&a.rgba, &b.rgba, a.w, a.h, &[]);
        let regions = crate::vdiff::regions(&a.rgba, &b.rgba, a.w, a.h, min_area);
        let regions: Vec<_> = regions.into_iter().take(50).collect();
        let mut images = Vec::new();
        if args
            .get("include_image")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            let (masked, rcount) = self.load_masked(&path_b, cfg, &red)?;
            tr.redactions = rcount;
            #[allow(clippy::cast_precision_loss)]
            let ops: Vec<pixtray_annotate::Op> = regions
                .iter()
                .map(|r| pixtray_annotate::Op::Draw {
                    shape: pixtray_annotate::Shape::Rect {
                        rect: RectF::new(
                            r.x as f32 - 2.0,
                            r.y as f32 - 2.0,
                            r.w as f32 + 4.0,
                            r.h as f32 + 4.0,
                        ),
                        radius: 3.0,
                    },
                    style: pixtray_annotate::Style {
                        color: pixtray_annotate::Color::RED,
                        width: 3.0,
                        fill: None,
                    },
                })
                .collect();
            let boxed = pixtray_annotate::annotate(&masked, &ops)
                .map_err(|e| err("INTERNAL", e.to_string()))?;
            let (_, _, data, mime) = agent_copy(&boxed, max, "webp", 80, None)?;
            tr.bytes = data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
        }
        tr.target = Some(format!("diff {id_a} {id_b}"));
        let list: Vec<Value> = regions
            .iter()
            .map(|r| {
                json!({
                    "bbox": {"x": r.x, "y": r.y, "w": r.w, "h": r.h},
                    "score": f64::from(r.changed) / f64::from((r.w * r.h).max(1)),
                    "changed_px": r.changed,
                })
            })
            .collect();
        Ok(answer(
            format!(
                "{} changed region(s), {:.2} % of the pixels (boxed in red on b; bbox in capture pixels)",
                list.len(),
                ratio * 100.0
            ),
            json!({"changed_ratio": ratio, "regions": list, "w": b.w, "h": b.h}),
            images,
            vec![],
        ))
    }
}
