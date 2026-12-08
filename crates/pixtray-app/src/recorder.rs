//! GIF / video recording UI (`pixtray record`): a pink frame around the
//! recorded area and a small control (red dot, timer, Stop) next to it.
//! Both are marked `WDA_EXCLUDEFROMCAPTURE`, so they never show up in the
//! file. Click the control or press Esc to stop; GIFs stop by themselves
//! after a minute.
//!
//! Its own process: the capture overlay already used this process's only
//! winit event loop.

#![cfg(target_os = "windows")]
#![allow(
    clippy::many_single_char_names,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pixtray_media::{Area, MediaKind, Recorder, Recording};

/// Settings for one recording.
#[derive(Debug, Clone, Default)]
pub struct RecordOpts {
    /// Stop by itself after this long.
    pub max: Option<Duration>,
    /// Stop when this file appears (an agent's `stop_recording`).
    pub stop_file: Option<std::path::PathBuf>,
    /// Recording for this MCP client: windows hidden from it are blacked
    /// out live in the file.
    pub agent: Option<String>,
    /// Record the microphone set in Settings > Recording (MP4 only). The
    /// overlay sets it from the settings; an agent must ask for it and
    /// be allowed (#27).
    pub audio: bool,
}
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId, WindowLevel};

/// Frame thickness around the area, physical px.
const EDGE: i32 = 3;
/// Control size, 96-dpi px.
const CTRL: (f64, f64) = (230.0, 46.0);

struct Win {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    _ctx: softbuffer::Context<Rc<Window>>,
    control: bool,
}

struct App {
    area: Area,
    kind: MediaKind,
    out: std::path::PathBuf,
    wins: Vec<Win>,
    rec: Option<Recorder>,
    result: Option<Result<Recording, String>>,
    stopping: bool,
    last_tick: Instant,
    media: pixtray_media::Options,
    stop_file: Option<std::path::PathBuf>,
}

/// `WDA_EXCLUDEFROMCAPTURE`: keep a window out of every screen capture.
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

impl App {
    fn make(&mut self, el: &ActiveEventLoop, pos: (i32, i32), size: (u32, u32), control: bool) {
        let attrs = Window::default_attributes()
            .with_title("PixTray")
            .with_decorations(false)
            .with_resizable(false)
            .with_active(control)
            .with_skip_taskbar(true)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(PhysicalSize::new(size.0.max(1), size.1.max(1)))
            .with_position(PhysicalPosition::new(pos.0, pos.1));
        let Ok(w) = el.create_window(attrs) else {
            return;
        };
        let window = Rc::new(w);
        exclude_from_capture(&window);
        let Ok(ctx) = softbuffer::Context::new(window.clone()) else {
            return;
        };
        let Ok(surface) = softbuffer::Surface::new(&ctx, window.clone()) else {
            return;
        };
        window.request_redraw();
        self.wins.push(Win {
            window,
            surface,
            _ctx: ctx,
            control,
        });
    }

    fn stop(&mut self, el: &ActiveEventLoop) {
        if self.stopping {
            return;
        }
        self.stopping = true;
        for w in &self.wins {
            w.window.request_redraw();
        }
        if let Some(r) = self.rec.take() {
            self.result = Some(r.stop().map_err(|e| e.to_string()));
        }
        el.exit();
    }

    fn paint(&mut self, id: WindowId) {
        let elapsed = self.rec.as_ref().map_or(Duration::ZERO, Recorder::elapsed);
        let stopping = self.stopping;
        let kind = self.kind;
        let Some(w) = self.wins.iter_mut().find(|w| w.window.id() == id) else {
            return;
        };
        let size = w.window.inner_size();
        let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };
        if w.surface.resize(nw, nh).is_err() {
            return;
        }
        let Some(mut pm) = Pixmap::new(size.width, size.height) else {
            return;
        };
        if w.control {
            draw_control(
                &mut pm,
                w.window.scale_factor() as f32,
                elapsed,
                stopping,
                kind,
            );
        } else {
            pm.fill(tiny_skia::Color::from_rgba8(255, 45, 149, 255));
        }
        if let Ok(mut buf) = w.surface.buffer_mut() {
            for (d, s) in buf.iter_mut().zip(pm.data().chunks_exact(4)) {
                *d = (u32::from(s[0]) << 16) | (u32::from(s[1]) << 8) | u32::from(s[2]);
            }
            let _ = buf.present();
        }
    }
}

fn draw_control(pm: &mut Pixmap, sf: f32, elapsed: Duration, stopping: bool, kind: MediaKind) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    pm.fill(tiny_skia::Color::from_rgba8(19, 16, 22, 255));
    let mut red = Paint::default();
    red.set_color_rgba8(244, 63, 94, 255);
    red.anti_alias = true;
    // Blinking dot while recording.
    if (stopping || (elapsed.as_millis() / 500).is_multiple_of(2))
        && let Some(c) = PathBuilder::from_circle(20.0 * sf, h / 2.0, 6.0 * sf)
    {
        pm.fill_path(&c, &red, FillRule::Winding, Transform::identity(), None);
    }
    let secs = elapsed.as_secs();
    let label = if stopping {
        crate::i18n::t("Saving…").to_string()
    } else {
        format!(
            "{} {:02}:{:02}",
            if kind == MediaKind::Gif { "GIF" } else { "REC" },
            secs / 60,
            secs % 60
        )
    };
    let (pw, ph) = (pm.width(), pm.height());
    let size = 14.0 * sf;
    let (_, th) = pixtray_annotate::text::measure(&label, size, true);
    pixtray_annotate::text::draw(
        pm.data_mut(),
        pw,
        ph,
        34.0 * sf,
        (h - th) / 2.0,
        &label,
        size,
        true,
        [241, 238, 242, 255],
    );
    if !stopping {
        // Stop button: rounded pink pill with a square.
        let bw = 84.0 * sf;
        let (bx, by, bh) = (w - bw - 7.0 * sf, 7.0 * sf, h - 14.0 * sf);
        let mut pink = Paint::default();
        pink.set_color_rgba8(255, 45, 149, 255);
        pink.anti_alias = true;
        if let Some(r) = tiny_skia::Rect::from_xywh(bx, by, bw, bh) {
            pm.fill_rect(r, &pink, Transform::identity(), None);
        }
        let mut white = Paint::default();
        white.set_color_rgba8(255, 255, 255, 255);
        let sq = 9.0 * sf;
        if let Some(r) = tiny_skia::Rect::from_xywh(bx + 12.0 * sf, h / 2.0 - sq / 2.0, sq, sq) {
            pm.fill_rect(r, &white, Transform::identity(), None);
        }
        let stop = crate::i18n::t("Stop");
        let (_, sh) = pixtray_annotate::text::measure(stop, 13.0 * sf, true);
        pixtray_annotate::text::draw(
            pm.data_mut(),
            pw,
            ph,
            bx + 28.0 * sf,
            (h - sh) / 2.0,
            stop,
            13.0 * sf,
            true,
            [255, 255, 255, 255],
        );
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if !self.wins.is_empty() {
            return;
        }
        let a = self.area;
        let (x, y, w, h) = (a.x, a.y, a.w as i32, a.h as i32);
        // Four edges just outside the area (never recorded).
        self.make(
            el,
            (x - EDGE, y - EDGE),
            ((w + 2 * EDGE) as u32, EDGE as u32),
            false,
        );
        self.make(
            el,
            (x - EDGE, y + h),
            ((w + 2 * EDGE) as u32, EDGE as u32),
            false,
        );
        self.make(el, (x - EDGE, y), (EDGE as u32, h as u32), false);
        self.make(el, (x + w, y), (EDGE as u32, h as u32), false);
        // Control under the area, or above it, or inside its bottom edge.
        let sf = el
            .available_monitors()
            .find(|m| {
                let p = m.position();
                let s = m.size();
                x >= p.x && x < p.x + s.width as i32 && y >= p.y && y < p.y + s.height as i32
            })
            .map_or(1.0, |m| m.scale_factor());
        let (cw, ch) = ((CTRL.0 * sf) as i32, (CTRL.1 * sf) as i32);
        let bottom = el
            .available_monitors()
            .map(|m| m.position().y + m.size().height as i32)
            .max()
            .unwrap_or(y + h + ch * 2);
        let cy = if y + h + EDGE + 8 + ch < bottom {
            y + h + EDGE + 8
        } else if y - EDGE - 8 - ch > 0 {
            y - EDGE - 8 - ch
        } else {
            y + h - ch - 12
        };
        let cx = x + (w - cw) / 2;
        self.make(el, (cx, cy), (cw as u32, ch as u32), true);
        match Recorder::start_with(a, self.kind, &self.out, self.media.clone()) {
            Ok(r) => self.rec = Some(r),
            Err(e) => {
                self.result = Some(Err(e.to_string()));
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => self.paint(id),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.wins.iter().any(|w| w.control && w.window.id() == id) => self.stop(el),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && matches!(event.logical_key.as_ref(), Key::Named(NamedKey::Escape)) =>
            {
                self.stop(el);
            }
            WindowEvent::CloseRequested => self.stop(el),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.rec.as_ref().is_some_and(Recorder::finished)
            || self.stop_file.as_ref().is_some_and(|f| f.exists())
        {
            self.stop(el);
            return;
        }
        if self.last_tick.elapsed() >= Duration::from_millis(250) {
            self.last_tick = Instant::now();
            for w in self.wins.iter().filter(|w| w.control) {
                w.window.request_redraw();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(250),
        ));
    }
}

/// Record `area` into `out` until the user (or the agent, or the time
/// cap) stops it; blocks.
pub fn run(
    area: Area,
    kind: MediaKind,
    out: &std::path::Path,
    opts: &RecordOpts,
) -> Result<Recording, String> {
    let el = EventLoop::new().map_err(|e| e.to_string())?;
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mask = opts.agent.as_ref().map(|client| {
        let cfg = pixtray_store::default_root()
            .ok()
            .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
            .map(|(c, _)| c);
        let first = cfg
            .as_ref()
            .map_or_else(Vec::new, |c| crate::agent::blocked_rects(client, &c.get()));
        let m: pixtray_media::Mask = std::sync::Arc::new(std::sync::Mutex::new(first));
        let (m2, d2, client) = (m.clone(), done.clone(), client.clone());
        let stop = opts.stop_file.clone();
        std::thread::spawn(move || {
            while !d2.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(300));
                if let Some(c) = &cfg {
                    let c = c.get();
                    // Agents turned off: an agent recording stops (SEC-07).
                    if !c.mcp.enabled
                        && let Some(f) = &stop
                    {
                        let _ = std::fs::write(f, b"stop");
                    }
                    let r = crate::agent::blocked_rects(&client, &c);
                    if let Ok(mut g) = m2.lock() {
                        *g = r;
                    }
                }
            }
        });
        m
    });
    let mut app = App {
        area,
        kind,
        out: out.to_path_buf(),
        wins: Vec::new(),
        rec: None,
        result: None,
        stopping: false,
        last_tick: Instant::now(),
        media: {
            // Settings > Recording (#33): frame rate, GIF width, quality,
            // microphone.
            let rec = pixtray_store::default_root()
                .ok()
                .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
                .map(|(c, _)| c.get().recording)
                .unwrap_or_default();
            let mp4 = matches!(kind, MediaKind::Mp4);
            pixtray_media::Options {
                max: opts.max,
                mask,
                fps: Some(if mp4 { rec.video_fps } else { rec.gif_fps }),
                gif_max_width: Some(rec.gif_max_width),
                video_bpp: Some(rec.video_bpp()),
                microphone: (mp4 && opts.audio && !rec.microphone.is_empty())
                    .then(|| rec.microphone.clone()),
            }
        },
        stop_file: opts.stop_file.clone(),
    };
    let res = el.run_app(&mut app).map_err(|e| e.to_string());
    let out = match (res, app.rec.take()) {
        (Err(e), _) => Err(e),
        (Ok(()), Some(r)) => r.stop().map_err(|e| e.to_string()),
        (Ok(()), None) => app
            .result
            .take()
            .unwrap_or_else(|| Err("recording did not start".into())),
    };
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    out
}
