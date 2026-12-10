//! Annotation editor window (A2-A10 UI). Windows-only for MVP.
//!
//! Native winit window presented through softbuffer. Every pixel of the
//! canvas comes from `pixtray-annotate`: committed objects are rendered
//! once per change at full resolution (the export path), then scaled to
//! the view; the shape being drawn is previewed in view coordinates with
//! the same `draw_object` routine. Capture pixels never leave the process.
//!
//! Keyboard (A9): V select, P pen, H highlighter, X eraser, R rect,
//! E ellipse, L line, A arrow, T text, B blur, K pixelate, M mask,
//! N step, C crop; 1-8 palette, 9 custom colour, F fill, [ ] width;
//! Ctrl+Z/Y undo/redo, Ctrl+C copy image, Ctrl+Shift+C copy path,
//! Ctrl+S save, Ctrl+Shift+S save as, Ctrl+B add to bundle,
//! Ctrl+Enter send to agent, Ctrl+Shift+M copy steps as Markdown,
//! Ctrl+R rotate, Ctrl+Shift+R mirror, Ctrl+0 fit, Ctrl+wheel zoom,
//! Del delete selection, Esc cancel / close.

use std::path::{Path, PathBuf};

/// What to open.
#[derive(Debug, Clone)]
pub struct EditorArgs {
    /// Capture image (PNG).
    pub image: PathBuf,
    /// Capture top-left on the virtual desktop (A6 screen coordinates).
    pub origin: (i32, i32),
}

/// Sidecar document path next to a capture: `shot.png` -> `shot.pixtray.json`.
pub fn doc_path(image: &Path) -> PathBuf {
    pixtray_store::annotation_doc(image)
}

/// Annotated export path: `shot.png` -> `shot-annot.png`.
pub fn annotated_path(image: &Path) -> PathBuf {
    crate::annot_link::default_copy(image)
}

/// Last tool + style, remembered across sessions (A9).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Tool key letter.
    pub tool: char,
    /// Stroke colour.
    pub color: String,
    /// Custom palette slot.
    pub custom: String,
    /// Stroke width.
    pub width: f32,
    /// Fill rect/ellipse.
    pub fill: bool,
    /// Copy the image to the clipboard after each change (A10).
    pub auto_copy: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            tool: 'a',
            color: "#E53935".into(),
            custom: "#00BCD4".into(),
            width: 4.0,
            fill: false,
            auto_copy: false,
        }
    }
}

impl Prefs {
    fn path() -> Option<PathBuf> {
        pixtray_store::default_root()
            .ok()
            .map(|r| r.join("editor.json"))
    }

    /// Load, falling back to defaults.
    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Persist (best-effort).
    pub fn save(&self) {
        if let (Some(p), Ok(b)) = (Self::path(), serde_json::to_vec_pretty(self)) {
            let _ = std::fs::write(p, b);
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::run;

/// Off-Windows: no editor window in the MVP.
#[cfg(not(target_os = "windows"))]
pub fn run(_args: EditorArgs) -> Result<(), String> {
    Err("annotation editor window is Windows-only for MVP".into())
}

#[cfg(target_os = "windows")]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::struct_excessive_bools
)]
mod imp {
    use super::{EditorArgs, Prefs, annotated_path, doc_path};
    use crate::i18n::t as tr;
    use crate::i18n::{t, tf};
    use pixtray_annotate::{
        ArrowStyle, Color, Document, Editor, Image, Object, PALETTE, Pt, RectF, Shape, Style,
        Transform, geom, render, render_layers,
    };
    use std::num::NonZeroU32;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::time::{Duration, Instant};
    use tiny_skia::{
        FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform as Tf,
    };
    use winit::application::ApplicationHandler;
    use winit::dpi::{LogicalSize, PhysicalPosition};
    use winit::event::{
        ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent,
    };
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
    use winit::window::{Window, WindowId};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Tool {
        Select,
        Pen,
        Highlighter,
        Eraser,
        Rect,
        Ellipse,
        Line,
        Arrow,
        Text,
        Blur,
        Pixelate,
        Redact,
        Step,
        Crop,
    }

    const TOOLS: [(Tool, char, &str); 14] = [
        (Tool::Select, 'v', "Select"),
        (Tool::Pen, 'p', "Pen"),
        (Tool::Highlighter, 'h', "Highlighter"),
        (Tool::Eraser, 'x', "Eraser"),
        (Tool::Rect, 'r', "Rectangle"),
        (Tool::Ellipse, 'e', "Ellipse"),
        (Tool::Line, 'l', "Line"),
        (Tool::Arrow, 'a', "Arrow"),
        (Tool::Text, 't', "Text"),
        (Tool::Blur, 'b', "Blur"),
        (Tool::Pixelate, 'k', "Pixelate"),
        (Tool::Redact, 'm', "Redact"),
        (Tool::Step, 'n', "Step"),
        (Tool::Crop, 'c', "Crop"),
    ];

    fn tool_for_key(c: char) -> Option<Tool> {
        TOOLS.iter().find(|t| t.1 == c).map(|t| t.0)
    }

    fn key_for_tool(tool: Tool) -> char {
        TOOLS.iter().find(|t| t.0 == tool).map_or('a', |t| t.1)
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Action {
        Tool(Tool),
        Color(usize),
        Custom,
        Fill,
        WidthDown,
        WidthUp,
        Undo,
        Redo,
        Rotate,
        Mirror,
        Resize,
        CopyImage,
        CopyPath,
        Save,
        SaveAs,
        Bundle,
        Agent,
        AutoCopy,
    }

    struct Button {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        action: Action,
        label: String,
        hint: String,
    }

    enum Drag {
        Draw {
            start: Pt,
            pts: Vec<Pt>,
            press: Vec<f32>,
        },
        Move {
            start: Pt,
            orig: Object,
        },
        Resize {
            corner: usize,
            orig: Object,
            bounds: RectF,
        },
        Pan {
            start: (f32, f32),
            pan0: (f32, f32),
        },
        Erase {
            count: usize,
        },
    }

    struct TextEdit {
        /// Object being edited (already allocated id).
        obj: Object,
        /// Edits the step comment instead of a text label.
        comment: bool,
        /// Existing object (None = new).
        existed: bool,
    }

    struct Theme {
        bar: [u8; 3],
        button: [u8; 3],
        active: [u8; 3],
        text: [u8; 4],
        canvas: [u8; 3],
    }

    const LIGHT: Theme = Theme {
        bar: [243, 243, 243],
        button: [255, 255, 255],
        active: [204, 228, 247],
        text: [32, 32, 32, 255],
        canvas: [210, 210, 210],
    };
    const DARK: Theme = Theme {
        bar: [32, 32, 32],
        button: [52, 52, 52],
        active: [0, 90, 158],
        text: [240, 240, 240, 255],
        canvas: [24, 24, 24],
    };

    /// Copy `src` rows into `dst` at row `y0` (both opaque, same width or
    /// narrower): a plain memcpy instead of a tiny-skia blend.
    fn blit(dst: &mut Pixmap, src: &Pixmap, y0: u32) {
        let dw = dst.width() as usize * 4;
        let sw = src.width() as usize * 4;
        let n = dw.min(sw);
        let rows = (src.height()).min(dst.height().saturating_sub(y0)) as usize;
        let (d, s) = (dst.data_mut(), src.data());
        for r in 0..rows {
            let di = (y0 as usize + r) * dw;
            d[di..di + n].copy_from_slice(&s[r * sw..r * sw + n]);
        }
    }

    struct Ui {
        window: Rc<Window>,
        surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
        _ctx: softbuffer::Context<Rc<Window>>,
    }

    struct App {
        args: EditorArgs,
        src: Image,
        ed: Editor,
        saved_rev: u64,
        copied_rev: u64,
        ui: Option<Ui>,
        layers: Option<Pixmap>,
        layers_key: (u64, Option<u64>),
        /// Layers scaled to the current zoom / pan / canvas size (+ crop
        /// dim): rebuilt only when one of those changes, so a mouse move
        /// costs one copy plus the live preview.
        view: Option<Pixmap>,
        view_key: [u64; 6],
        /// Toolbar and status bar rendered once per change: text shaping
        /// is the expensive part, not the pixels.
        bar_cache: Option<(u64, Pixmap)>,
        status_cache: Option<(u64, Pixmap)>,
        prefs: Prefs,
        tool: Tool,
        style: Style,
        zoom: f32,
        pan: (f32, f32),
        fitted: bool,
        cursor: (f32, f32),
        mods: ModifiersState,
        drag: Option<Drag>,
        selected: Option<u64>,
        text: Option<TextEdit>,
        status: (String, Instant),
        auto_copy_due: Option<Instant>,
        last_click: Option<(Instant, (f32, f32))>,
        touch_active: bool,
        hover_hint: String,
        theme: &'static Theme,
        sf: f32,
        exit: bool,
        last_export: Option<PathBuf>,
    }

    /// Run the editor until the window closes.
    pub fn run(args: EditorArgs) -> Result<(), String> {
        let bytes = std::fs::read(&args.image)
            .map_err(|e| format!("lecture {}: {e}", args.image.display()))?;
        let src = Image::decode_png(&bytes).map_err(|e| e.to_string())?;
        // Reopen a saved document when it matches this image.
        let doc = std::fs::read_to_string(doc_path(&args.image))
            .ok()
            .and_then(|s| Document::from_json(&s).ok())
            .filter(|d| d.source.w == src.w && d.source.h == src.h)
            .unwrap_or_else(|| {
                let mut d = Document::new(src.w, src.h);
                d.source.file = Some(args.image.display().to_string());
                d.source.sha256 = Some(pixtray_bundle::sha256_hex(&bytes));
                d.source.origin = args.origin;
                d
            });
        let prefs = Prefs::load();
        let style = Style {
            color: Color::parse_hex(&prefs.color).unwrap_or(Color::RED),
            width: prefs.width.clamp(1.0, 40.0),
            fill: None,
        };
        let tool = tool_for_key(prefs.tool).unwrap_or(Tool::Arrow);
        let mut app = App {
            args,
            src,
            ed: Editor::new(doc),
            saved_rev: 0,
            copied_rev: 0,
            ui: None,
            layers: None,
            layers_key: (u64::MAX, None),
            view: None,
            view_key: [u64::MAX; 6],
            bar_cache: None,
            status_cache: None,
            prefs,
            tool,
            style,
            zoom: 1.0,
            pan: (0.0, 0.0),
            fitted: false,
            cursor: (0.0, 0.0),
            mods: ModifiersState::empty(),
            drag: None,
            selected: None,
            text: None,
            status: (String::new(), Instant::now()),
            auto_copy_due: None,
            last_click: None,
            touch_active: false,
            hover_hint: String::new(),
            theme: if crate::win_ui::system_light_theme() {
                &LIGHT
            } else {
                &DARK
            },
            sf: 1.0,
            exit: false,
            last_export: None,
        };
        let el = EventLoop::new().map_err(|e| e.to_string())?;
        el.run_app(&mut app).map_err(|e| e.to_string())?;
        app.prefs.tool = key_for_tool(app.tool);
        app.prefs.color = app.style.color.to_hex();
        app.prefs.width = app.style.width;
        app.prefs.save();
        Ok(())
    }

    fn sk(c: [u8; 3]) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color_rgba8(c[0], c[1], c[2], 255);
        p.anti_alias = true;
        p
    }

    fn rrect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        pb.move_to(x + r, y);
        pb.line_to(x + w - r, y);
        pb.quad_to(x + w, y, x + w, y + r);
        pb.line_to(x + w, y + h - r);
        pb.quad_to(x + w, y + h, x + w - r, y + h);
        pb.line_to(x + r, y + h);
        pb.quad_to(x, y + h, x, y + h - r);
        pb.line_to(x, y + r);
        pb.quad_to(x, y, x + r, y);
        pb.close();
        pb.finish()
    }

    impl App {
        fn bar_h(&self) -> f32 {
            let pad = 6.0 * self.sf;
            self.buttons()
                .iter()
                .map(|b| b.y + b.h)
                .fold(0.0f32, f32::max)
                + pad
        }

        fn window_w(&self) -> f32 {
            self.ui
                .as_ref()
                .map_or(1200.0, |u| u.window.inner_size().width as f32)
        }

        fn status_h(&self) -> f32 {
            26.0 * self.sf
        }

        fn canvas_size(&self) -> (f32, f32) {
            let Some(ui) = &self.ui else {
                return (1.0, 1.0);
            };
            let s = ui.window.inner_size();
            (
                s.width as f32,
                (s.height as f32 - self.bar_h() - self.status_h()).max(1.0),
            )
        }

        fn fit(&mut self) {
            let (cw, ch) = self.canvas_size();
            let (iw, ih) = (self.src.w as f32, self.src.h as f32);
            let fit = (cw / iw).min(ch / ih);
            self.zoom = if fit >= 1.0 { 1.0 } else { fit * 0.98 };
            self.pan = ((cw - iw * self.zoom) / 2.0, (ch - ih * self.zoom) / 2.0);
        }

        fn to_img(&self, p: (f32, f32)) -> Pt {
            Pt::new(
                (p.0 - self.pan.0) / self.zoom,
                (p.1 - self.bar_h() - self.pan.1) / self.zoom,
            )
        }

        fn say(&mut self, msg: impl Into<String>) {
            self.status = (msg.into(), Instant::now());
        }

        fn request_redraw(&self) {
            if let Some(ui) = &self.ui {
                ui.window.request_redraw();
            }
        }

        fn hidden_id(&self) -> Option<u64> {
            if let Some(t) = &self.text {
                return Some(t.obj.id);
            }
            match &self.drag {
                Some(Drag::Move { orig, .. } | Drag::Resize { orig, .. }) => Some(orig.id),
                _ => None,
            }
        }

        fn ensure_layers(&mut self) {
            let key = (self.ed.revision(), self.hidden_id());
            if self.layers.is_some() && self.layers_key == key {
                return;
            }
            let mut doc = self.ed.doc().clone();
            if let Some(h) = key.1 {
                doc.objects.retain(|o| o.id != h);
            }
            match render_layers(&doc, &self.src) {
                Ok(pm) => {
                    self.layers = Some(pm);
                    self.layers_key = key;
                }
                Err(e) => tracing::error!("render: {e}"),
            }
        }

        // ----- toolbar ------------------------------------------------

        fn buttons(&self) -> Vec<Button> {
            let sf = self.sf;
            let (h, gap, pad) = (30.0 * sf, 4.0 * sf, 6.0 * sf);
            let max_x = self.window_w() - pad;
            let mut out: Vec<Button> = Vec::new();
            let (mut x, mut y) = (pad, pad);
            let mut place =
                |w: f32, action: Action, label: String, hint: String, new_group: bool| {
                    if new_group && x > pad {
                        x += gap * 2.0;
                    }
                    if x + w > max_x && x > pad {
                        x = pad;
                        y += h + gap;
                    }
                    out.push(Button {
                        x,
                        y,
                        w,
                        h,
                        action,
                        label,
                        hint,
                    });
                    x += w + gap;
                };
            let text_w = |label: &str| (label.chars().count() as f32 * 7.0 + 14.0) * sf;
            for (tool, key, name) in TOOLS {
                let name = t(name);
                let label = format!("{} {}", key.to_ascii_uppercase(), name);
                place(
                    text_w(&label),
                    Action::Tool(tool),
                    label,
                    format!("{name} ({})", key.to_ascii_uppercase()),
                    false,
                );
            }
            // Second group starts on a new row when the tools filled one.
            for i in 0..PALETTE.len() {
                place(
                    h,
                    Action::Color(i),
                    String::new(),
                    tf("Colour {} ({})", &[&(i + 1), &(i + 1)]),
                    i == 0,
                );
            }
            place(
                h,
                Action::Custom,
                String::new(),
                t("Custom colour (9)").into(),
                false,
            );
            let actions: [(Action, &str, &str); 15] = [
                (Action::Fill, "Fill", "Fill rectangle / ellipse (F)"),
                (Action::WidthDown, "−", "Width − ([)"),
                (Action::WidthUp, "+", "Width + (])"),
                (Action::Undo, "Undo", "Undo (Ctrl+Z)"),
                (Action::Redo, "Redo", "Redo (Ctrl+Y)"),
                (Action::Rotate, "↻ 90°", "Rotate 90° (Ctrl+R)"),
                (
                    Action::Mirror,
                    "Mirror",
                    "Mirror horizontally (Ctrl+Shift+R)",
                ),
                (Action::Resize, "Size", "Resize 100/75/50/25 %"),
                (Action::CopyImage, "Copy", "Copy the image (Ctrl+C)"),
                (Action::CopyPath, "Path", "Copy the path (Ctrl+Shift+C)"),
                (Action::Save, "Save", "Save next to the capture (Ctrl+S)"),
                (Action::SaveAs, "Save as", "Save as (Ctrl+Shift+S)"),
                (
                    Action::Bundle,
                    "Bundle",
                    "Add to the active bundle (Ctrl+B)",
                ),
                (
                    Action::Agent,
                    "Agent",
                    "Send to the agent: bundle + reference (Ctrl+Enter)",
                ),
                (Action::AutoCopy, "Auto copy", "Copy on every change"),
            ];
            for (i, (action, label, hint)) in actions.into_iter().enumerate() {
                let (label, hint) = (t(label), t(hint));
                place(text_w(label), action, label.into(), hint.into(), i == 0);
            }
            out
        }

        fn button_active(&self, a: Action) -> bool {
            match a {
                Action::Tool(t) => t == self.tool,
                Action::Color(i) => PALETTE[i] == self.style.color,
                Action::Custom => Color::parse_hex(&self.prefs.custom) == Some(self.style.color),
                Action::Fill => self.prefs.fill,
                Action::AutoCopy => self.prefs.auto_copy,
                _ => false,
            }
        }

        fn draw_bar(&self, pm: &mut Pixmap) {
            let th = self.theme;
            let (w, bar) = (pm.width() as f32, self.bar_h());
            if let Some(r) = tiny_skia::Rect::from_xywh(0.0, 0.0, w, bar) {
                pm.fill_rect(r, &sk(th.bar), Tf::identity(), None);
            }
            let (pw, ph) = (pm.width(), pm.height());
            for b in self.buttons() {
                let bg = if self.button_active(b.action) {
                    th.active
                } else {
                    th.button
                };
                if let Some(p) = rrect(b.x, b.y, b.w, b.h, 5.0 * self.sf) {
                    pm.fill_path(&p, &sk(bg), FillRule::Winding, Tf::identity(), None);
                }
                let swatch = match b.action {
                    Action::Color(i) => Some(PALETTE[i]),
                    Action::Custom => Color::parse_hex(&self.prefs.custom),
                    _ => None,
                };
                if let Some(c) = swatch {
                    let r = b.h * 0.32;
                    if let Some(circle) =
                        PathBuilder::from_circle(b.x + b.w / 2.0, b.y + b.h / 2.0, r)
                    {
                        pm.fill_path(
                            &circle,
                            &sk([c.r, c.g, c.b]),
                            FillRule::Winding,
                            Tf::identity(),
                            None,
                        );
                        let st = Stroke {
                            width: 1.0,
                            ..Stroke::default()
                        };
                        pm.stroke_path(&circle, &sk([128, 128, 128]), &st, Tf::identity(), None);
                    }
                    continue;
                }
                let size = 12.5 * self.sf;
                let (tw, tht) = pixtray_annotate::text::measure(&b.label, size, false);
                pixtray_annotate::text::draw(
                    pm.data_mut(),
                    pw,
                    ph,
                    b.x + (b.w - tw) / 2.0,
                    b.y + (b.h - tht) / 2.0,
                    &b.label,
                    size,
                    false,
                    th.text,
                );
            }
        }

        /// Toolbar and status bar from their caches (re-rendered only when
        /// what they show changes).
        fn draw_chrome(&mut self, pm: &mut Pixmap) {
            use std::hash::{Hash, Hasher};
            let w = pm.width();
            let bar_h = self.bar_h().max(1.0) as u32;
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            w.hash(&mut hs);
            self.sf.to_bits().hash(&mut hs);
            self.prefs.custom.hash(&mut hs);
            for b in self.buttons() {
                (b.x.to_bits(), b.y.to_bits(), b.w.to_bits(), b.h.to_bits()).hash(&mut hs);
                b.label.hash(&mut hs);
                self.button_active(b.action).hash(&mut hs);
            }
            let key = hs.finish();
            if self.bar_cache.as_ref().is_none_or(|(k, _)| *k != key) {
                self.bar_cache = Pixmap::new(w, bar_h).map(|mut p| {
                    self.draw_bar(&mut p);
                    (key, p)
                });
            }
            if let Some((_, p)) = &self.bar_cache {
                blit(pm, p, 0);
            }
            let st_h = self.status_h().max(1.0) as u32;
            let msg = self.status_text();
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            (w, st_h, &msg).hash(&mut hs);
            let key = hs.finish();
            if self.status_cache.as_ref().is_none_or(|(k, _)| *k != key) {
                self.status_cache = Pixmap::new(w, st_h).map(|mut p| {
                    self.draw_status(&mut p, &msg);
                    (key, p)
                });
            }
            if let Some((_, p)) = &self.status_cache {
                blit(pm, p, pm.height().saturating_sub(st_h));
            }
        }

        fn draw_status(&self, pm: &mut Pixmap, msg: &str) {
            let th = self.theme;
            let (w, h) = (pm.width() as f32, pm.height() as f32);
            let top = h - self.status_h();
            if let Some(r) = tiny_skia::Rect::from_xywh(0.0, top, w, self.status_h()) {
                pm.fill_rect(r, &sk(th.bar), Tf::identity(), None);
            }
            let (pw, ph) = (pm.width(), pm.height());
            pixtray_annotate::text::draw(
                pm.data_mut(),
                pw,
                ph,
                8.0 * self.sf,
                top + 5.0 * self.sf,
                msg,
                12.0 * self.sf,
                false,
                th.text,
            );
        }

        fn status_text(&self) -> String {
            let (ow, oh) = self.ed.doc().output_size();
            let t = &self.ed.doc().transform;
            let mut msg = format!(
                "{}×{} → {}×{}{}{} · {:.0} % · {} {:.0}",
                self.src.w,
                self.src.h,
                ow,
                oh,
                if t.rotate.is_multiple_of(4) {
                    String::new()
                } else {
                    format!(" · rot {}°", u32::from(t.rotate % 4) * 90)
                },
                if t.flip_h { tr(" · mirror") } else { "" },
                self.zoom * 100.0,
                tr("width"),
                self.style.width,
            );
            // Image-pixel coordinates (same space as the MCP
            // `annotate_capture` tool): where the pointer is, and the box
            // being drawn.
            let cur = self.to_img(self.cursor);
            if (0.0..=self.src.w as f32).contains(&cur.x)
                && (0.0..=self.src.h as f32).contains(&cur.y)
            {
                let mut at = format!("x {:.0}, y {:.0}", cur.x, cur.y);
                if let Some(Drag::Draw { start, .. }) = &self.drag {
                    at = format!(
                        "{} {:.0},{:.0} · {:.0}×{:.0}",
                        tr("from"),
                        start.x.min(cur.x),
                        start.y.min(cur.y),
                        (cur.x - start.x).abs(),
                        (cur.y - start.y).abs()
                    );
                }
                msg = format!("{at} · {msg}");
            }
            if self.text.is_some() {
                msg.push_str(tr(" · typing: Enter = new line, Esc / click = done"));
            } else if !self.hover_hint.is_empty() {
                msg = format!("{} · {msg}", self.hover_hint);
            }
            if self.status.1.elapsed() < Duration::from_secs(5) && !self.status.0.is_empty() {
                msg = format!("{} · {msg}", self.status.0);
            }
            if self.ed.revision() != self.saved_rev {
                msg.push_str(tr(" · modified"));
            }
            msg
        }

        /// Object geometry mapped to view (canvas) pixels for previews.
        fn to_view(&self, obj: &Object) -> Object {
            let mut o = obj.clone();
            let from = RectF::new(0.0, 0.0, self.src.w as f32, self.src.h as f32);
            let to = RectF::new(
                self.pan.0,
                self.pan.1,
                self.src.w as f32 * self.zoom,
                self.src.h as f32 * self.zoom,
            );
            o.shape.remap(&from, &to);
            o.style.width *= self.zoom;
            if let Shape::Text { size, .. } = &mut o.shape {
                *size *= self.zoom;
            }
            o
        }

        /// Zoomed layers + crop frame, cached until zoom, pan, size or the
        /// document change.
        fn view_pixmap(&mut self) -> Option<Pixmap> {
            self.ensure_layers();
            let (cw, ch) = self.canvas_size();
            let key = [
                self.layers_key.0,
                self.layers_key.1.unwrap_or(u64::MAX),
                u64::from(self.zoom.to_bits()),
                (u64::from(self.pan.0.to_bits()) << 32) | u64::from(self.pan.1.to_bits()),
                ((cw.max(1.0) as u64) << 32) | (ch.max(1.0) as u64),
                u64::from(self.theme.canvas[0]),
            ];
            if self.view.is_none() || self.view_key != key {
                self.view = self.build_view(cw, ch);
                self.view_key = key;
            }
            self.view.clone()
        }

        fn build_view(&self, cw: f32, ch: f32) -> Option<Pixmap> {
            let mut canvas = Pixmap::new(cw.max(1.0) as u32, ch.max(1.0) as u32)?;
            canvas.fill(tiny_skia::Color::from_rgba8(
                self.theme.canvas[0],
                self.theme.canvas[1],
                self.theme.canvas[2],
                255,
            ));
            if let Some(layers) = &self.layers {
                let paint = PixmapPaint {
                    quality: if self.zoom >= 1.0 {
                        FilterQuality::Nearest
                    } else {
                        FilterQuality::Bilinear
                    },
                    ..PixmapPaint::default()
                };
                let tf = Tf::from_row(self.zoom, 0.0, 0.0, self.zoom, self.pan.0, self.pan.1);
                canvas.draw_pixmap(0, 0, layers.as_ref(), &paint, tf, None);
            }
            // Crop frame: dim outside.
            if let Some(c) = self.ed.doc().transform.crop {
                let v = self.view_rect(&c);
                let mut dim = Paint::default();
                dim.set_color_rgba8(0, 0, 0, 120);
                let mut pb = PathBuilder::new();
                pb.push_rect(
                    tiny_skia::Rect::from_xywh(0.0, 0.0, cw, ch).unwrap_or_else(|| {
                        tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0)
                            .unwrap_or_else(|| unreachable!())
                    }),
                );
                if let Some(r) = tiny_skia::Rect::from_xywh(v.x, v.y, v.w.max(1.0), v.h.max(1.0)) {
                    pb.push_rect(r);
                }
                if let Some(p) = pb.finish() {
                    canvas.fill_path(&p, &dim, FillRule::EvenOdd, Tf::identity(), None);
                }
                self.outline(&mut canvas, &v, [255, 255, 255]);
            }
            Some(canvas)
        }

        fn draw_canvas(&mut self, pm: &mut Pixmap) {
            let Some(mut canvas) = self.view_pixmap() else {
                return;
            };
            // Live previews.
            if let Some(preview) = self.preview_object() {
                let v = self.to_view(&preview);
                if v.shape.is_effect() {
                    if let Shape::Blur { rect, .. }
                    | Shape::Pixelate { rect, .. }
                    | Shape::Redact { rect } = &v.shape
                    {
                        self.outline(&mut canvas, rect, [255, 64, 64]);
                    }
                } else {
                    render::draw_object(&mut canvas, &v);
                }
            }
            if let Some(te) = &self.text {
                let mut o = te.obj.clone();
                if te.comment {
                    // Comment preview: a label next to the badge, not exported.
                    if let Shape::Step { at, comment, .. } = &te.obj.shape {
                        o = Object {
                            shape: Shape::Text {
                                at: Pt::new(at.x + 26.0, at.y - 10.0),
                                text: format!("{}|", comment.clone().unwrap_or_default()),
                                size: 16.0,
                                bold: false,
                                bubble: Some(Color::rgba(255, 255, 255, 230)),
                                outline: None,
                                tail: None,
                            },
                            style: Style {
                                color: Color::BLACK,
                                ..te.obj.style
                            },
                            ..te.obj.clone()
                        };
                        render::draw_object(&mut canvas, &self.to_view(&te.obj));
                    }
                } else if let Shape::Text { text, .. } = &mut o.shape {
                    text.push('|');
                }
                render::draw_object(&mut canvas, &self.to_view(&o));
            }
            // Selection box + handles.
            if let Some(id) = self.selected
                && self.text.is_none()
            {
                let obj = match &self.drag {
                    Some(Drag::Move { .. } | Drag::Resize { .. }) => self.preview_object(),
                    _ => self.ed.doc().get(id).cloned(),
                };
                if let Some(obj) = obj {
                    let v = self.view_rect(&geom::bounds(&obj));
                    self.outline(&mut canvas, &v, [30, 136, 229]);
                    for (hx, hy) in corners(&v) {
                        let s = 4.0 * self.sf;
                        if let Some(r) =
                            tiny_skia::Rect::from_xywh(hx - s, hy - s, 2.0 * s, 2.0 * s)
                        {
                            canvas.fill_rect(r, &sk([30, 136, 229]), Tf::identity(), None);
                        }
                    }
                }
            }
            blit(pm, &canvas, self.bar_h() as u32);
        }

        fn view_rect(&self, r: &RectF) -> RectF {
            RectF::new(
                self.pan.0 + r.x * self.zoom,
                self.pan.1 + r.y * self.zoom,
                r.w * self.zoom,
                r.h * self.zoom,
            )
        }

        fn outline(&self, pm: &mut Pixmap, r: &RectF, c: [u8; 3]) {
            if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w.max(1.0), r.h.max(1.0)) {
                let path = PathBuilder::from_rect(rect);
                let st = Stroke {
                    width: 1.5 * self.sf,
                    dash: tiny_skia::StrokeDash::new(vec![6.0, 4.0], 0.0),
                    ..Stroke::default()
                };
                pm.stroke_path(&path, &sk(c), &st, Tf::identity(), None);
            }
        }

        fn redraw(&mut self) {
            let Some(size) = self.ui.as_ref().map(|u| u.window.inner_size()) else {
                return;
            };
            let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
            else {
                return;
            };
            let Some(mut pm) = Pixmap::new(w.get(), h.get()) else {
                return;
            };
            self.draw_canvas(&mut pm);
            self.draw_chrome(&mut pm);
            let Some(ui) = self.ui.as_mut() else {
                return;
            };
            if ui.surface.resize(w, h).is_err() {
                return;
            }
            let Ok(mut buf) = ui.surface.buffer_mut() else {
                return;
            };
            for (d, s) in buf.iter_mut().zip(pm.data().chunks_exact(4)) {
                *d = (u32::from(s[0]) << 16) | (u32::from(s[1]) << 8) | u32::from(s[2]);
            }
            let _ = buf.present();
        }

        // ----- shapes -------------------------------------------------

        fn current_style(&self) -> Style {
            let mut st = self.style;
            if self.prefs.fill && matches!(self.tool, Tool::Rect | Tool::Ellipse) {
                st.fill = Some(st.color.with_alpha(90));
            }
            st
        }

        /// The object the current drag would produce (or the moved /
        /// resized object), in image coordinates.
        fn preview_object(&self) -> Option<Object> {
            let cur = self.to_img(self.cursor);
            let shift = self.mods.shift_key();
            match self.drag.as_ref()? {
                Drag::Move { start, orig } => {
                    let mut o = orig.clone();
                    o.shape.translate(cur.x - start.x, cur.y - start.y);
                    Some(o)
                }
                Drag::Resize {
                    corner,
                    orig,
                    bounds,
                } => {
                    let opp = corners_rect(bounds)[(corner + 2) % 4];
                    let to = RectF::from_points(Pt::new(opp.0, opp.1), cur);
                    let mut o = orig.clone();
                    o.shape.remap(bounds, &to);
                    Some(o)
                }
                Drag::Draw { start, pts, press } => {
                    let shape = self.shape_for(*start, cur, pts, press, shift)?;
                    Some(Object {
                        id: 0,
                        z: i32::MAX,
                        shape,
                        style: self.current_style(),
                    })
                }
                Drag::Pan { .. } | Drag::Erase { .. } => None,
            }
        }

        fn shape_for(
            &self,
            start: Pt,
            cur: Pt,
            pts: &[Pt],
            press: &[f32],
            shift: bool,
        ) -> Option<Shape> {
            let sq = if shift {
                geom::constrain_square(start, cur)
            } else {
                cur
            };
            let snap = if shift {
                geom::snap_angle(start, cur, 15.0)
            } else {
                cur
            };
            let rect = RectF::from_points(start, sq);
            let plain = RectF::from_points(start, cur);
            Some(match self.tool {
                Tool::Pen => Shape::Stroke {
                    points: pts.to_vec(),
                    pressure: press.to_vec(),
                },
                Tool::Highlighter => Shape::Highlighter {
                    points: if shift {
                        vec![start, snap]
                    } else {
                        pts.to_vec()
                    },
                },
                Tool::Rect => Shape::Rect { rect, radius: 0.0 },
                Tool::Ellipse => Shape::Ellipse { rect },
                Tool::Line => Shape::Line {
                    from: start,
                    to: snap,
                },
                Tool::Arrow => Shape::Arrow {
                    from: start,
                    to: snap,
                    head: ArrowStyle::Filled,
                    bend: 0.0,
                },
                Tool::Blur => Shape::Blur {
                    rect: plain,
                    sigma: 8.0,
                },
                Tool::Pixelate => Shape::Pixelate {
                    rect: plain,
                    block: 12,
                },
                Tool::Redact => Shape::Redact { rect: plain },
                Tool::Crop => Shape::Rect {
                    rect: plain,
                    radius: 0.0,
                },
                Tool::Step => Shape::Step {
                    n: self.ed.doc().next_step_number(),
                    at: Pt::new(plain.x, plain.y),
                    bbox: (plain.w > 6.0 && plain.h > 6.0).then_some(plain),
                    comment: None,
                },
                Tool::Select | Tool::Eraser | Tool::Text => return None,
            })
        }

        fn mark_changed(&mut self) {
            if self.prefs.auto_copy {
                self.auto_copy_due = Some(Instant::now() + Duration::from_millis(300));
            }
            self.request_redraw();
        }

        fn press(&mut self, pos: (f32, f32), pressure: f32) {
            self.cursor = pos;
            if pos.1 < self.bar_h() {
                if let Some(b) = self.buttons().into_iter().find(|b| {
                    pos.0 >= b.x && pos.0 <= b.x + b.w && pos.1 >= b.y && pos.1 <= b.y + b.h
                }) {
                    self.do_action(b.action);
                }
                return;
            }
            if self.text.is_some() {
                self.commit_text();
            }
            let p = self.to_img(pos);
            let now = Instant::now();
            let double = self.last_click.is_some_and(|(t, q)| {
                now.duration_since(t) < Duration::from_millis(400)
                    && (q.0 - pos.0).abs() < 5.0
                    && (q.1 - pos.1).abs() < 5.0
            });
            self.last_click = Some((now, pos));
            let tol = 6.0 / self.zoom;
            match self.tool {
                Tool::Select => {
                    if let Some(id) = self.selected
                        && let Some(obj) = self.ed.doc().get(id).cloned()
                    {
                        let b = geom::bounds(&obj);
                        let v = self.view_rect(&b);
                        let hs = 8.0 * self.sf;
                        if let Some(corner) = corners(&v).iter().position(|(hx, hy)| {
                            (hx - pos.0).abs() <= hs && (hy - (pos.1 - self.bar_h())).abs() <= hs
                        }) {
                            self.drag = Some(Drag::Resize {
                                corner,
                                orig: obj,
                                bounds: b,
                            });
                            return;
                        }
                    }
                    let objs = self.ed.doc().paint_order();
                    let hit = geom::hit_test(&objs, p, tol);
                    self.selected = hit;
                    if let Some(id) = hit
                        && let Some(obj) = self.ed.doc().get(id).cloned()
                    {
                        if double {
                            self.begin_edit_existing(obj);
                            return;
                        }
                        self.drag = Some(Drag::Move {
                            start: p,
                            orig: obj,
                        });
                    }
                }
                Tool::Eraser => {
                    self.drag = Some(Drag::Erase { count: 0 });
                    self.erase_at(p);
                }
                Tool::Text => {
                    let objs = self.ed.doc().paint_order();
                    if let Some(id) = geom::hit_test(&objs, p, tol)
                        && let Some(obj) = self.ed.doc().get(id).cloned()
                        && matches!(obj.shape, Shape::Text { .. })
                    {
                        self.begin_edit_existing(obj);
                        return;
                    }
                    let size = (self.style.width * 4.0 + 12.0).clamp(14.0, 96.0);
                    let st = self.style;
                    let obj = self.ed.doc_mut_for_ids().make(
                        Shape::Text {
                            at: p,
                            text: String::new(),
                            size,
                            bold: true,
                            bubble: None,
                            outline: Some(if st.color == Color::WHITE {
                                Color::BLACK
                            } else {
                                Color::WHITE
                            }),
                            tail: None,
                        },
                        st,
                    );
                    self.text = Some(TextEdit {
                        obj,
                        comment: false,
                        existed: false,
                    });
                }
                _ => {
                    self.selected = None;
                    self.drag = Some(Drag::Draw {
                        start: p,
                        pts: vec![p],
                        press: vec![pressure],
                    });
                }
            }
            self.request_redraw();
        }

        fn begin_edit_existing(&mut self, obj: Object) {
            let comment = matches!(obj.shape, Shape::Step { .. });
            if comment || matches!(obj.shape, Shape::Text { .. }) {
                self.text = Some(TextEdit {
                    obj,
                    comment,
                    existed: true,
                });
                self.drag = None;
                self.request_redraw();
            }
        }

        fn motion(&mut self, pos: (f32, f32), pressure: f32) {
            self.cursor = pos;
            let p = self.to_img(pos);
            if pos.1 < self.bar_h() {
                let hint = self
                    .buttons()
                    .into_iter()
                    .find(|b| {
                        pos.0 >= b.x && pos.0 <= b.x + b.w && pos.1 >= b.y && pos.1 <= b.y + b.h
                    })
                    .map(|b| b.hint)
                    .unwrap_or_default();
                if hint != self.hover_hint {
                    self.hover_hint = hint;
                    self.request_redraw();
                }
            } else if !self.hover_hint.is_empty() {
                self.hover_hint.clear();
                self.request_redraw();
            } else if self.drag.is_none() {
                // Live x, y readout in the status bar.
                self.request_redraw();
            }
            match &mut self.drag {
                Some(Drag::Draw { pts, press, .. }) => {
                    let min = 1.5 / self.zoom;
                    if pts.last().is_none_or(|q| q.dist(p) >= min) {
                        pts.push(p);
                        press.push(pressure);
                    }
                }
                Some(Drag::Pan { start, pan0 }) => {
                    self.pan = (pan0.0 + pos.0 - start.0, pan0.1 + pos.1 - start.1);
                }
                Some(Drag::Erase { .. }) => self.erase_at(p),
                _ => {}
            }
            if self.drag.is_some() {
                self.request_redraw();
            }
        }

        fn erase_at(&mut self, p: Pt) {
            let tol = 6.0 / self.zoom;
            let partial = self.mods.shift_key();
            let objs = self.ed.doc().paint_order();
            let Some(id) = geom::hit_test(&objs, p, tol) else {
                return;
            };
            let Some(obj) = self.ed.doc().get(id).cloned() else {
                return;
            };
            let mut n = 0;
            if let (Shape::Stroke { points, .. } | Shape::Highlighter { points }, true) =
                (&obj.shape, partial)
            {
                {
                    let radius = (obj.style.width / 2.0 + 8.0 / self.zoom).max(4.0);
                    if let Some(pieces) = geom::erase_partial(points, p, radius) {
                        let mut cmds = vec![pixtray_annotate::Cmd::Remove(obj.clone())];
                        for piece in pieces {
                            let shape = match &obj.shape {
                                Shape::Stroke { .. } => Shape::Stroke {
                                    points: piece,
                                    pressure: Vec::new(),
                                },
                                _ => Shape::Highlighter { points: piece },
                            };
                            let mut o = self.ed.doc_mut_for_ids().make(shape, obj.style);
                            o.z = obj.z;
                            cmds.push(pixtray_annotate::Cmd::Add(o));
                        }
                        self.ed.exec(pixtray_annotate::Cmd::Batch(cmds));
                        n = 1;
                    }
                }
            } else {
                self.ed.remove(id);
                n = 1;
            }
            if let Some(Drag::Erase { count }) = &mut self.drag {
                *count += n;
            }
            if n > 0 {
                self.mark_changed();
            }
        }

        fn release(&mut self) {
            let Some(drag) = self.drag.take() else {
                return;
            };
            match drag {
                Drag::Erase { count } => self.ed.squash(count),
                Drag::Pan { .. } => {}
                Drag::Move { .. } | Drag::Resize { .. } => {
                    // Restore the drag to compute the final preview.
                    self.drag = Some(drag);
                    let after = self.preview_object();
                    self.drag = None;
                    if let Some(o) = after {
                        self.ed.replace(o);
                        self.mark_changed();
                    }
                }
                Drag::Draw { start, pts, press } => {
                    let cur = self.to_img(self.cursor);
                    let shift = self.mods.shift_key();
                    let tiny = start.dist(cur) * self.zoom < 3.0;
                    if self.tool == Tool::Crop {
                        let r = RectF::from_points(start, cur);
                        let mut t = self.ed.doc().transform;
                        t.crop = if tiny { None } else { Some(r) };
                        self.ed.set_transform(t);
                        self.mark_changed();
                        return;
                    }
                    let pts = geom::simplify(&pts, 1.0 / self.zoom);
                    let draws_point =
                        matches!(self.tool, Tool::Pen | Tool::Highlighter | Tool::Step);
                    if tiny && !draws_point {
                        return;
                    }
                    let Some(shape) = self.shape_for(start, cur, &pts, &press, shift) else {
                        return;
                    };
                    let st = self.current_style();
                    let obj = self.ed.doc_mut_for_ids().make(shape, st);
                    let is_step = matches!(obj.shape, Shape::Step { .. });
                    self.ed.add(obj.clone());
                    if is_step {
                        // Type a comment right away (Enter / Esc to finish).
                        self.text = Some(TextEdit {
                            obj,
                            comment: true,
                            existed: true,
                        });
                    }
                    self.mark_changed();
                }
            }
            self.request_redraw();
        }

        fn commit_text(&mut self) {
            let Some(te) = self.text.take() else {
                return;
            };
            let empty = match &te.obj.shape {
                Shape::Text { text, .. } => text.trim().is_empty(),
                _ => false,
            };
            if te.comment {
                let mut o = te.obj;
                if let Shape::Step { comment, .. } = &mut o.shape
                    && comment.as_deref().is_some_and(|c| c.trim().is_empty())
                {
                    *comment = None;
                }
                self.ed.replace(o);
            } else if te.existed {
                if empty {
                    self.ed.remove(te.obj.id);
                } else {
                    self.ed.replace(te.obj);
                }
            } else if !empty {
                self.ed.add(te.obj);
            }
            self.mark_changed();
        }

        fn type_text(&mut self, s: &str) {
            let Some(te) = &mut self.text else {
                return;
            };
            match &mut te.obj.shape {
                Shape::Text { text, .. } => text.push_str(s),
                Shape::Step { comment, .. } => comment.get_or_insert_with(String::new).push_str(s),
                _ => {}
            }
            self.request_redraw();
        }

        fn backspace(&mut self) {
            if let Some(te) = &mut self.text {
                match &mut te.obj.shape {
                    Shape::Text { text, .. } => {
                        text.pop();
                    }
                    Shape::Step {
                        comment: Some(c), ..
                    } => {
                        c.pop();
                    }
                    _ => {}
                }
                self.request_redraw();
            }
        }

        // ----- actions ------------------------------------------------

        fn set_color(&mut self, c: Color) {
            self.style.color = c;
            if let Some(id) = self.selected
                && let Some(mut o) = self.ed.doc().get(id).cloned()
            {
                o.style.color = c;
                if o.style.fill.is_some() {
                    o.style.fill = Some(c.with_alpha(90));
                }
                self.ed.replace(o);
                self.mark_changed();
            }
            self.request_redraw();
        }

        fn set_width(&mut self, delta: f32) {
            self.style.width = (self.style.width + delta).clamp(1.0, 40.0);
            if let Some(id) = self.selected
                && let Some(mut o) = self.ed.doc().get(id).cloned()
            {
                o.style.width = self.style.width;
                self.ed.replace(o);
                self.mark_changed();
            }
            self.request_redraw();
        }

        fn do_action(&mut self, a: Action) {
            match a {
                Action::Tool(t) => {
                    self.commit_text();
                    self.tool = t;
                    if t != Tool::Select {
                        self.selected = None;
                    }
                }
                Action::Color(i) => self.set_color(PALETTE[i]),
                Action::Custom => {
                    if let Some(c) = Color::parse_hex(&self.prefs.custom) {
                        self.set_color(c);
                    }
                }
                Action::Fill => self.prefs.fill = !self.prefs.fill,
                Action::WidthDown => self.set_width(-1.0),
                Action::WidthUp => self.set_width(1.0),
                Action::Undo => {
                    self.commit_text();
                    if self.ed.undo() {
                        self.selected = None;
                        self.mark_changed();
                    }
                }
                Action::Redo => {
                    if self.ed.redo() {
                        self.mark_changed();
                    }
                }
                Action::Rotate => {
                    let mut t = self.ed.doc().transform;
                    t.rotate = (t.rotate + 1) % 4;
                    t.resize = None;
                    self.ed.set_transform(t);
                    self.mark_changed();
                    self.say(tr("Rotation applied on export"));
                }
                Action::Mirror => {
                    let mut t = self.ed.doc().transform;
                    t.flip_h = !t.flip_h;
                    self.ed.set_transform(t);
                    self.mark_changed();
                    self.say(tr("Mirror applied on export"));
                }
                Action::Resize => self.cycle_resize(),
                Action::CopyImage => self.copy_image(),
                Action::CopyPath => {
                    if let Some(p) = self.save() {
                        let fmt = ref_format();
                        match crate::hotkeys::copy_path(&p, fmt) {
                            Ok(()) => self.say(tf("Path copied: {}", &[&p.display()])),
                            Err(e) => self.say(tf("Clipboard: {}", &[&e])),
                        }
                    }
                }
                Action::Save => {
                    if let Some(p) = self.save() {
                        self.say(tf("Saved: {}", &[&p.display()]));
                    }
                }
                Action::SaveAs => self.save_as(),
                Action::Bundle => {
                    if let Some(dir) = self.add_to_bundle() {
                        self.say(tf("Added to the bundle: {}", &[&dir.display()]));
                    }
                }
                Action::Agent => {
                    if let Some(dir) = self.add_to_bundle() {
                        let r = crate::hotkeys::copy_path(&dir, ref_format());
                        self.say(match r {
                            Ok(()) => tf("Sent to the agent: {}", &[&dir.display()]),
                            Err(e) => tf("Clipboard: {}", &[&e]),
                        });
                    }
                }
                Action::AutoCopy => {
                    self.prefs.auto_copy = !self.prefs.auto_copy;
                    self.say(if self.prefs.auto_copy {
                        t("Auto copy on")
                    } else {
                        t("Auto copy off")
                    });
                    if self.prefs.auto_copy {
                        self.copy_image();
                    }
                }
            }
            self.request_redraw();
        }

        fn cycle_resize(&mut self) {
            let mut t = self.ed.doc().transform;
            let probe = Transform { resize: None, ..t };
            let mut d = self.ed.doc().clone();
            d.transform = probe;
            let (bw, bh) = d.output_size();
            let cur = t
                .resize
                .map_or(100, |(w, _)| (w * 100 / bw.max(1)).min(100));
            let next = match cur {
                100.. => 75,
                75..=99 => 50,
                50..=74 => 25,
                _ => 100,
            };
            t.resize = (next != 100).then(|| ((bw * next / 100).max(1), (bh * next / 100).max(1)));
            self.ed.set_transform(t);
            self.mark_changed();
            self.say(tf("Export size: {} %", &[&next]));
        }

        fn export(&self) -> Option<Image> {
            render(self.ed.doc(), &self.src)
                .map_err(|e| tracing::error!("export: {e}"))
                .ok()
        }

        fn copy_image(&mut self) {
            let Some(img) = self.export() else {
                return;
            };
            let r = arboard::Clipboard::new().and_then(|mut cb| {
                cb.set_image(arboard::ImageData {
                    width: img.w as usize,
                    height: img.h as usize,
                    bytes: std::borrow::Cow::Owned(img.rgba),
                })
            });
            self.copied_rev = self.ed.revision();
            match r {
                Ok(()) => self.say(t("Image copied")),
                Err(e) => self.say(tf("Clipboard: {}", &[&e])),
            }
        }

        /// Save the annotated PNG + the `.pixtray.json` sidecar next to
        /// the capture, and record it in the history (A10).
        fn save(&mut self) -> Option<PathBuf> {
            self.commit_text();
            let img = self.export()?;
            // The existing copy, even renamed or moved (#51).
            let store = pixtray_store::Store::open_default().ok();
            let out = crate::annot_link::copy_path(store.as_ref(), &self.args.image);
            let png = img.encode_png().ok()?;
            if let Err(e) = std::fs::write(&out, &png) {
                self.say(tf("cannot write: {}", &[&e]));
                return None;
            }
            if let Ok(json) = self.ed.doc().to_json() {
                let _ = std::fs::write(doc_path(&self.args.image), json);
            }
            // Image of a bundle: the manifest now points at the annotated
            // copy and carries the steps, so the agent sees both.
            if let Some(dir) = self
                .args
                .image
                .parent()
                .filter(|d| d.join("manifest.json").is_file())
                && let Ok(mut b) = pixtray_bundle::Bundle::open(dir)
            {
                let name = |p: &std::path::Path| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                };
                match b.set_annotated(
                    &name(&self.args.image),
                    &name(&out),
                    &png,
                    pixtray_annotate::steps::annotations(self.ed.doc()),
                ) {
                    Ok(true) => self.say(t("Bundle updated")),
                    Ok(false) => {}
                    Err(e) => self.say(format!("Bundle : {e}")),
                }
            }
            catalog(&out, &img);
            if let Some(store) = &store {
                crate::annot_link::link_path(store, &out, &self.args.image);
            }
            self.saved_rev = self.ed.revision();
            self.last_export = Some(out.clone());
            Some(out)
        }

        fn save_as(&mut self) {
            self.commit_text();
            let Some(img) = self.export() else {
                return;
            };
            let name = annotated_path(&self.args.image)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some(path) = crate::win_ui::save_as(&name, self.args.image.parent()) else {
                return;
            };
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let fmt = match ext.as_str() {
                "jpg" | "jpeg" => "jpeg",
                "webp" => "webp",
                _ => "png",
            };
            let frame = to_frame(&img, self.args.origin);
            let res = pixtray_capture::ExportFormat::parse(fmt, 90).and_then(|f| {
                pixtray_capture::encode(
                    &frame,
                    &pixtray_capture::ExportOpts {
                        format: f,
                        metadata: true,
                        optimize_png: false,
                    },
                    &pixtray_capture::ExportMeta::default(),
                )
            });
            match res
                .map_err(|e| e.to_string())
                .and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string()))
            {
                Ok(()) => {
                    catalog(&path, &img);
                    self.saved_rev = self.ed.revision();
                    self.say(tf("Saved: {}", &[&path.display()]));
                }
                Err(e) => self.say(tf("Failed: {}", &[&e])),
            }
        }

        /// Append the export (with step annotations) to the active bundle,
        /// starting a session when none is running (A10, B2).
        fn add_to_bundle(&mut self) -> Option<PathBuf> {
            self.commit_text();
            let img = self.export()?;
            let png = img.encode_png().ok()?;
            let root = pixtray_store::default_root().ok()?;
            let dir = if let Some(d) = pixtray_bundle::active(&root) {
                d
            } else {
                let id = pixtray_store::Store::new_id();
                let b = pixtray_bundle::Bundle::create(&root, &id, None).ok()?;
                let _ = pixtray_bundle::set_active(&root, Some(b.dir()));
                b.dir().to_path_buf()
            };
            let mut b = match pixtray_bundle::Bundle::open(&dir) {
                Ok(b) => b,
                Err(e) => {
                    self.say(format!("Bundle : {e}"));
                    return None;
                }
            };
            let item = pixtray_bundle::Item {
                kind: "annotated".into(),
                w: img.w,
                h: img.h,
                scale: 1.0,
                captured_ms: pixtray_store::Store::now_ms(),
                origin: Some(self.args.origin),
                annotations: pixtray_annotate::steps::annotations(self.ed.doc()),
                ..Default::default()
            };
            if let Err(e) = b.add_encoded(&png, "png", item) {
                self.say(format!("Bundle : {e}"));
                return None;
            }
            self.saved_rev = self.ed.revision();
            Some(dir)
        }

        fn copy_steps_markdown(&mut self) {
            let anns = pixtray_annotate::steps::annotations(self.ed.doc());
            if anns.is_empty() {
                self.say(t("No step to copy"));
                return;
            }
            let md = pixtray_annotate::steps::markdown(&anns);
            match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(md)) {
                Ok(()) => self.say(tf("{} step(s) copied as Markdown", &[&anns.len()])),
                Err(e) => self.say(tf("Clipboard: {}", &[&e])),
            }
        }

        fn try_close(&mut self) -> bool {
            self.commit_text();
            let dirty =
                self.ed.revision() != self.saved_rev && self.ed.revision() != self.copied_rev;
            if dirty
                && !crate::win_ui::confirm(
                    "PixTray",
                    t("Some annotations were not exported. Close anyway?"),
                )
            {
                return false;
            }
            true
        }

        fn key(&mut self, ev: &KeyEvent) {
            if ev.state != ElementState::Pressed {
                return;
            }
            let ctrl = self.mods.control_key();
            let shift = self.mods.shift_key();
            // Text entry mode first.
            if self.text.is_some() && !ctrl {
                match &ev.logical_key {
                    Key::Named(NamedKey::Escape) => self.commit_text(),
                    Key::Named(NamedKey::Enter) => {
                        let comment = self.text.as_ref().is_some_and(|t| t.comment);
                        if comment {
                            self.commit_text();
                        } else {
                            self.type_text("\n");
                        }
                    }
                    Key::Named(NamedKey::Backspace) => self.backspace(),
                    _ => {
                        if let Some(t) = &ev.text
                            && !t.chars().any(char::is_control)
                        {
                            let t = t.to_string();
                            self.type_text(&t);
                        }
                    }
                }
                self.request_redraw();
                return;
            }
            let base = ev.key_without_modifiers();
            match (&base, ctrl) {
                (Key::Named(NamedKey::Escape), _) => {
                    if self.drag.take().is_some() || self.selected.take().is_some() {
                    } else if self.try_close() {
                        self.exit = true;
                    }
                }
                (Key::Named(NamedKey::Delete | NamedKey::Backspace), false) => {
                    if let Some(id) = self.selected.take() {
                        self.ed.remove(id);
                        self.mark_changed();
                    }
                }
                (Key::Named(NamedKey::Enter), true) => self.do_action(Action::Agent),
                (Key::Character(c), true) => match (c.as_str(), shift) {
                    ("z", false) => self.do_action(Action::Undo),
                    ("y", _) | ("z", true) => self.do_action(Action::Redo),
                    ("c", false) => self.do_action(Action::CopyImage),
                    ("c", true) => self.do_action(Action::CopyPath),
                    ("s", false) => self.do_action(Action::Save),
                    ("s", true) => self.do_action(Action::SaveAs),
                    ("b", _) => self.do_action(Action::Bundle),
                    ("r", false) => self.do_action(Action::Rotate),
                    ("r", true) => self.do_action(Action::Mirror),
                    ("m", true) => self.copy_steps_markdown(),
                    ("0", _) => {
                        self.fit();
                    }
                    _ => {}
                },
                (Key::Character(c), false) => {
                    let ch = c.chars().next().unwrap_or(' ');
                    if let Some(t) = tool_for_key(ch) {
                        self.do_action(Action::Tool(t));
                    } else if let Some(d) = ch.to_digit(10) {
                        match d {
                            1..=8 => self.do_action(Action::Color(d as usize - 1)),
                            9 => self.do_action(Action::Custom),
                            _ => {}
                        }
                    } else {
                        match ch {
                            '[' => self.set_width(-1.0),
                            ']' => self.set_width(1.0),
                            'f' => self.do_action(Action::Fill),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            self.request_redraw();
        }

        fn zoom_at(&mut self, factor: f32, at: (f32, f32)) {
            let canvas_y = at.1 - self.bar_h();
            let new = (self.zoom * factor).clamp(0.05, 16.0);
            let k = new / self.zoom;
            self.pan = (
                at.0 - (at.0 - self.pan.0) * k,
                canvas_y - (canvas_y - self.pan.1) * k,
            );
            self.zoom = new;
            self.request_redraw();
        }
    }

    fn corners_rect(r: &RectF) -> [(f32, f32); 4] {
        [
            (r.x, r.y),
            (r.right(), r.y),
            (r.right(), r.bottom()),
            (r.x, r.bottom()),
        ]
    }

    fn corners(r: &RectF) -> [(f32, f32); 4] {
        corners_rect(r)
    }

    fn ref_format() -> crate::hotkeys::RefFormat {
        pixtray_store::default_root()
            .ok()
            .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
            .map(|(c, _)| crate::hotkeys::RefFormat::parse(&c.get().shortcuts.agent_ref))
            .unwrap_or_default()
    }

    fn to_frame(img: &Image, origin: (i32, i32)) -> pixtray_capture::Frame {
        pixtray_capture::Frame {
            data: pixtray_capture::FrameData::Rgba8(img.rgba.clone()),
            w: img.w,
            h: img.h,
            scale: 1.0,
            origin,
            timestamp: std::time::SystemTime::now(),
            backend: "editor",
            hdr: false,
        }
    }

    /// History row for an editor export (A10 criterion).
    fn catalog(path: &Path, img: &Image) {
        if let Ok(store) = pixtray_store::Store::open_default() {
            let rel = path
                .strip_prefix(store.root())
                .unwrap_or(path)
                .to_path_buf();
            let _ = store.insert_capture(&pixtray_store::NewCapture {
                kind: pixtray_store::CaptureKind::Image,
                path: rel,
                w: Some(img.w),
                h: Some(img.h),
                sha256: pixtray_store::Store::sha256_file(path).ok(),
                ..Default::default()
            });
        }
    }

    impl ApplicationHandler for App {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            if self.ui.is_some() {
                return;
            }
            // Initial size: image + bars, capped to 85 % of the monitor.
            let (mw, mh, sf) = el.primary_monitor().map_or((1600.0, 900.0, 1.0), |m| {
                let s = m.size();
                (f64::from(s.width), f64::from(s.height), m.scale_factor())
            });
            let want_w = (f64::from(self.src.w) / sf).max(1060.0).min(mw * 0.85 / sf);
            let want_h = (f64::from(self.src.h) / sf + 110.0)
                .max(400.0)
                .min(mh * 0.85 / sf);
            let attrs = Window::default_attributes()
                .with_title(format!("PixTray - {}", t("Annotate")))
                .with_inner_size(LogicalSize::new(want_w, want_h))
                .with_min_inner_size(LogicalSize::new(640.0, 360.0));
            let window = match el.create_window(attrs) {
                Ok(w) => Rc::new(w),
                Err(e) => {
                    tracing::error!("editor window: {e}");
                    el.exit();
                    return;
                }
            };
            window.set_ime_allowed(true);
            let ctx = match softbuffer::Context::new(window.clone()) {
                Ok(c) => c,
                Err(e) => {
                    tracing::error!("softbuffer: {e}");
                    el.exit();
                    return;
                }
            };
            let surface = match softbuffer::Surface::new(&ctx, window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    tracing::error!("softbuffer surface: {e}");
                    el.exit();
                    return;
                }
            };
            self.sf = window.scale_factor() as f32;
            self.ui = Some(Ui {
                window,
                surface,
                _ctx: ctx,
            });
            self.fit();
            self.fitted = true;
            self.request_redraw();
        }

        fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
            match event {
                WindowEvent::CloseRequested => {
                    if self.try_close() {
                        el.exit();
                    }
                }
                WindowEvent::Resized(_) => {
                    if self.fitted {
                        self.fit();
                    }
                    self.request_redraw();
                }
                WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                    self.sf = scale_factor as f32;
                    self.request_redraw();
                }
                WindowEvent::RedrawRequested => self.redraw(),
                WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
                WindowEvent::CursorMoved { position, .. } => {
                    if !self.touch_active {
                        self.motion((position.x as f32, position.y as f32), 1.0);
                    }
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    if self.touch_active {
                        return;
                    }
                    match (button, state) {
                        (MouseButton::Left, ElementState::Pressed) => {
                            self.press(self.cursor, 1.0);
                        }
                        (MouseButton::Left | MouseButton::Middle, ElementState::Released) => {
                            self.release();
                        }
                        (MouseButton::Middle, ElementState::Pressed) => {
                            self.fitted = false;
                            self.drag = Some(Drag::Pan {
                                start: self.cursor,
                                pan0: self.pan,
                            });
                        }
                        (MouseButton::Right, ElementState::Pressed) => {
                            // Right click cancels the current drag.
                            self.drag = None;
                            self.request_redraw();
                        }
                        _ => {}
                    }
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    let (dx, dy) = match delta {
                        MouseScrollDelta::LineDelta(x, y) => (x * 40.0, y * 40.0),
                        MouseScrollDelta::PixelDelta(PhysicalPosition { x, y }) => {
                            (x as f32, y as f32)
                        }
                    };
                    self.fitted = false;
                    if self.mods.control_key() {
                        self.zoom_at(if dy > 0.0 { 1.15 } else { 1.0 / 1.15 }, self.cursor);
                    } else if self.mods.shift_key() {
                        self.pan.0 += dy;
                    } else {
                        self.pan.0 += dx;
                        self.pan.1 += dy;
                    }
                    self.request_redraw();
                }
                WindowEvent::Touch(t) => {
                    // Pen / touch (WM_POINTER): pressure when reported (A2).
                    let pos = (t.location.x as f32, t.location.y as f32);
                    let pressure = t.force.map_or(1.0, |f| f.normalized() as f32);
                    match t.phase {
                        TouchPhase::Started => {
                            self.touch_active = true;
                            self.cursor = pos;
                            self.press(pos, pressure);
                        }
                        TouchPhase::Moved => self.motion(pos, pressure),
                        TouchPhase::Ended | TouchPhase::Cancelled => {
                            self.cursor = pos;
                            self.release();
                            self.touch_active = false;
                        }
                    }
                }
                WindowEvent::KeyboardInput { event, .. } => self.key(&event),
                WindowEvent::Ime(Ime::Commit(s)) => {
                    if self.text.is_some() {
                        self.type_text(&s);
                    }
                }
                _ => {}
            }
            if self.exit {
                el.exit();
            }
        }

        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            if let Some(due) = self.auto_copy_due
                && Instant::now() >= due
            {
                self.auto_copy_due = None;
                if self.ed.revision() != self.copied_rev {
                    self.copy_image();
                    self.request_redraw();
                }
            }
            match self.auto_copy_due {
                Some(due) => el.set_control_flow(ControlFlow::WaitUntil(due)),
                None => el.set_control_flow(ControlFlow::Wait),
            }
        }
    }
}
