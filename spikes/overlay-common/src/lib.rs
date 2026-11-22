//! Native region-selection overlay shared by the two F3 GUI spikes.
//!
//! The selection overlay is native in *both* candidate architectures (task F3:
//! "L'overlay de sélection est natif dans tous les cas"), so both spikes drive
//! this exact code. What differs is the settings/editor stack around it.
//!
//! One topmost layered window per monitor, per-pixel alpha via
//! `UpdateLayeredWindow`, rubber-band selection drawn with tiny-skia.
//! `Esc` or the auto-close deadline dismisses the session.

use std::time::{Duration, Instant};

/// Global hotkey used by both spikes: `Ctrl+Shift+F10`.
pub const HOTKEY_LABEL: &str = "Ctrl+Shift+F10";

/// One overlay session, measured.
#[derive(Debug, Clone)]
pub struct OverlayReport {
    /// Trigger-to-visible latency in milliseconds (all windows painted).
    pub ready_ms: f64,
    /// Number of overlay windows created (one per monitor).
    pub window_count: usize,
}

/// Run one overlay session on the current thread.
///
/// `t0` is the instant the trigger fired (hotkey callback or simulated
/// trigger). The function blocks until the user presses `Esc`, releases a
/// finished selection, or `auto_close` elapses.
///
/// Spawns one winit `EventLoop` for the session; on Windows event loops may
/// live on any thread, so callers typically spawn a dedicated thread.
#[cfg(windows)]
pub fn run_overlay(
    t0: Instant,
    auto_close: Option<Duration>,
    tag: &str,
) -> Result<OverlayReport, String> {
    windows_impl::run(t0, auto_close, tag)
}

/// Fallback so the crate still compiles off Windows.
#[cfg(not(windows))]
pub fn run_overlay(
    _t0: Instant,
    _auto_close: Option<Duration>,
    _tag: &str,
) -> Result<OverlayReport, String> {
    Err("overlay spike is Windows-only".to_string())
}

/// Measure `iterations` back-to-back overlay sessions and print statistics.
///
/// Each session self-closes after `auto_close`; latency is measured from a
/// simulated trigger taken immediately before `EventLoop` creation, which is
/// the same code path a global-hotkey callback drives.
pub fn self_test(iterations: usize, auto_close: Duration) -> Vec<f64> {
    let mut samples = Vec::with_capacity(iterations);
    for i in 0..iterations {
        let t0 = Instant::now();
        match run_overlay(t0, Some(auto_close), "selftest") {
            Ok(report) => {
                println!(
                    "SELFTEST iteration={} ready_ms={:.1} windows={}",
                    i, report.ready_ms, report.window_count
                );
                samples.push(report.ready_ms);
            }
            Err(e) => eprintln!("SELFTEST iteration={i} error={e}"),
        }
    }
    if !samples.is_empty() {
        let mut sorted = samples.clone();
        sorted.sort_by(f64::total_cmp);
        let median = sorted[sorted.len() / 2];
        let min = sorted[0];
        let max = sorted[sorted.len() - 1];
        println!("SELFTEST_RESULT n={} median_ms={:.1} min_ms={:.1} max_ms={:.1}", samples.len(), median, min, max);
    }
    samples
}

/// Register the shared global hotkey; `on_fire` runs on a background thread.
pub fn register_hotkey(
    on_fire: impl Fn() + Send + 'static,
) -> Result<global_hotkey::GlobalHotKeyManager, String> {
    use global_hotkey::{
        GlobalHotKeyEvent, GlobalHotKeyManager,
        hotkey::{Code, HotKey, Modifiers},
    };

    let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    let hotkey = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::F10);
    manager.register(hotkey).map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        while GlobalHotKeyEvent::receiver().recv().is_ok() {
            on_fire();
        }
    });
    Ok(manager)
}

#[cfg(windows)]
mod windows_impl {
    use super::{OverlayReport, Duration, Instant};
    use std::collections::HashMap;
    use tiny_skia::{Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};
    use winit::application::ApplicationHandler;
    use winit::dpi::{PhysicalPosition, PhysicalSize};
    use winit::event::{ElementState, MouseButton, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::keyboard::{Key, NamedKey};
    use winit::window::{Window, WindowId, WindowLevel};

    struct OverlayWindow {
        window: Window,
        selection: Option<(f64, f64, f64, f64)>,
        last_cursor: (f64, f64),
    }

    struct App {
        t0: Instant,
        auto_close: Option<Instant>,
        windows: HashMap<WindowId, OverlayWindow>,
        drag_from: Option<(f64, f64)>,
        ready_ms: Option<f64>,
    }

    impl ApplicationHandler for App {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            for monitor in event_loop.available_monitors() {
                let size = monitor.size();
                let pos = monitor.position();
                let attrs = Window::default_attributes()
                    .with_title("pixtray-spike-overlay")
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_inner_size(PhysicalSize::new(size.width, size.height))
                    .with_position(PhysicalPosition::new(pos.x, pos.y));
                match event_loop.create_window(attrs) {
                    Ok(window) => {
                        if let Err(e) = present(&window, None) {
                            eprintln!("OVERLAY present error: {e}");
                            continue;
                        }
                        self.windows.insert(
                            window.id(),
                            OverlayWindow { window, selection: None, last_cursor: (0.0, 0.0) },
                        );
                    }
                    Err(e) => eprintln!("OVERLAY create_window error: {e}"),
                }
            }
            if self.ready_ms.is_none() && !self.windows.is_empty() {
                let ms = self.t0.elapsed().as_secs_f64() * 1000.0;
                self.ready_ms = Some(ms);
                println!("OVERLAY_READY ms={ms:.1} windows={}", self.windows.len());
            }
            if self.windows.is_empty() {
                event_loop.exit();
            }
        }

        fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            match event {
                WindowEvent::CloseRequested => event_loop.exit(),
                WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                    match state {
                        ElementState::Pressed => {
                            if let Some(ow) = self.windows.get(&id) {
                                self.drag_from = Some(ow.last_cursor);
                            }
                        }
                        // Releasing after a drag stands in for "capture taken".
                        ElementState::Released => {
                            if self.drag_from.is_some() {
                                event_loop.exit();
                            }
                        }
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    let mut repaint = false;
                    if let Some(ow) = self.windows.get_mut(&id) {
                        ow.last_cursor = (position.x, position.y);
                        if let Some((x0, y0)) = self.drag_from {
                            ow.selection = Some((x0, y0, position.x, position.y));
                            repaint = true;
                        }
                    }
                    if repaint {
                        if let Some(ow) = self.windows.get(&id) {
                            let _ = present(&ow.window, ow.selection);
                        }
                    }
                }
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed
                        && matches!(event.logical_key, Key::Named(NamedKey::Escape)) =>
                {
                    event_loop.exit();
                }
                _ => {}
            }
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            if let Some(deadline) = self.auto_close {
                if Instant::now() >= deadline {
                    event_loop.exit();
                } else {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                }
            } else {
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        }
    }

    pub fn run(t0: Instant, auto_close: Option<Duration>, _tag: &str) -> Result<OverlayReport, String> {
        let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
        let mut app = App {
            t0,
            auto_close: auto_close.map(|d| Instant::now() + d),
            windows: HashMap::new(),
            drag_from: None,
            ready_ms: None,
        };
        event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
        Ok(OverlayReport {
            ready_ms: app.ready_ms.unwrap_or(f64::NAN),
            window_count: app.windows.len(),
        })
    }

    /// Render the dim + optional selection rect into the window via
    /// `UpdateLayeredWindow` (per-pixel alpha, the production approach).
    fn present(window: &Window, selection: Option<(f64, f64, f64, f64)>) -> Result<(), String> {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows_sys::Win32::Foundation::{HWND, POINT};
        use windows_sys::Win32::Graphics::Gdi::*;
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(());
        }
        let (w, h) = (size.width as i32, size.height as i32);

        let mut pixmap = Pixmap::new(size.width, size.height).ok_or("pixmap alloc failed")?;
        let mut dim = Paint::default();
        dim.set_color_rgba8(10, 10, 14, 130);
        let full = Rect::from_xywh(0.0, 0.0, size.width as f32, size.height as f32)
            .ok_or("bad rect")?;
        pixmap.fill_rect(full, &dim, Transform::identity(), None);

        if let Some((x0, y0, x1, y1)) = selection {
            let (rx, ry) = (x0.min(x1) as f32, y0.min(y1) as f32);
            let (rw, rh) = ((x1 - x0).abs() as f32, (y1 - y0).abs() as f32);
            if let Some(rect) = Rect::from_xywh(rx, ry, rw, rh) {
                let mut clear = Paint::default();
                clear.set_color_rgba8(0, 0, 0, 0);
                clear.blend_mode = tiny_skia::BlendMode::Clear;
                pixmap.fill_rect(rect, &clear, Transform::identity(), None);
                let mut border = Paint::default();
                border.set_color_rgba8(0, 120, 215, 255);
                let mut pb = PathBuilder::new();
                pb.push_rect(rect);
                if let Some(path) = pb.finish() {
                    let mut stroke = Stroke::default();
                    stroke.width = 2.0;
                    pixmap.stroke_path(&path, &border, &stroke, Transform::identity(), None);
                }
            }
        }

        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => h.hwnd.get() as HWND,
            _ => return Err("not a Win32 window".to_string()),
        };

        unsafe {
            // Layered window style enables per-pixel alpha compositing.
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);

            let hdc_screen = GetDC(std::ptr::null_mut::<c_void>() as HWND);
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            let hdr = &mut bmi.bmiHeader;
            hdr.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            hdr.biWidth = w;
            hdr.biHeight = -h; // top-down
            hdr.biPlanes = 1;
            hdr.biBitCount = 32;
            hdr.biCompression = BI_RGB;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(
                hdc_mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut::<c_void>() as *mut c_void,
                0,
            );
            if dib.is_null() || bits.is_null() {
                DeleteDC(hdc_mem);
                ReleaseDC(std::ptr::null_mut::<c_void>() as HWND, hdc_screen);
                return Err("CreateDIBSection failed".to_string());
            }

            // tiny-skia premultiplied RGBA -> GDI premultiplied BGRA.
            let dst = bits as *mut u8;
            for (i, px) in pixmap.pixels().iter().enumerate() {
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
                hwnd,
                hdc_screen,
                &pt_dst,
                &sz,
                hdc_mem,
                &pt_src,
                0,
                &blend,
                ULW_ALPHA,
            );
            SelectObject(hdc_mem, old);
            DeleteObject(dib);
            DeleteDC(hdc_mem);
            ReleaseDC(std::ptr::null_mut::<c_void>() as HWND, hdc_screen);
            if ok == 0 {
                return Err("UpdateLayeredWindow failed".to_string());
            }
        }
        Ok(())
    }
}
