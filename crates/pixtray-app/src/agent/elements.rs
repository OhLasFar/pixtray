//! `get_ui_elements` and element lookup (C6).

// The domain modules are parts of `agent.rs` split by tool family: they
// share its imports and helpers, on every platform (cfg-gated code too).
#[allow(clippy::wildcard_imports)]
use super::*;

impl Agents {
    /// Elements of `w` (C6), cached a minute per client for element ids.
    #[cfg(target_os = "windows")]
    pub(super) fn ui_tree(
        &self,
        client: &str,
        w: &WindowInfo,
        fresh: bool,
    ) -> Result<Vec<pixtray_security::win::UiElement>, ToolError> {
        if !fresh
            && let Ok(c) = self.ui_cache.lock()
            && let Some(e) = c.get(client)
            && e.hwnd == w.hwnd
            && e.at.is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return Ok(e.items.clone());
        }
        let items = pixtray_security::win::ui_elements(w.hwnd, 12, 3000)
            .map_err(|e| err("CAPTURE_FAILED", format!("UI Automation: {e}")))?;
        if let Ok(mut c) = self.ui_cache.lock() {
            c.insert(
                client.to_string(),
                UiCache {
                    at: Some(Instant::now()),
                    hwnd: w.hwnd,
                    items: items.clone(),
                },
            );
        }
        Ok(items)
    }

    /// The element a capture target names: `element_id` from
    /// `get_ui_elements`, or `automation_id` / `name` / `control_type`, or
    /// a screen point `x`, `y` (smallest element under it).
    #[cfg(target_os = "windows")]
    pub(super) fn find_element(
        &self,
        client: &str,
        w: &WindowInfo,
        target: &Value,
    ) -> Result<pixtray_security::win::UiElement, ToolError> {
        let s = |k: &str| {
            target
                .get(k)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
        };
        if let Some(id) = s("element_id") {
            let n: usize = id
                .trim_start_matches('e')
                .parse()
                .map_err(|_| err("INVALID_ARGUMENT", "element_id looks like e12"))?;
            let items = self.ui_tree(client, w, false)?;
            let old = items.get(n).cloned().ok_or_else(|| {
                err(
                    "NOT_FOUND",
                    "unknown element_id; call get_ui_elements again",
                )
            })?;
            // Fresh bounds: one direct query when it has an AutomationId,
            // else walk the tree again.
            if !old.automation_id.is_empty()
                && let Ok(Some(e)) =
                    pixtray_security::win::find_by_automation_id(w.hwnd, &old.automation_id)
                && e.control_type == old.control_type
            {
                return Ok(e);
            }
            let now = self.ui_tree(client, w, true)?;
            return Ok(now
                .into_iter()
                .find(|e| {
                    e.automation_id == old.automation_id
                        && e.name == old.name
                        && e.control_type == old.control_type
                        && e.depth == old.depth
                })
                .unwrap_or(old));
        }
        if let Some(a) = s("automation_id")
            && let Ok(Some(e)) = pixtray_security::win::find_by_automation_id(w.hwnd, a)
            && s("control_type").is_none_or(|c| e.control_type.eq_ignore_ascii_case(c))
            && s("name").is_none_or(|n| e.name.to_lowercase().contains(&n.to_lowercase()))
        {
            return Ok(e);
        }
        let items = self.ui_tree(client, w, true)?;
        if let (Some(x), Some(y)) = (
            target.get("x").and_then(Value::as_i64),
            target.get("y").and_then(Value::as_i64),
        ) {
            let (x, y) = (i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0));
            return items
                .into_iter()
                .filter(|e| {
                    let (l, t, r, b) = e.bounds;
                    x >= l && x < r && y >= t && y < b && !e.offscreen
                })
                .min_by_key(|e| {
                    let (l, t, r, b) = e.bounds;
                    i64::from(r - l) * i64::from(b - t)
                })
                .ok_or_else(|| err("NOT_FOUND", "no UI element at this point"));
        }
        let (aid, name, ctype) = (
            s("automation_id"),
            s("name").map(str::to_lowercase),
            s("control_type"),
        );
        if aid.is_none() && name.is_none() && ctype.is_none() {
            return Err(err(
                "INVALID_ARGUMENT",
                "element target needs element_id, automation_id, name, control_type or x/y",
            ));
        }
        items
            .into_iter()
            .find(|e| {
                aid.is_none_or(|a| e.automation_id == a)
                    && name
                        .as_ref()
                        .is_none_or(|n| e.name.to_lowercase().contains(n))
                    && ctype.is_none_or(|c| e.control_type.eq_ignore_ascii_case(c))
            })
            .ok_or_else(|| err("NOT_FOUND", "no matching UI element in this window"))
    }

    /// C6 / M2: the UI elements of a window, for targeting a capture.
    #[cfg(target_os = "windows")]
    pub(super) fn get_ui_elements(&self, client: &str, cfg: &Config, args: &Value) -> ToolResult {
        let policy = Self::policy(cfg)?;
        let red = Self::redactor(cfg)?;
        let backend = crate::capture::default_backend();
        let w = Self::resolve_window(client, &policy, args, backend.as_ref())?;
        // Issue #10: a minimized window's elements sit at -32000 and
        // looked on screen; say it is minimized, like capture does.
        if w.minimized {
            return Err(err(
                "WINDOW_MINIMIZED",
                "the window is minimized: focus_window(restore=true) first",
            ));
        }
        let t0 = Instant::now();
        let items = self.ui_tree(client, &w, true)?;
        let filter = args
            .get("filter")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let ctype = args.get("control_type").and_then(Value::as_str);
        let offscreen = args
            .get("include_offscreen")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(150)
            .clamp(1, 1000) as usize;
        let list: Vec<Value> = items
            .iter()
            .enumerate()
            .filter(|(_, e)| offscreen || !e.offscreen)
            .filter(|(_, e)| ctype.is_none_or(|c| e.control_type.eq_ignore_ascii_case(c)))
            .filter(|(_, e)| {
                filter.as_ref().is_none_or(|f| {
                    e.name.to_lowercase().contains(f) || e.automation_id.to_lowercase().contains(f)
                })
            })
            .filter(|(_, e)| e.bounds.2 > e.bounds.0 && e.bounds.3 > e.bounds.1)
            .take(limit)
            .map(|(i, e)| {
                json!({
                    "element_id": format!("e{i}"),
                    "name": red.redact_text(&e.name).0,
                    "automation_id": e.automation_id,
                    "control_type": e.control_type,
                    "bounds": {"x": e.bounds.0, "y": e.bounds.1, "w": e.bounds.2 - e.bounds.0, "h": e.bounds.3 - e.bounds.1},
                    "enabled": e.enabled,
                    "offscreen": e.offscreen,
                    "depth": e.depth,
                })
            })
            .collect();
        Ok(answer(
            format!(
                "{} element(s) of {} ({} ms); capture one with target {{type: \"element\", window_id, element_id}}",
                list.len(),
                w.process,
                t0.elapsed().as_millis()
            ),
            json!({"window_id": format!("0x{:X}", w.hwnd), "elements": list}),
            vec![],
            vec![],
        ))
    }

    /// C6 / M2: UI Automation is Windows-only.
    #[cfg(not(target_os = "windows"))]
    pub(super) fn get_ui_elements(&self, client: &str, cfg: &Config, args: &Value) -> ToolResult {
        let _ = (self, client, cfg, args);
        Err(err(
            "UNSUPPORTED_ON_PLATFORM",
            "get_ui_elements needs Windows UI Automation. On Linux, list_windows and capture a window instead.",
        ))
    }
}
