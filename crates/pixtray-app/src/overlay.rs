//! Region/window/screen selection overlay (C3).
//!
//! Port of the F3 spike's native overlay: one topmost borderless window
//! per display, per-pixel alpha via `UpdateLayeredWindow`, tiny-skia
//! drawing. Windows-only for MVP.
//!
//! Modes: **R**egion (drag a rect), **W**indow (hover snaps to the
//! window under the cursor, click selects), **S**creen (click selects
//! the display under the cursor). `Esc` or right-click cancels;
//! right-click mid-drag restarts the drag.
//!
//! Result: `Some(CaptureTarget)` on confirm, `None` on cancel.

#[cfg(target_os = "windows")]
use pixtray_capture::Rect;
use pixtray_capture::{CaptureTarget, Display, WindowInfo};

/// What the capture produces (the overlay bar's first group, like the
/// Snipping Tool): a screenshot (default), a GIF or a video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Output {
    /// Still image.
    #[default]
    Shot,
    /// Animated GIF recording.
    Gif,
    /// MP4 video recording.
    Video,
    /// C10: the capture floats on screen, topmost.
    Pin,
}

/// Outcome of an overlay session.
pub struct Selection {
    /// What the user picked.
    pub target: CaptureTarget,
    /// Screenshot, GIF or video.
    pub output: Output,
    /// Trigger-to-visible latency (spec target: < 150 ms).
    pub ready_ms: f64,
    /// C10 picker / ruler: text to copy instead of a capture.
    pub info: Option<String>,
}

/// `#RRGGBB  rgb(r, g, b)  hsl(h, s%, l%)` for the colour picker.
#[must_use]
#[allow(clippy::many_single_char_names)]
pub fn color_text(r: u8, g: u8, b: u8) -> String {
    let (rf, gf, bf) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = f32::midpoint(max, min);
    let d = max - min;
    let (h, s) = if d <= f32::EPSILON {
        (0.0, 0.0)
    } else {
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let h = if (max - rf).abs() <= f32::EPSILON {
            60.0 * (((gf - bf) / d).rem_euclid(6.0))
        } else if (max - gf).abs() <= f32::EPSILON {
            60.0 * ((bf - rf) / d + 2.0)
        } else {
            60.0 * ((rf - gf) / d + 4.0)
        };
        (h, s)
    };
    format!(
        "#{r:02X}{g:02X}{b:02X}  rgb({r}, {g}, {b})  hsl({:.0}, {:.0}%, {:.0}%)",
        h,
        s * 100.0,
        l * 100.0
    )
}

/// `120 × 45 px · 128.2 px` for the ruler.
#[must_use]
pub fn measure_text(dx: i32, dy: i32) -> String {
    let len = f64::from(dx).hypot(f64::from(dy));
    format!("{} × {} px · {len:.1} px", dx.abs(), dy.abs())
}

#[cfg(target_os = "windows")]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::borrow_as_ptr,
    clippy::ptr_as_ptr,
    clippy::too_many_lines,
    clippy::missing_panics_doc,
    clippy::many_single_char_names
)]
mod imp {

    use super::{CaptureTarget, Display, Output, Rect, Selection, WindowInfo};
    use std::collections::HashMap;
    use std::time::Instant;
    use winit::application::ApplicationHandler;
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::event::{ElementState, MouseButton, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::keyboard::{Key, NamedKey};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::{CursorIcon, Window, WindowId, WindowLevel};

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Region,
        Window,
        Screen,
        /// C10: colour under the cursor.
        Picker,
        /// C10: distance between two points.
        Ruler,
    }

    struct OverlayWindow {
        window: Window,
        /// This display's bounds in virtual-desktop physical pixels.
        disp: Rect,
        /// Current drag selection in window-local pixels.
        selection: Option<(f64, f64, f64, f64)>,
        /// Hovered snap rect in window-local pixels (window mode).
        snap: Option<(f64, f64, f64, f64)>,
        /// Last cursor position, window-local pixels.
        cursor: (f64, f64),
        /// Persistent layered-window bitmap (reused every frame).
        surface: Option<Surface>,
        /// What the bitmap shows now: skip redraws that change nothing.
        drawn: Option<Drawn>,
        /// Shown yet: windows start hidden and appear with their first
        /// frame, so no empty window flashes first (#28).
        shown: bool,
    }

    type Sel = Option<(f64, f64, f64, f64)>;
    type Drawn = (Sel, Sel, u8, Option<(u8, u8, u8)>, Option<(i32, i32, u32)>);

    struct App {
        t0: Instant,
        displays: Vec<Display>,
        windows: Vec<WindowInfo>,
        mode: Mode,
        ovls: HashMap<WindowId, OverlayWindow>,
        drag_from: Option<(i32, i32)>, // virtual-desktop px
        result: Option<CaptureTarget>,
        ready_ms: Option<f64>,
        /// Screenshot / GIF / video (bar, first group).
        output: Output,
        /// The overlay that shows the bar (screen under the cursor).
        bar_on: Option<WindowId>,
        /// Bar button under the cursor.
        hover: Option<usize>,
        /// Picker / ruler text to hand back.
        info: Option<String>,
        /// When the overlays were taken off the screen (confirm or cancel).
        hidden_at: Option<Instant>,
    }

    /// One bar button.
    #[derive(Clone, Copy, PartialEq)]
    enum BarBtn {
        Out(Output),
        Shape(Mode),
        Close,
    }

    /// What the bar shows (only on `bar_on`).
    #[derive(Clone, Copy, PartialEq)]
    struct Bar {
        output: Output,
        mode: Mode,
        hover: Option<usize>,
    }

    const BAR_BTNS: [(BarBtn, &str); 10] = [
        (BarBtn::Out(Output::Shot), "Screenshot"),
        (BarBtn::Out(Output::Gif), "GIF"),
        (BarBtn::Out(Output::Video), "Video"),
        (BarBtn::Out(Output::Pin), "Pin"),
        (BarBtn::Shape(Mode::Region), "Region"),
        (BarBtn::Shape(Mode::Window), "Window"),
        (BarBtn::Shape(Mode::Screen), "Screen"),
        (BarBtn::Shape(Mode::Picker), "Color"),
        (BarBtn::Shape(Mode::Ruler), "Ruler"),
        (BarBtn::Close, "Esc"),
    ];

    /// Keep the overlay out of every screen grab (the picker reads the
    /// true colour under it; captures never contain it).
    fn exclude_from_capture(w: &Window) {
        if let Ok(h) = w.window_handle()
            && let RawWindowHandle::Win32(h) = h.as_raw()
        {
            // SAFETY: our own live window handle; the call only sets a flag.
            #[allow(unsafe_code)]
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(
                    h.hwnd.get() as *mut std::ffi::c_void,
                    windows_sys::Win32::UI::WindowsAndMessaging::WDA_EXCLUDEFROMCAPTURE,
                );
            }
        }
    }

    /// Colour of one screen pixel (the overlay is excluded from grabs).
    fn pixel_at(x: i32, y: i32) -> Option<(u8, u8, u8)> {
        let mut g = pixtray_media::grab::Grabber::with(
            pixtray_media::Area { x, y, w: 1, h: 1 },
            false,
            false,
        )
        .ok()?;
        let px = g.grab().ok()?;
        Some((px[2], px[1], px[0]))
    }

    /// Button rects `(x0, y0, x1, y1)` in window pixels, centred at the
    /// top; square icon buttons, a wider gap between the groups (#29).
    fn bar_layout(sf: f32, win_w: i32) -> Vec<(BarBtn, (i32, i32, i32, i32))> {
        let (side, gap, group, top) = (40.0 * sf, 4.0 * sf, 18.0 * sf, 22.0 * sf);
        let n = BAR_BTNS.len() as f32;
        let total = side * n + gap * (n - 3.0) + group * 2.0;
        let mut x = ((win_w as f32 - total) / 2.0).max(8.0);
        let mut out = Vec::new();
        for (i, (b, _)) in BAR_BTNS.iter().enumerate() {
            if i == 4 || i == 9 {
                x += group;
            } else if i > 0 {
                x += gap;
            }
            out.push((
                *b,
                (x as i32, top as i32, (x + side) as i32, (top + side) as i32),
            ));
            x += side;
        }
        out
    }

    /// One white line icon per bar button, drawn into the BGRA bitmap
    /// (white is the same in any channel order).
    fn draw_icon(bytes: &mut [u8], w: i32, h: i32, btn: BarBtn, r: (i32, i32, i32, i32), sf: f32) {
        use crate::icons::Glyph;
        let Some(mut pm) = tiny_skia::PixmapMut::from_bytes(bytes, w as u32, h as u32) else {
            return;
        };
        let g = match btn {
            BarBtn::Out(Output::Shot) => Glyph::Shot,
            BarBtn::Out(Output::Gif) => Glyph::Gif,
            BarBtn::Out(Output::Video) => Glyph::Video,
            BarBtn::Out(Output::Pin) => Glyph::Pin,
            BarBtn::Shape(Mode::Region) => Glyph::Region,
            BarBtn::Shape(Mode::Window) => Glyph::Window,
            BarBtn::Shape(Mode::Screen) => Glyph::Screen,
            BarBtn::Shape(Mode::Picker) => Glyph::Color,
            BarBtn::Shape(Mode::Ruler) => Glyph::Ruler,
            BarBtn::Close => Glyph::Close,
        };
        // White: the same in any channel order of the BGRA bitmap.
        crate::icons::stroke_into(
            &mut pm,
            g,
            (r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32),
            sf,
            [255, 255, 255, 255],
        );
    }

    fn bar_hit(sf: f32, win_w: i32, x: f64, y: f64) -> Option<usize> {
        bar_layout(sf, win_w)
            .iter()
            .position(|(_, (x0, y0, x1, y1))| {
                x >= f64::from(*x0)
                    && x < f64::from(*x1)
                    && y >= f64::from(*y0)
                    && y < f64::from(*y1)
            })
    }

    impl App {
        /// Window-local rect -> virtual-desktop rect for this overlay.
        fn to_virtual(ow: &OverlayWindow, s: (f64, f64, f64, f64)) -> Rect {
            let (x0, y0, x1, y1) = s;
            Rect::new(
                ow.disp.left + x0.min(x1) as i32,
                ow.disp.top + y0.min(y1) as i32,
                ow.disp.left + x0.max(x1) as i32,
                ow.disp.top + y0.max(y1) as i32,
            )
        }

        fn to_local(disp: &Rect, r: &Rect) -> (f64, f64, f64, f64) {
            (
                f64::from(r.left - disp.left),
                f64::from(r.top - disp.top),
                f64::from(r.right - disp.left),
                f64::from(r.bottom - disp.top),
            )
        }

        /// Ask every overlay to repaint (coalesced by Windows per frame;
        /// unchanged ones skip the work in `present`).
        fn present_all(&self) {
            for ow in self.ovls.values() {
                ow.window.request_redraw();
            }
        }

        /// Take every overlay off the screen the moment the session ends
        /// (#39). Before, they stayed up until the event loop wound down
        /// and the windows were dropped, so releasing the mouse looked
        /// frozen. The capture starts after this, on a clean screen.
        fn hide_all(&mut self) {
            if self.hidden_at.is_some() {
                return;
            }
            for ow in self.ovls.values() {
                ow.window.set_visible(false);
            }
            // SAFETY: DwmFlush takes no arguments; it only waits for the
            // next desktop composition, so the hidden overlays are off the
            // screen (and out of the capture) when it returns.
            #[allow(unsafe_code)]
            let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
            self.hidden_at = Some(Instant::now());
        }
    }

    impl ApplicationHandler for App {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            for d in &self.displays {
                let b = d.bounds_physical;
                let attrs = Window::default_attributes()
                    .with_title("pixtray-overlay")
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_inner_size(PhysicalSize::new(
                        u32::try_from(b.width()).unwrap_or(1),
                        u32::try_from(b.height()).unwrap_or(1),
                    ))
                    .with_position(PhysicalPosition::new(b.left, b.top))
                    .with_visible(false);
                match el.create_window(attrs) {
                    Ok(w) => {
                        exclude_from_capture(&w);
                        // Area-pick mode reads as such (#30).
                        w.set_cursor(CursorIcon::Crosshair);
                        let ow = OverlayWindow {
                            window: w,
                            disp: b,
                            selection: None,
                            snap: None,
                            cursor: (0.0, 0.0),
                            surface: None,
                            drawn: None,
                            shown: false,
                        };
                        self.ovls.insert(ow.window.id(), ow);
                    }
                    Err(e) => tracing::warn!("overlay window failed: {e}"),
                }
            }
            if self.bar_on.is_none() {
                let (cx, cy) = crate::win_focus::cursor().unwrap_or((0, 0));
                self.bar_on = self
                    .ovls
                    .iter()
                    .find(|(_, o)| o.disp.contains_point(cx, cy))
                    .or_else(|| self.ovls.iter().next())
                    .map(|(id, _)| *id);
            }
            // First frame drawn straight away, then shown (#28): a hidden
            // window gets no paint request of its own.
            let (mode, output, hover, bar_on) = (self.mode, self.output, self.hover, self.bar_on);
            for (id, ow) in &mut self.ovls {
                let bar = (bar_on == Some(*id)).then_some(Bar {
                    output,
                    mode,
                    hover,
                });
                if present(ow, mode, bar).is_err() {
                    tracing::warn!("overlay: first frame failed, showing the window anyway");
                }
                ow.shown = true;
                ow.window.set_visible(true);
                // Showing it reset the layered style (#35): paint again now,
                // so the first visible frame is the dim, not black.
                ow.drawn = None;
                let _ = present(ow, mode, bar);
            }
            if let Some(ow) = bar_on.and_then(|id| self.ovls.get(&id)) {
                ow.window.focus_window();
            }
            if self.ready_ms.is_none() && !self.ovls.is_empty() {
                self.ready_ms = Some(self.t0.elapsed().as_secs_f64() * 1000.0);
            }
            if self.ovls.is_empty() {
                el.exit();
            }
        }

        fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            match event {
                WindowEvent::CloseRequested => el.exit(),
                WindowEvent::RedrawRequested => {
                    let mode = self.mode;
                    let bar = (self.bar_on == Some(id)).then_some(Bar {
                        output: self.output,
                        mode: self.mode,
                        hover: self.hover,
                    });
                    if let Some(ow) = self.ovls.get_mut(&id) {
                        let _ = present(ow, mode, bar);
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    let Some(ow) = self.ovls.get_mut(&id) else {
                        return;
                    };
                    ow.cursor = (position.x, position.y);
                    if self.bar_on == Some(id) {
                        let sf = ow.window.scale_factor() as f32;
                        let w = ow.window.inner_size().width as i32;
                        let hv = bar_hit(sf, w, position.x, position.y);
                        if hv != self.hover {
                            // Arrow over the bar, crosshair elsewhere.
                            ow.window.set_cursor(if hv.is_some() {
                                CursorIcon::Pointer
                            } else {
                                CursorIcon::Crosshair
                            });
                            self.hover = hv;
                            ow.window.request_redraw();
                        }
                    }
                    let vx = ow.disp.left + position.x as i32;
                    let vy = ow.disp.top + position.y as i32;
                    match self.mode {
                        Mode::Picker => {}
                        Mode::Region | Mode::Ruler => {
                            if let Some((x0, y0)) = self.drag_from {
                                ow.selection = Some((
                                    f64::from(x0 - ow.disp.left),
                                    f64::from(y0 - ow.disp.top),
                                    position.x,
                                    position.y,
                                ));
                            }
                        }
                        Mode::Window => {
                            // Snap: smallest enumerated window under cursor.
                            ow.snap = self
                                .windows
                                .iter()
                                .filter(|w| !w.minimized)
                                .filter(|w| w.bounds.contains_point(vx, vy))
                                .min_by_key(|w| {
                                    i64::from(w.bounds.width()) * i64::from(w.bounds.height())
                                })
                                .map(|w| Self::to_local(&ow.disp, &w.bounds));
                        }
                        Mode::Screen => {
                            ow.snap = Some((
                                0.0,
                                0.0,
                                f64::from(ow.disp.width()),
                                f64::from(ow.disp.height()),
                            ));
                        }
                    }
                    ow.window.request_redraw();
                    // Hover highlights live on one screen: clear the others.
                    if self.mode != Mode::Region {
                        for (oid, other) in &mut self.ovls {
                            if *oid != id && other.snap.is_some() {
                                other.snap = None;
                                other.window.request_redraw();
                            }
                        }
                    }
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    let Some(ow) = self.ovls.get(&id) else {
                        return;
                    };
                    match (button, state) {
                        (MouseButton::Right, ElementState::Pressed) => {
                            if self.drag_from.is_some() {
                                // Restart: clear the drag.
                                self.drag_from = None;
                                for ow in self.ovls.values_mut() {
                                    ow.selection = None;
                                }
                                self.present_all();
                            } else {
                                el.exit(); // cancel
                            }
                        }
                        (MouseButton::Left, ElementState::Pressed) => {
                            if self.bar_on == Some(id) {
                                let sf = ow.window.scale_factor() as f32;
                                let w = ow.window.inner_size().width as i32;
                                if let Some(i) = bar_hit(sf, w, ow.cursor.0, ow.cursor.1) {
                                    match BAR_BTNS[i].0 {
                                        BarBtn::Out(o) => self.output = o,
                                        BarBtn::Shape(m) => {
                                            self.mode = m;
                                            for o in self.ovls.values_mut() {
                                                o.snap = None;
                                                o.selection = None;
                                            }
                                        }
                                        BarBtn::Close => el.exit(),
                                    }
                                    self.present_all();
                                    return;
                                }
                            }
                            match self.mode {
                                Mode::Picker => {
                                    let vx = ow.disp.left + ow.cursor.0 as i32;
                                    let vy = ow.disp.top + ow.cursor.1 as i32;
                                    if let Some((r, g, b)) = pixel_at(vx, vy) {
                                        self.info = Some(super::color_text(r, g, b));
                                    }
                                    el.exit();
                                }
                                Mode::Ruler => {
                                    self.drag_from = Some((
                                        ow.disp.left + ow.cursor.0 as i32,
                                        ow.disp.top + ow.cursor.1 as i32,
                                    ));
                                }
                                Mode::Region => {
                                    // Drag start in virtual-desktop px.
                                    self.drag_from = Some((
                                        ow.disp.left + ow.cursor.0 as i32,
                                        ow.disp.top + ow.cursor.1 as i32,
                                    ));
                                }
                                Mode::Window => {
                                    // Re-resolve the snapped window:
                                    // smallest window under the cursor.
                                    let vx = ow.disp.left + ow.cursor.0 as i32;
                                    let vy = ow.disp.top + ow.cursor.1 as i32;
                                    if let Some(w) = self
                                        .windows
                                        .iter()
                                        .filter(|w| !w.minimized)
                                        .filter(|w| w.bounds.contains_point(vx, vy))
                                        .min_by_key(|w| {
                                            i64::from(w.bounds.width())
                                                * i64::from(w.bounds.height())
                                        })
                                    {
                                        self.result = Some(CaptureTarget::Window(w.hwnd));
                                        el.exit();
                                    }
                                }
                                Mode::Screen => {
                                    let d = self.displays.iter().find(|d| {
                                        d.bounds_physical.contains_point(ow.disp.left, ow.disp.top)
                                    });
                                    if let Some(d) = d {
                                        self.result = Some(CaptureTarget::Display(d.id.clone()));
                                        el.exit();
                                    }
                                }
                            }
                        }
                        (MouseButton::Left, ElementState::Released) => {
                            if self.mode == Mode::Ruler
                                && let Some((x0, y0)) = self.drag_from
                            {
                                let x1 = ow.disp.left + ow.cursor.0 as i32;
                                let y1 = ow.disp.top + ow.cursor.1 as i32;
                                self.info = Some(super::measure_text(x1 - x0, y1 - y0));
                                el.exit();
                            }
                            if self.mode == Mode::Region && self.drag_from.is_some() {
                                if let Some(s) = ow.selection {
                                    let r = Self::to_virtual(ow, s);
                                    if !r.is_empty() {
                                        self.result = Some(CaptureTarget::Region(r));
                                    }
                                }
                                el.exit();
                            }
                        }
                        _ => {}
                    }
                }
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed =>
                {
                    match event.logical_key.as_ref() {
                        Key::Named(NamedKey::Escape) => el.exit(),
                        Key::Character(c) => match c.to_lowercase().as_str() {
                            "c" => self.output = Output::Shot,
                            "g" => self.output = Output::Gif,
                            "v" => self.output = Output::Video,
                            "r" => self.mode = Mode::Region,
                            "w" => self.mode = Mode::Window,
                            "s" => self.mode = Mode::Screen,
                            "p" => self.output = Output::Pin,
                            "i" => self.mode = Mode::Picker,
                            "l" => self.mode = Mode::Ruler,
                            _ => {}
                        },
                        _ => {}
                    }
                    self.present_all();
                }
                _ => {}
            }
            if el.exiting() {
                self.hide_all();
            }
        }

        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            el.set_control_flow(ControlFlow::Wait);
        }
    }

    /// Run an overlay session; blocks until confirm or cancel.
    pub fn run(
        displays: Vec<Display>,
        windows: Vec<WindowInfo>,
    ) -> Result<Option<Selection>, String> {
        let el = EventLoop::new().map_err(|e| e.to_string())?;
        let mut app = App {
            t0: Instant::now(),
            displays,
            windows,
            mode: Mode::Region,
            ovls: HashMap::new(),
            drag_from: None,
            result: None,
            ready_ms: None,
            output: Output::Shot,
            bar_on: None,
            hover: None,
            info: None,
            hidden_at: None,
        };
        el.run_app(&mut app).map_err(|e| e.to_string())?;
        if let Some(t) = app.hidden_at {
            tracing::info!(
                teardown_ms = t.elapsed().as_secs_f64() * 1000.0,
                "overlay hidden, event loop done"
            );
        }
        let output = app.output;
        let ready_ms = app.ready_ms.unwrap_or(f64::NAN);
        if let Some(info) = app.info {
            return Ok(Some(Selection {
                target: CaptureTarget::VirtualDesktop,
                output,
                ready_ms,
                info: Some(info),
            }));
        }
        Ok(app.result.map(|target| Selection {
            target,
            output,
            ready_ms,
            info: None,
        }))
    }

    /// A memory DC + 32-bit DIB kept for the whole overlay session.
    struct Surface {
        dc: *mut std::ffi::c_void,
        bmp: *mut std::ffi::c_void,
        old: *mut std::ffi::c_void,
        bits: *mut u32,
        w: i32,
        h: i32,
    }

    impl Surface {
        // SAFETY: plain GDI object creation; every failure path frees what
        // was created; the bits pointer lives as long as `bmp`.
        #[allow(unsafe_code)]
        fn new(w: i32, h: i32) -> Option<Self> {
            use windows_sys::Win32::Graphics::Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
                DIB_RGB_COLORS, DeleteDC, GetDC, ReleaseDC, SelectObject,
            };
            unsafe {
                let screen = GetDC(std::ptr::null_mut());
                let dc = CreateCompatibleDC(screen);
                ReleaseDC(std::ptr::null_mut(), screen);
                if dc.is_null() {
                    return None;
                }
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader.biSize =
                    u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(0);
                bmi.bmiHeader.biWidth = w;
                bmi.bmiHeader.biHeight = -h;
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;
                let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
                let bmp =
                    CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return None;
                }
                let old = SelectObject(dc, bmp);
                Some(Self {
                    dc,
                    bmp,
                    old,
                    bits: bits.cast(),
                    w,
                    h,
                })
            }
        }

        fn pixels(&mut self) -> &mut [u32] {
            // SAFETY: the DIB holds exactly w*h 32-bit pixels for our lifetime.
            #[allow(unsafe_code)]
            unsafe {
                std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
            }
        }
    }

    impl Drop for Surface {
        // SAFETY: objects created in `new`, released exactly once.
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            use windows_sys::Win32::Graphics::Gdi::{DeleteDC, DeleteObject, SelectObject};
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
                DeleteDC(self.dc);
            }
        }
    }

    /// Premultiplied BGRA pixel.
    /// The see-through part of the overlay (the selected region, the
    /// window or screen under the cursor). Alpha 1, not 0: a layered
    /// window lets clicks through where a pixel has alpha 0, so with 0 a
    /// click on the highlighted window or screen went to the app below
    /// and Window / Screen never captured (#56). 1/255 looks the same.
    pub(super) const SEE_THROUGH: u32 = 1 << 24;

    fn bgra(r: u8, g: u8, b: u8, a: u8) -> u32 {
        let pm = |c: u8| u32::from(c) * u32::from(a) / 255;
        (u32::from(a) << 24) | (pm(r) << 16) | (pm(g) << 8) | pm(b)
    }

    /// Fill `[x0,x1) x [y0,y1)` (clamped) with one pixel value.
    fn fill(px: &mut [u32], w: i32, h: i32, (x0, y0, x1, y1): (i32, i32, i32, i32), v: u32) {
        let (x0, x1) = (x0.clamp(0, w), x1.clamp(0, w));
        let (y0, y1) = (y0.clamp(0, h), y1.clamp(0, h));
        if x0 >= x1 {
            return;
        }
        for y in y0..y1 {
            let row = (y * w) as usize;
            px[row + x0 as usize..row + x1 as usize].fill(v);
        }
    }

    fn norm(s: (f64, f64, f64, f64)) -> (i32, i32, i32, i32) {
        let (x0, y0, x1, y1) = s;
        (
            x0.min(x1).round() as i32,
            y0.min(y1).round() as i32,
            x0.max(x1).round() as i32,
            y0.max(y1).round() as i32,
        )
    }

    /// Paint dim + selection + snap highlight into the layered window. The
    /// bitmap is reused, filled with plain memory writes (fast even in
    /// debug builds), and only repainted when what it shows changed.
    // SAFETY: the window handle is ours; GDI objects come from `Surface`.
    #[allow(unsafe_code)]
    fn present(ow: &mut OverlayWindow, mode: Mode, bar: Option<Bar>) -> Result<(), String> {
        use std::ffi::c_void;
        use windows_sys::Win32::Foundation::{HWND, POINT};
        use windows_sys::Win32::Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, GetDC, ReleaseDC,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, ULW_ALPHA, UpdateLayeredWindow,
            WS_EX_LAYERED,
        };

        let mode_tag = match mode {
            Mode::Region => 0,
            Mode::Window => 1,
            Mode::Screen => 2,
            Mode::Picker => 3,
            Mode::Ruler => 4,
        };
        let bar_tag = bar.map(|b| {
            let o = match b.output {
                Output::Shot => 0,
                Output::Gif => 1,
                Output::Video => 2,
                Output::Pin => 3,
            };
            (o, mode_tag, b.hover.map_or(255, |h| h as u8))
        });
        // The picker follows the cursor and the pixel under it.
        let probe = (mode == Mode::Picker).then(|| {
            let (cx, cy) = (ow.cursor.0 as i32, ow.cursor.1 as i32);
            let c = pixel_at(ow.disp.left + cx, ow.disp.top + cy).unwrap_or((0, 0, 0));
            (
                cx,
                cy,
                (u32::from(c.0) << 16) | (u32::from(c.1) << 8) | u32::from(c.2),
            )
        });
        let hwnd = match ow
            .window
            .window_handle()
            .map_err(|e| e.to_string())?
            .as_raw()
        {
            RawWindowHandle::Win32(h) => h.hwnd.get() as *mut c_void as HWND,
            _ => return Err("not a Win32 window".into()),
        };
        // winit rewrites the extended style when it shows the window, which
        // drops WS_EX_LAYERED: the window then shows opaque black until the
        // next change (#35). Repaint whenever the style was lost.
        // SAFETY: reading the style of our own window.
        let layered = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_LAYERED as isize != 0;
        let state: Drawn = (ow.selection, ow.snap, mode_tag, bar_tag, probe);
        if layered && ow.drawn == Some(state) {
            return Ok(());
        }
        let size = ow.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        let (w, h) = (size.width as i32, size.height as i32);
        if ow.surface.as_ref().is_none_or(|s| s.w != w || s.h != h) {
            ow.surface = Surface::new(w, h);
        }
        let sf = ow.window.scale_factor() as f32;
        let Some(surf) = ow.surface.as_mut() else {
            return Err("CreateDIBSection failed".into());
        };
        let pink = bgra(255, 45, 149, 255);
        let green = bgra(52, 211, 153, 255);
        {
            let px = surf.pixels();
            // Picker / ruler: almost clear (alpha 1 still takes the mouse).
            let tool = matches!(mode, Mode::Picker | Mode::Ruler);
            px.fill(if tool {
                SEE_THROUGH
            } else {
                bgra(10, 8, 14, 120)
            });
            let bw = (2.0 * sf).round().max(2.0) as i32;
            if mode == Mode::Ruler
                && let Some((x0, y0, x1, y1)) = ow.selection
            {
                // A thick pink segment with square ends.
                let steps = ((x1 - x0).abs().max((y1 - y0).abs()) as i32).max(1);
                for k in 0..=steps {
                    let t = f64::from(k) / f64::from(steps);
                    let (x, y) = ((x0 + (x1 - x0) * t) as i32, (y0 + (y1 - y0) * t) as i32);
                    fill(
                        px,
                        w,
                        h,
                        (x - bw / 2, y - bw / 2, x + bw - bw / 2, y + bw - bw / 2),
                        pink,
                    );
                }
                for (x, y) in [(x0 as i32, y0 as i32), (x1 as i32, y1 as i32)] {
                    fill(
                        px,
                        w,
                        h,
                        (x - 3 * bw, y - 3 * bw, x + 3 * bw, y + 3 * bw),
                        pink,
                    );
                }
            }
            if let Some((cx, cy, rgb)) = probe {
                // Swatch next to the cursor.
                let s = (34.0 * sf) as i32;
                let (sx, sy) = (cx + (18.0 * sf) as i32, cy + (18.0 * sf) as i32);
                let (r, g, b) = ((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
                fill(
                    px,
                    w,
                    h,
                    (sx - bw, sy - bw, sx + s + bw, sy + s + bw),
                    bgra(255, 255, 255, 255),
                );
                fill(px, w, h, (sx, sy, sx + s, sy + s), bgra(r, g, b, 255));
            }
            for (sel, color) in [
                (if tool { None } else { ow.selection }, pink),
                (ow.snap, green),
            ] {
                let Some(s) = sel else { continue };
                let (x0, y0, x1, y1) = norm(s);
                fill(px, w, h, (x0, y0, x1, y1), SEE_THROUGH);
                fill(px, w, h, (x0 - bw, y0 - bw, x1 + bw, y0), color);
                fill(px, w, h, (x0 - bw, y1, x1 + bw, y1 + bw), color);
                fill(px, w, h, (x0 - bw, y0, x0, y1), color);
                fill(px, w, h, (x1, y0, x1 + bw, y1), color);
            }
        }
        // Labels: size of the zone, and a one-line hint at the top.
        let bytes_len = (w * h * 4) as usize;
        let label = |surf: &mut Surface, x: f32, y: f32, text: &str, size: f32| {
            let (tw, th) = pixtray_annotate::text::measure(text, size, true);
            let pad = 6.0 * sf;
            let bx = (
                x as i32,
                y as i32,
                (x + tw + 2.0 * pad) as i32,
                (y + th + 2.0 * pad) as i32,
            );
            fill(surf.pixels(), w, h, bx, bgra(20, 16, 24, 235));
            // SAFETY: the DIB is w*h*4 bytes; white text is channel-order
            // independent so BGRA vs RGBA does not matter.
            let bytes =
                unsafe { std::slice::from_raw_parts_mut(surf.bits.cast::<u8>(), bytes_len) };
            pixtray_annotate::text::draw(
                bytes,
                w as u32,
                h as u32,
                x + pad,
                y + pad,
                text,
                size,
                true,
                [255, 255, 255, 255],
            );
        };
        if let Some((cx, cy, rgb)) = probe {
            let text = super::color_text((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
            let size = 13.0 * sf;
            label(
                surf,
                cx as f32 + 58.0 * sf,
                cy as f32 + 20.0 * sf,
                &text,
                size,
            );
        } else if mode == Mode::Ruler
            && let Some((x0, y0, x1, y1)) = ow.selection
        {
            let text = super::measure_text((x1 - x0) as i32, (y1 - y0) as i32);
            label(
                surf,
                x1 as f32 + 14.0 * sf,
                y1 as f32 + 14.0 * sf,
                &text,
                13.0 * sf,
            );
        } else if let Some(s) = ow.selection {
            let (x0, y0, x1, y1) = norm(s);
            let text = format!("{} × {}", x1 - x0, y1 - y0);
            let size = 13.0 * sf;
            let ly = if y1 + (34.0 * sf) as i32 > h {
                y0 - (30.0 * sf) as i32
            } else {
                y1 + (8.0 * sf) as i32
            };
            label(surf, x0.max(0) as f32, ly.max(0) as f32, &text, size);
        } else {
            let hint = match mode {
                Mode::Region => crate::i18n::t("Drag to select · W window · S screen · Esc cancel"),
                Mode::Window => crate::i18n::t("Click a window · R region · S screen · Esc cancel"),
                Mode::Screen => crate::i18n::t("Click a screen · R region · W window · Esc cancel"),
                Mode::Picker => crate::i18n::t("Click to copy the colour · Esc cancel"),
                Mode::Ruler => crate::i18n::t("Drag to measure · release copies it · Esc cancel"),
            };
            if bar.is_some() {
                let size = 12.5 * sf;
                let (tw, _) = pixtray_annotate::text::measure(hint, size, false);
                let bytes =
                    unsafe { std::slice::from_raw_parts_mut(surf.bits.cast::<u8>(), bytes_len) };
                pixtray_annotate::text::draw(
                    bytes,
                    w as u32,
                    h as u32,
                    (w as f32 - tw) / 2.0,
                    72.0 * sf,
                    hint,
                    size,
                    false,
                    [255, 255, 255, 255],
                );
            }
        }
        // The bar: Screenshot | GIF | Video   Region | Window | Screen   Esc
        if let Some(b) = bar {
            let rects = bar_layout(sf, w);
            if let (Some(first), Some(last)) = (rects.first(), rects.last()) {
                let p = (6.0 * sf) as i32;
                fill(
                    surf.pixels(),
                    w,
                    h,
                    (first.1.0 - p, first.1.1 - p, last.1.2 + p, last.1.3 + p),
                    bgra(19, 16, 22, 240),
                );
            }
            for (i, (btn, (x0, y0, x1, y1))) in rects.iter().enumerate() {
                let active = match btn {
                    BarBtn::Out(o) => *o == b.output,
                    BarBtn::Shape(m) => *m == b.mode,
                    BarBtn::Close => false,
                };
                let bg = if active {
                    Some(bgra(255, 45, 149, 255))
                } else if b.hover == Some(i) {
                    Some(bgra(60, 52, 66, 255))
                } else {
                    None
                };
                if let Some(c) = bg {
                    fill(surf.pixels(), w, h, (*x0, *y0, *x1, *y1), c);
                }
                // SAFETY: the DIB is w*h*4 bytes.
                let bytes =
                    unsafe { std::slice::from_raw_parts_mut(surf.bits.cast::<u8>(), bytes_len) };
                draw_icon(bytes, w, h, *btn, (*x0, *y0, *x1, *y1), sf);
            }
            // The hovered button's name under the bar (a tooltip).
            if let Some(i) = b.hover
                && let Some((_, (x0, _, x1, y1))) = rects.get(i)
            {
                let label = crate::i18n::t(BAR_BTNS[i].1);
                let size = 13.0 * sf;
                let (tw, th) = pixtray_annotate::text::measure(label, size, true);
                let (px, py) = (8.0 * sf, 5.0 * sf);
                let cx = (*x0 + *x1) as f32 / 2.0;
                let bx0 = (cx - tw / 2.0 - px).max(0.0);
                let by0 = *y1 as f32 + 10.0 * sf;
                fill(
                    surf.pixels(),
                    w,
                    h,
                    (
                        bx0 as i32,
                        by0 as i32,
                        (bx0 + tw + 2.0 * px) as i32,
                        (by0 + th + 2.0 * py) as i32,
                    ),
                    bgra(19, 16, 22, 240),
                );
                // SAFETY: the DIB is w*h*4 bytes; white text is channel-order independent.
                let bytes =
                    unsafe { std::slice::from_raw_parts_mut(surf.bits.cast::<u8>(), bytes_len) };
                pixtray_annotate::text::draw(
                    bytes,
                    w as u32,
                    h as u32,
                    bx0 + px,
                    by0 + py,
                    label,
                    size,
                    true,
                    [255, 255, 255, 255],
                );
            }
        }

        let pos = ow.window.outer_position().map_err(|e| e.to_string())?;
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED as isize == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
            }
            let hdc_screen = GetDC(std::ptr::null_mut());
            let pt_dst = POINT { x: pos.x, y: pos.y };
            let pt_src = POINT { x: 0, y: 0 };
            let sz = windows_sys::Win32::Foundation::SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = UpdateLayeredWindow(
                hwnd, hdc_screen, &pt_dst, &sz, surf.dc, &pt_src, 0, &blend, ULW_ALPHA,
            );
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            if ok == 0 {
                return Err("UpdateLayeredWindow failed".into());
            }
        }
        ow.drawn = Some(state);
        Ok(())
    }
}

/// Interactive region/window/screen selection (Windows).
#[cfg(target_os = "windows")]
pub fn select(
    displays: Vec<Display>,
    windows: Vec<WindowInfo>,
) -> Result<Option<Selection>, String> {
    imp::run(displays, windows)
}

/// Non-Windows stub: interactive overlay is not implemented off Windows.
#[cfg(not(target_os = "windows"))]
pub fn select(
    _displays: Vec<Display>,
    _windows: Vec<WindowInfo>,
) -> Result<Option<Selection>, String> {
    Err("interactive overlay is Windows-only for MVP".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_and_measure_texts() {
        assert_eq!(
            color_text(255, 45, 149),
            "#FF2D95  rgb(255, 45, 149)  hsl(330, 100%, 59%)"
        );
        assert_eq!(color_text(0, 0, 0), "#000000  rgb(0, 0, 0)  hsl(0, 0%, 0%)");
        assert_eq!(
            color_text(65, 105, 225),
            "#4169E1  rgb(65, 105, 225)  hsl(225, 73%, 57%)"
        );
        assert_eq!(measure_text(300, -400), "300 × 400 px · 500.0 px");
    }

    /// #56: the highlighted window or screen must still take the click.
    #[cfg(target_os = "windows")]
    #[test]
    fn see_through_pixels_still_take_the_mouse() {
        assert_eq!(imp::SEE_THROUGH >> 24, 1, "alpha 0 lets clicks through");
        assert_eq!(imp::SEE_THROUGH & 0x00FF_FFFF, 0, "black, premultiplied");
    }
}
