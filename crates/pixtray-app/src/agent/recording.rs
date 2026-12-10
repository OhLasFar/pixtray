//! Agent recordings (M10): `start_recording`, `stop_recording`, `extract_frames`.

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
use super::args::{StartRecordingArgs, StopRecordingArgs};
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    /// Screen area for a recording target (same shapes as `capture`).
    pub(super) fn record_area(
        client: &str,
        cfg: &Config,
        target: &Value,
    ) -> Result<(pixtray_media::Area, String), ToolError> {
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let backend = crate::capture::default_backend();
        let displays = backend
            .displays()
            .map_err(|e| err("CAPTURE_FAILED", e.to_string()))?;
        let kind = target
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| err("INVALID_ARGUMENT", "target.type is required"))?;
        let (r, label) = match kind {
            "screen" => {
                let d = pick_display(&displays, target.get("display_id").and_then(Value::as_str))?;
                (d.bounds_physical, format!("screen {}", d.name))
            }
            "region" => {
                let r = region_rect(target, &displays)?;
                (r, format!("region {}x{}", r.width(), r.height()))
            }
            "window" | "focused_window" => {
                let t = if kind == "window" {
                    target.clone()
                } else {
                    json!({ "window_id": format!("0x{:X}", foreground()) })
                };
                let w = Self::resolve_window(client, &policy, &t, backend.as_ref())?;
                if w.minimized {
                    return Err(err(
                        "WINDOW_MINIMIZED",
                        "the window is minimized; call focus_window first",
                    ));
                }
                (
                    w.bounds,
                    format!("window {} ({})", w.process, red.redact_text(&w.title).0),
                )
            }
            other => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("unknown target type {other}"),
                ));
            }
        };
        // Keep the area on the desktop.
        let desk = displays
            .iter()
            .map(|d| d.bounds_physical)
            .reduce(|a, b| {
                Rect::new(
                    a.left.min(b.left),
                    a.top.min(b.top),
                    a.right.max(b.right),
                    a.bottom.max(b.bottom),
                )
            })
            .ok_or_else(|| err("CAPTURE_FAILED", "no display"))?;
        let r = r
            .intersection(&desk)
            .ok_or_else(|| err("INVALID_ARGUMENT", "the area is outside every display"))?;
        // Even sizes keep the H.264 encoder happy.
        let (w, h) = (r.width() & !1, r.height() & !1);
        if w < 16 || h < 16 {
            return Err(err("INVALID_ARGUMENT", "the area is too small to record"));
        }
        Ok((
            pixtray_media::Area {
                x: r.left,
                y: r.top,
                w: u32::try_from(w).unwrap_or(16),
                h: u32::try_from(h).unwrap_or(16),
            },
            label,
        ))
    }

    #[allow(clippy::too_many_lines)]
    #[cfg_attr(
        not(target_os = "windows"),
        allow(unused_variables, unreachable_code, unused_assignments)
    )]
    pub(super) fn start_recording(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        struct Slot<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Slot<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (self, client, cfg, args, tr, Slot(&self.starting));
            return Err(err(
                "UNSUPPORTED_ON_PLATFORM",
                "screen recording is Windows-only (no Media Foundation, no recording overlay). extract_frames can still read a GIF file.",
            ));
        }
        self.rate_check(client, cfg)?;
        if self
            .starting
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(err(
                "BUSY",
                "another recording is starting; call stop_recording first",
            ));
        }
        let _slot = Slot(&self.starting);
        if let Ok(mut recs) = self.recordings.lock() {
            recs.retain(|_, r| r.started.elapsed() < Duration::from_secs(3600));
            if recs
                .values()
                .any(|r| r.done.lock().is_ok_and(|d| d.is_none()))
            {
                return Err(err(
                    "BUSY",
                    "a recording is already running; call stop_recording first",
                ));
            }
        }
        let opts = StartRecordingArgs::parse(args)?;
        let format = opts.format();
        let kind = match format {
            "gif" => "gif",
            "mp4" | "video" => "video",
            other => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("format {other}: gif or mp4"),
                ));
            }
        };
        let cap = if kind == "gif" { 60 } else { 120 };
        let secs = opts.max_duration_s(cap);
        let target = opts.target();
        let (area, label) = Self::record_area(client, cfg, &target)?;
        tr.target = Some(format!("record {label}"));
        // Sound (#27): MP4 only, a microphone set by the user, and its own
        // permission, so "always record" never implies "always listen".
        let audio = opts.audio();
        if audio {
            if kind != "video" {
                return Err(err("INVALID_ARGUMENT", "audio needs format mp4"));
            }
            if cfg.recording.microphone.is_empty() {
                return Err(err(
                    "DENIED_BY_POLICY",
                    "no microphone is set in PixTray > Recording; ask the user to choose one, or record without audio",
                ));
            }
            self.consent(
                cfg,
                &format!("{client}:record_audio"),
                crate::i18n::t("PixTray: microphone"),
                &crate::i18n::tf(
                    "“{}” wants to record the sound of your microphone along with the screen ({}, up to {} s).",
                    &[&client, &label, &secs],
                ),
                [
                    crate::i18n::t("Record with the microphone"),
                    crate::i18n::t("Always let this agent record the microphone"),
                ],
            )?;
            tr.target = Some(format!("record {label} with microphone"));
        }
        self.consent(
            cfg,
            &format!("{client}:record"),
            crate::i18n::t("PixTray: recording"),
            &crate::i18n::tf(
                "“{}” wants to record {} for up to {} s. A pink frame shows the area; click Stop or press Esc to end it.",
                &[&client, &label, &secs],
            ),
            [
                crate::i18n::t("Record this area"),
                crate::i18n::t("Always let this agent record the screen"),
            ],
        )?;
        let id = pixtray_store::Store::new_id();
        let stop_file = std::env::temp_dir().join(format!("pixtray-stop-{id}"));
        let _ = std::fs::remove_file(&stop_file);
        let exe = std::env::current_exe().map_err(|e| err("INTERNAL", e.to_string()))?;
        let mut child = crate::child(&exe)
            .args([
                "record",
                "--kind",
                kind,
                "--area",
                &format!("{},{},{},{}", area.x, area.y, area.w, area.h),
                "--agent",
                client,
                "--max-secs",
                &secs.to_string(),
                "--stop-file",
            ])
            .arg(&stop_file)
            .args(audio.then_some("--audio"))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| err("INTERNAL", format!("cannot start the recorder: {e}")))?;
        let done: Arc<Mutex<Option<Result<Value, String>>>> = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&done);
        AGENT_BUSY.fetch_add(1, Ordering::SeqCst);
        LAST_AGENT_CAPTURE.store(pixtray_store::Store::now_ms(), Ordering::SeqCst);
        std::thread::spawn(move || {
            let out = child.stdout.take().map(|mut s| {
                let mut b = String::new();
                let _ = std::io::Read::read_to_string(&mut s, &mut b);
                b
            });
            let errs = child.stderr.take().map(|mut s| {
                let mut b = String::new();
                let _ = std::io::Read::read_to_string(&mut s, &mut b);
                b
            });
            let status = child.wait();
            AGENT_BUSY.fetch_sub(1, Ordering::SeqCst);
            let line = out
                .unwrap_or_default()
                .lines()
                .rev()
                .find(|l| l.trim_start().starts_with('{'))
                .map(str::to_string);
            let res = match (status, line) {
                (Ok(s), Some(l)) if s.success() => {
                    serde_json::from_str::<Value>(&l).map_err(|e| e.to_string())
                }
                _ => Err(errs
                    .unwrap_or_default()
                    .lines()
                    .last()
                    .unwrap_or("the recorder stopped without a file")
                    .to_string()),
            };
            if let Ok(mut d) = slot.lock() {
                *d = Some(res);
            }
        });
        if let Ok(mut recs) = self.recordings.lock() {
            recs.insert(
                id.clone(),
                AgentRec {
                    client: client.to_string(),
                    conn: CONNECTION.with(std::cell::Cell::get),
                    stop_file,
                    started: Instant::now(),
                    done,
                },
            );
        }
        Ok(answer(
            format!(
                "recording {id} started ({label}, at most {secs} s). Call stop_recording when the interaction is done."
            ),
            json!({
                "recording_id": id,
                "max_duration_s": secs,
                "format": if kind == "gif" { "gif" } else { "mp4" },
                "audio": audio,
                "area": {"x": area.x, "y": area.y, "w": area.w, "h": area.h},
            }),
            vec![],
            vec![],
        ))
    }

    #[cfg_attr(
        not(target_os = "windows"),
        allow(unused_variables, unreachable_code, unused_assignments)
    )]
    pub(super) fn stop_recording(&self, client: &str, args: &Value, tr: &mut Trace) -> ToolResult {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (self, client, args, tr);
            return Err(err(
                "UNSUPPORTED_ON_PLATFORM",
                "screen recording is Windows-only",
            ));
        }
        let opts = StopRecordingArgs::parse(args)?;
        let id = opts.recording_id()?;
        let (stop_file, done) = {
            let recs = self
                .recordings
                .lock()
                .map_err(|_| err("INTERNAL", "recordings lock"))?;
            let r = recs
                .get(id)
                .filter(|r| r.client == client)
                .ok_or_else(|| err("NOT_FOUND", "no such recording"))?;
            (r.stop_file.clone(), Arc::clone(&r.done))
        };
        let _ = std::fs::write(&stop_file, b"stop");
        let t0 = Instant::now();
        let res = loop {
            if let Some(r) = done.lock().ok().and_then(|d| d.clone()) {
                break r;
            }
            if t0.elapsed() > Duration::from_secs(60) {
                return Err(err("TIMEOUT", "the recorder did not finish in time"));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let _ = std::fs::remove_file(&stop_file);
        if let Ok(mut recs) = self.recordings.lock() {
            recs.remove(id);
        }
        let v = res.map_err(|e| err("CAPTURE_FAILED", e))?;
        tr.target = Some(format!("recording {id}"));
        let path = v
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok(answer(
            format!(
                "recording saved: {} frames, {} ms. Call extract_frames with capture_id {} to look at it.",
                v.get("frames").and_then(Value::as_u64).unwrap_or(0),
                v.get("duration_ms").and_then(Value::as_u64).unwrap_or(0),
                v.get("capture_id").and_then(Value::as_str).unwrap_or("?"),
            ),
            v,
            vec![],
            vec![link(Path::new(&path), mime_for(Path::new(&path)))],
        ))
    }

    #[allow(clippy::too_many_lines)]
    pub(super) fn extract_frames(
        &self,
        client: &str,
        cfg: &Config,
        args: &Value,
        tr: &mut Trace,
    ) -> ToolResult {
        use pixtray_media::keyframes::{Pick, choose, signature};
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
        let canon = c
            .path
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
        let ext = canon
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ext != "gif" && ext != "mp4" {
            return Err(err(
                "INVALID_ARGUMENT",
                "extract_frames works on GIF and MP4 recordings; use get_capture for images",
            ));
        }
        let max = args
            .get("max_frames")
            .and_then(Value::as_u64)
            .unwrap_or(6)
            .clamp(1, 16) as usize;
        let size = args
            .get("max_size")
            .and_then(Value::as_u64)
            .unwrap_or(1280)
            .clamp(128, 1920) as u32;
        let pick = match args.get("mode").and_then(Value::as_str).unwrap_or("scene") {
            "scene" => Pick::Scene,
            "every_n" => {
                let n = args
                    .get("n")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.1, 600.0);
                Pick::Every(Duration::from_secs_f64(n))
            }
            "timestamps" => Pick::At(
                args.get("timestamps_ms")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_u64)
                            .map(Duration::from_millis)
                            .collect()
                    })
                    .filter(|v: &Vec<Duration>| !v.is_empty())
                    .ok_or_else(|| {
                        err(
                            "INVALID_ARGUMENT",
                            "timestamps_ms is required for mode timestamps",
                        )
                    })?,
            ),
            other => {
                return Err(err(
                    "INVALID_ARGUMENT",
                    format!("mode {other}: scene, every_n or timestamps"),
                ));
            }
        };
        let step = Duration::from_millis(250);
        let (mut times, mut sigs) = (Vec::new(), Vec::new());
        pixtray_media::frames::for_each(&canon, step, &mut |t, w, h, rgba| {
            times.push(t);
            sigs.push(signature(rgba, w, h));
            times.len() < 20_000
        })
        .map_err(|e| err("INTERNAL", format!("cannot read the recording: {e}")))?;
        let keep = choose(&times, &sigs, &pick, max);
        let mut frames: Vec<(Duration, Image)> = Vec::new();
        let mut i = 0usize;
        let mut decode_err = None;
        pixtray_media::frames::for_each(&canon, step, &mut |t, w, h, rgba| {
            if keep.binary_search(&i).is_ok() {
                match Image::new(w, h, rgba.to_vec()) {
                    Ok(img) => frames.push((t, img)),
                    Err(e) => decode_err = Some(e.to_string()),
                }
            }
            i += 1;
            frames.len() < keep.len()
        })
        .map_err(|e| err("INTERNAL", format!("cannot read the recording: {e}")))?;
        if let Some(e) = decode_err {
            return Err(err("INTERNAL", e));
        }
        let save = args.get("save").and_then(Value::as_bool).unwrap_or(false);
        let mut images = Vec::new();
        let mut list = Vec::new();
        let mut redactions = 0u32;
        let mut bytes = 0u64;
        for (t, mut img) in frames {
            if cfg.security.redact.enabled {
                let mut r = Vec::new();
                ocr_redact(&mut img, cfg, &red, &mut r).map_err(access::redaction_failed)?;
                redactions += u32::try_from(r.len()).unwrap_or(0);
            }
            let ms = u64::try_from(t.as_millis()).unwrap_or(u64::MAX);
            let mut entry = json!({"t_ms": ms, "w": img.w, "h": img.h});
            if save {
                let p = self
                    .store()?
                    .captures_dir()
                    .join(format!("frame-{id}-{ms}.png"));
                if image::RgbaImage::from_raw(img.w, img.h, img.rgba.clone())
                    .is_some_and(|b| b.save(&p).is_ok())
                {
                    let cid = self
                        .store()?
                        .insert_capture(&pixtray_store::NewCapture {
                            kind: pixtray_store::CaptureKind::Image,
                            path: p.clone(),
                            w: Some(img.w),
                            h: Some(img.h),
                            source: pixtray_store::Source::Agent(client.to_string()),
                            size_bytes: std::fs::metadata(&p).ok().map(|m| m.len()),
                            // Key frames keep the recording's window, so
                            // the policy still applies to them (SEC-04).
                            window_title: c.window_title.clone(),
                            window_process: c.window_process.clone(),
                            ..Default::default()
                        })
                        .ok();
                    entry["capture_id"] = json!(cid);
                    entry["path"] = json!(p.display().to_string());
                }
            }
            let (_, _, data, mime) = agent_copy(&img, size, "webp", 80, None)?;
            bytes += data.len() as u64;
            images.push(json!({"data": data, "mime": mime}));
            list.push(entry);
        }
        tr.target = Some(format!("frames of {id}"));
        tr.redactions = redactions;
        tr.bytes = bytes;
        let total = times
            .last()
            .map_or(0, |t| u64::try_from(t.as_millis()).unwrap_or(0));
        Ok(answer(
            format!(
                "{} frame(s) of {} ms (in order; t_ms in structuredContent)",
                list.len(),
                total
            ),
            json!({"capture_id": id, "duration_ms": total, "frames": list}),
            images,
            vec![],
        ))
    }
}
