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

use pixtray_capture::{CaptureTarget, Display, Rect, WindowInfo};

/// Outcome of an overlay session.
pub struct Selection {
    /// What the user picked.
    pub target: CaptureTarget,
    /// Trigger-to-visible latency (spec target: < 150 ms).
    pub ready_ms: f64,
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
    clippy::missing_panics_doc
)]
mod imp {
    use super::{CaptureTarget, Display, Rect, Selection, WindowInfo};
    use std::collections::HashMap;
    use std::time::Instant;
    use tiny_skia::{Paint, PathBuilder, Pixmap, Rect as SkRect, Stroke, Transform};
    use winit::application::ApplicationHandler;
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::event::{ElementState, MouseButton, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::keyboard::{Key, NamedKey};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::{Window, WindowId, WindowLevel};

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Region,
        Window,
        Screen,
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
    }

    struct App {
        t0: Instant,
        displays: Vec<Display>,
        windows: Vec<WindowInfo>,
        mode: Mode,
        ovls: HashMap<WindowId, OverlayWindow>,
        drag_from: Option<(i32, i32)>, // virtual-desktop px
        result: Option<CaptureTarget>,
        ready_ms: Option<f64>,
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

        fn present_all(&self) {
            for ow in self.ovls.values() {
                let _ = present(&ow.window, ow.selection, ow.snap);
            }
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
                    .with_position(PhysicalPosition::new(b.left, b.top));
                match el.create_window(attrs) {
                    Ok(w) => {
                        let _ = present(&w, None, None);
                        self.ovls.insert(
                            w.id(),
                            OverlayWindow {
                                window: w,
                                disp: b,
                                selection: None,
                                snap: None,
                                cursor: (0.0, 0.0),
                            },
                        );
                    }
                    Err(e) => tracing::warn!("overlay window failed: {e}"),
                }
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
                WindowEvent::CursorMoved { position, .. } => {
                    let Some(ow) = self.ovls.get_mut(&id) else {
                        return;
                    };
                    ow.cursor = (position.x, position.y);
                    let vx = ow.disp.left + position.x as i32;
                    let vy = ow.disp.top + position.y as i32;
                    match self.mode {
                        Mode::Region => {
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
                    self.present_all();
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
                            match self.mode {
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
                            "r" => self.mode = Mode::Region,
                            "w" => self.mode = Mode::Window,
                            "s" => self.mode = Mode::Screen,
                            _ => {}
                        },
                        _ => {}
                    }
                    self.present_all();
                }
                _ => {}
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
        };
        el.run_app(&mut app).map_err(|e| e.to_string())?;
        Ok(app.result.map(|target| Selection {
            target,
            ready_ms: app.ready_ms.unwrap_or(f64::NAN),
        }))
    }

    /// Paint dim + selection + snap highlight into the layered window.
    // SAFETY: all handles are owned/borrowed for this call only; the DIB is
    // deleted before return; `bits` points at `w*h*4` allocated bytes.
    #[allow(unsafe_code)]
    fn present(
        window: &Window,
        selection: Option<(f64, f64, f64, f64)>,
        snap: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), String> {
        use std::ffi::c_void;
        use windows_sys::Win32::Foundation::{HWND, POINT};
        use windows_sys::Win32::Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
            CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
            ReleaseDC, SelectObject,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, ULW_ALPHA, UpdateLayeredWindow,
            WS_EX_LAYERED,
        };

        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        let (w, h) = (size.width as i32, size.height as i32);

        let mut pm = Pixmap::new(size.width, size.height).ok_or("pixmap alloc failed")?;
        let full =
            SkRect::from_xywh(0.0, 0.0, size.width as f32, size.height as f32).ok_or("bad rect")?;
        let mut dim = Paint::default();
        dim.set_color_rgba8(10, 10, 14, 120);
        pm.fill_rect(full, &dim, Transform::identity(), None);

        let paint_rect = |pm: &mut Pixmap, s: (f64, f64, f64, f64), r: u8, g: u8, b: u8| {
            let (x0, y0, x1, y1) = s;
            if let Some(rect) = SkRect::from_xywh(
                x0.min(x1) as f32,
                y0.min(y1) as f32,
                (x1 - x0).abs() as f32,
                (y1 - y0).abs() as f32,
            ) {
                let mut clear = Paint::default();
                clear.set_color_rgba8(0, 0, 0, 0);
                clear.blend_mode = tiny_skia::BlendMode::Clear;
                pm.fill_rect(rect, &clear, Transform::identity(), None);
                let mut border = Paint::default();
                border.set_color_rgba8(r, g, b, 255);
                let mut pb = PathBuilder::new();
                pb.push_rect(rect);
                if let Some(path) = pb.finish() {
                    let stroke = Stroke {
                        width: 2.0,
                        ..Stroke::default()
                    };
                    pm.stroke_path(&path, &border, &stroke, Transform::identity(), None);
                }
            }
        };
        if let Some(s) = selection {
            paint_rect(&mut pm, s, 0, 120, 215);
        }
        if let Some(s) = snap {
            paint_rect(&mut pm, s, 0, 220, 130);
        }

        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => h.hwnd.get() as *mut c_void as HWND,
            _ => return Err("not a Win32 window".into()),
        };

        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
            let hdc_screen = GetDC(std::ptr::null_mut());
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            let hdr = &mut bmi.bmiHeader;
            hdr.biSize = u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(0);
            hdr.biWidth = w;
            hdr.biHeight = -h;
            hdr.biPlanes = 1;
            hdr.biBitCount = 32;
            hdr.biCompression = BI_RGB;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(
                hdc_mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if dib.is_null() || bits.is_null() {
                DeleteDC(hdc_mem);
                ReleaseDC(std::ptr::null_mut(), hdc_screen);
                return Err("CreateDIBSection failed".into());
            }
            let dst = bits as *mut u8;
            for (i, px) in pm.pixels().iter().enumerate() {
                let o = dst.add(i * 4);
                *o = px.blue();
                *o.add(1) = px.green();
                *o.add(2) = px.red();
                *o.add(3) = px.alpha();
            }
            let old = SelectObject(hdc_mem, dib);
            let pos = window.outer_position().map_err(|e| e.to_string())?;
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
                hwnd, hdc_screen, &pt_dst, &sz, hdc_mem, &pt_src, 0, &blend, ULW_ALPHA,
            );
            SelectObject(hdc_mem, old);
            DeleteObject(dib);
            DeleteDC(hdc_mem);
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            if ok == 0 {
                return Err("UpdateLayeredWindow failed".into());
            }
        }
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
