//! C10: a capture pinned on screen (`pixtray pin <image> --at x,y`): a
//! topmost borderless window showing the image where it was taken.
//!
//! Drag to move it, wheel to zoom, Ctrl+wheel for opacity, `T` to let
//! clicks go through it (and back), `0` for 100 %, Ctrl+C to copy the
//! image, Esc or a double click to close. Its own process: each pin is
//! independent of the tray and of the other pins.

#![cfg(target_os = "windows")]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId, WindowLevel};

struct App {
    img: Pixmap,
    rgba: (u32, u32, Vec<u8>),
    at: (i32, i32),
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    ctx_keep: Option<softbuffer::Context<Rc<Window>>>,
    zoom: f32,
    opacity: u8,
    through: bool,
    mods: ModifiersState,
    /// Cursor (screen) and window position when the drag started.
    drag: Option<((i32, i32), (i32, i32))>,
    last_click: Option<Instant>,
}

fn hwnd(w: &Window) -> Option<*mut std::ffi::c_void> {
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

/// Layered window opacity and click-through.
#[allow(unsafe_code)]
fn apply_style(w: &Window, opacity: u8, through: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongPtrW,
        WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };
    let Some(h) = hwnd(w) else { return };
    // SAFETY: our own live window; only style bits and the layer alpha
    // change.
    unsafe {
        let mut ex = GetWindowLongPtrW(h, GWL_EXSTYLE) | WS_EX_LAYERED as isize;
        if through {
            ex |= WS_EX_TRANSPARENT as isize;
        } else {
            ex &= !(WS_EX_TRANSPARENT as isize);
        }
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
        SetLayeredWindowAttributes(h, 0, opacity, LWA_ALPHA);
    }
}

impl App {
    fn size(&self) -> (u32, u32) {
        (
            ((self.img.width() as f32 * self.zoom).round() as u32).max(16),
            ((self.img.height() as f32 * self.zoom).round() as u32).max(16),
        )
    }

    fn set_zoom(&mut self, z: f32) {
        self.zoom = z.clamp(0.1, 4.0);
        let (w, h) = self.size();
        if let Some(win) = &self.window {
            let _ = win.request_inner_size(PhysicalSize::new(w, h));
            win.request_redraw();
        }
    }

    fn paint(&mut self) {
        let (Some(win), Some(surface)) = (&self.window, self.surface.as_mut()) else {
            return;
        };
        let size = win.inner_size();
        let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };
        if surface.resize(nw, nh).is_err() {
            return;
        }
        let Some(mut pm) = Pixmap::new(size.width, size.height) else {
            return;
        };
        let (sx, sy) = (
            size.width as f32 / self.img.width() as f32,
            size.height as f32 / self.img.height() as f32,
        );
        pm.draw_pixmap(
            0,
            0,
            self.img.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..PixmapPaint::default()
            },
            Transform::from_scale(sx, sy),
            None,
        );
        // 1 px pink frame so the pin reads as a pin.
        let (w, h) = (size.width, size.height);
        if let Ok(mut buf) = surface.buffer_mut() {
            for (i, (d, s)) in buf.iter_mut().zip(pm.data().chunks_exact(4)).enumerate() {
                let (x, y) = (i as u32 % w, i as u32 / w);
                *d = if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                    0x00FF_2D95
                } else {
                    (u32::from(s[0]) << 16) | (u32::from(s[1]) << 8) | u32::from(s[2])
                };
            }
            let _ = buf.present();
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let (w, h) = self.size();
        let attrs = Window::default_attributes()
            .with_title("PixTray pin")
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(PhysicalSize::new(w, h))
            .with_position(PhysicalPosition::new(self.at.0, self.at.1));
        let Ok(win) = el.create_window(attrs) else {
            el.exit();
            return;
        };
        let win = Rc::new(win);
        apply_style(&win, self.opacity, self.through);
        let Ok(ctx) = softbuffer::Context::new(win.clone()) else {
            el.exit();
            return;
        };
        let Ok(surface) = softbuffer::Surface::new(&ctx, win.clone()) else {
            el.exit();
            return;
        };
        win.request_redraw();
        self.window = Some(win);
        self.surface = Some(surface);
        self.ctx_keep = Some(ctx);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested | WindowEvent::Resized(_) => self.paint(),
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    if self
                        .last_click
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(350))
                    {
                        el.exit();
                        return;
                    }
                    self.last_click = Some(Instant::now());
                    let cur = crate::win_focus::cursor().unwrap_or((0, 0));
                    let pos = self
                        .window
                        .as_ref()
                        .and_then(|w| w.outer_position().ok())
                        .map_or((0, 0), |p| (p.x, p.y));
                    self.drag = Some((cur, pos));
                }
                ElementState::Released => self.drag = None,
            },
            WindowEvent::CursorMoved { .. } => {
                if let (Some((c0, p0)), Some(win)) = (self.drag, &self.window) {
                    let cur = crate::win_focus::cursor().unwrap_or(c0);
                    win.set_outer_position(PhysicalPosition::new(
                        p0.0 + cur.0 - c0.0,
                        p0.1 + cur.1 - c0.1,
                    ));
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let up = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y > 0.0,
                    MouseScrollDelta::PixelDelta(p) => p.y > 0.0,
                };
                if self.mods.control_key() {
                    self.opacity = if up {
                        self.opacity.saturating_add(25)
                    } else {
                        self.opacity.saturating_sub(25).max(40)
                    };
                    if let Some(w) = &self.window {
                        apply_style(w, self.opacity, self.through);
                    }
                } else {
                    self.set_zoom(self.zoom * if up { 1.1 } else { 1.0 / 1.1 });
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key.as_ref() {
                    Key::Named(NamedKey::Escape) => el.exit(),
                    Key::Character(c) => match c.to_lowercase().as_str() {
                        "0" => self.set_zoom(1.0),
                        "t" => {
                            self.through = !self.through;
                            if let Some(w) = &self.window {
                                apply_style(w, self.opacity, self.through);
                            }
                        }
                        "c" if self.mods.control_key() => {
                            let (w, h, px) = &self.rgba;
                            let _ = arboard::Clipboard::new().and_then(|mut cb| {
                                cb.set_image(arboard::ImageData {
                                    width: *w as usize,
                                    height: *h as usize,
                                    bytes: std::borrow::Cow::Borrowed(px),
                                })
                            });
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// Show `image` pinned at `at` (virtual-desktop px) until closed; blocks.
pub fn run(image: &std::path::Path, at: (i32, i32)) -> Result<(), String> {
    let img = image::open(image).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = img.dimensions();
    let rgba = img.into_raw();
    let mut pm = Pixmap::new(w, h).ok_or("empty image")?;
    for (d, s) in pm.pixels_mut().iter_mut().zip(rgba.chunks_exact(4)) {
        *d = tiny_skia::ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
    }
    let el = EventLoop::new().map_err(|e| e.to_string())?;
    let mut app = App {
        img: pm,
        rgba: (w, h, rgba),
        at,
        window: None,
        surface: None,
        ctx_keep: None,
        zoom: 1.0,
        opacity: 255,
        through: false,
        mods: ModifiersState::empty(),
        drag: None,
        last_click: None,
    };
    el.run_app(&mut app).map_err(|e| e.to_string())
}
