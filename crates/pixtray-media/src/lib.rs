//! GIF and video recording pipeline (V1/V2).
//!
//! A [`Recorder`] grabs a screen rectangle at a fixed rate (GDI `BitBlt`,
//! cursor included) on its own thread and streams the frames into an
//! encoder, so nothing piles up in memory:
//!
//! - GIF through the `gif` crate (gifski is AGPL and must not enter the
//!   binary), scaled down to [`GIF_MAX_WIDTH`], [`GIF_FPS`] fps;
//! - MP4 (H.264) through Windows Media Foundation, [`VIDEO_FPS`] fps. No
//!   bundled ffmpeg.
//!
//! Windows only for the grabber and MP4; the GIF encoder is portable.

#[cfg(target_os = "windows")]
pub mod audio;
pub mod frames;
pub mod gif_enc;
#[cfg(target_os = "windows")]
pub mod grab;
pub mod keyframes;
#[cfg(target_os = "windows")]
mod mp4;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Kind of media a recording session produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaKind {
    /// Animated GIF, size-bounded, from the `gif` crate encoder.
    Gif,
    /// MP4 (H.264) through Media Foundation.
    Mp4,
}

impl MediaKind {
    /// File extension.
    #[must_use]
    pub fn ext(self) -> &'static str {
        match self {
            Self::Gif => "gif",
            Self::Mp4 => "mp4",
        }
    }

    /// Longest recording before it stops by itself.
    #[must_use]
    pub fn max_duration(self) -> Duration {
        match self {
            Self::Gif => Duration::from_secs(60),
            Self::Mp4 => Duration::from_secs(30 * 60),
        }
    }
}

/// GIF frame rate.
pub const GIF_FPS: u32 = 12;
/// GIF frames wider than this are scaled down (file size).
pub const GIF_MAX_WIDTH: u32 = 960;
/// Video frame rate.
pub const VIDEO_FPS: u32 = 30;

/// Recording errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Screen grab failed.
    #[error("screen grab: {0}")]
    Grab(String),
    /// Encoder failed.
    #[error("encoder: {0}")]
    Encode(String),
    /// File system.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// Not available on this platform.
    #[error("recording is only available on Windows")]
    Unsupported,
}

/// Result alias.
pub type Result<T> = std::result::Result<T, Error>;

/// Screen rectangle in virtual-desktop physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// Left.
    pub x: i32,
    /// Top.
    pub y: i32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
}

/// Screen rectangles (`left, top, right, bottom`, virtual-desktop px)
/// painted black in every frame before it is encoded; the owner updates
/// them while the recording runs (windows hidden from agents).
pub type Mask = Arc<Mutex<Vec<(i32, i32, i32, i32)>>>;

/// Extra recording settings.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Stop after this long (never past [`MediaKind::max_duration`]).
    pub max: Option<Duration>,
    /// Live black-out rectangles.
    pub mask: Option<Mask>,
    /// Frames per second (default [`GIF_FPS`] / [`VIDEO_FPS`]), 5 to 60.
    pub fps: Option<u32>,
    /// GIF frames wider than this are scaled down (default
    /// [`GIF_MAX_WIDTH`]).
    pub gif_max_width: Option<u32>,
    /// MP4 bits per pixel per frame, in hundredths (default 15).
    pub video_bpp: Option<u32>,
    /// MP4 only: record this microphone too (`""`/`"default"` = the
    /// first one). `None` = no sound.
    pub microphone: Option<String>,
}

/// Paint `rects` black in a top-down BGRA frame of `area`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to the frame
pub fn apply_mask(px: &mut [u8], area: Area, rects: &[(i32, i32, i32, i32)]) {
    let (aw, ah) = (i64::from(area.w), i64::from(area.h));
    for &(l, t, r, b) in rects {
        let x0 = (i64::from(l) - i64::from(area.x)).clamp(0, aw);
        let x1 = (i64::from(r) - i64::from(area.x)).clamp(0, aw);
        let y0 = (i64::from(t) - i64::from(area.y)).clamp(0, ah);
        let y1 = (i64::from(b) - i64::from(area.y)).clamp(0, ah);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        for y in y0..y1 {
            let row = (y * aw * 4) as usize;
            let (a, z) = (row + (x0 * 4) as usize, row + (x1 * 4) as usize);
            if let Some(span) = px.get_mut(a..z) {
                for p in span.chunks_exact_mut(4) {
                    p.copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
    }
}

/// What a finished recording produced.
#[derive(Debug, Clone)]
pub struct Recording {
    /// Output file.
    pub path: PathBuf,
    /// Encoded size.
    pub w: u32,
    /// Encoded size.
    pub h: u32,
    /// Frames written.
    pub frames: u64,
    /// Wall-clock length.
    pub duration: Duration,
}

/// A recording running on a worker thread.
pub struct Recorder {
    stop: Arc<AtomicBool>,
    frames: Arc<AtomicU64>,
    started: Instant,
    kind: MediaKind,
    handle: Option<std::thread::JoinHandle<Result<Recording>>>,
}

impl Recorder {
    /// Start recording `area` into `out`.
    pub fn start(area: Area, kind: MediaKind, out: &Path) -> Result<Self> {
        Self::start_with(area, kind, out, Options::default())
    }

    /// Start with a time cap and / or a live mask.
    pub fn start_with(area: Area, kind: MediaKind, out: &Path, opts: Options) -> Result<Self> {
        if area.w < 2 || area.h < 2 {
            return Err(Error::Grab("area too small".into()));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicU64::new(0));
        let (s, f, out) = (Arc::clone(&stop), Arc::clone(&frames), out.to_path_buf());
        let handle = std::thread::Builder::new()
            .name("pixtray-recorder".into())
            .spawn(move || run(area, kind, &out, &opts, &s, &f))
            .map_err(Error::Io)?;
        Ok(Self {
            stop,
            frames,
            started: Instant::now(),
            kind,
            handle: Some(handle),
        })
    }

    /// Time since the start.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// Frames grabbed so far.
    #[must_use]
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    /// The worker stopped by itself (duration cap or error).
    #[must_use]
    pub fn finished(&self) -> bool {
        self.handle
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
    }

    /// Kind being recorded.
    #[must_use]
    pub fn kind(&self) -> MediaKind {
        self.kind
    }

    /// Stop, finish the file and return it.
    pub fn stop(mut self) -> Result<Recording> {
        self.stop.store(true, Ordering::SeqCst);
        match self.handle.take() {
            Some(h) => h
                .join()
                .map_err(|_| Error::Encode("recorder thread panicked".into()))?,
            None => Err(Error::Encode("already stopped".into())),
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// What the capture loop hands the encoder thread.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum Packet {
    /// A BGRA frame and its time.
    Video(Vec<u8>, Duration),
    /// Microphone PCM and its time.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    Audio(Vec<u8>, Duration),
}

/// Encoder interface shared by GIF and MP4.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
trait Sink {
    /// Prepare on the encoder thread (COM objects live there).
    fn open(&mut self) -> Result<()> {
        Ok(())
    }
    /// One top-down BGRA frame (`w`*`h`*4) at `t` since the start.
    fn push(&mut self, bgra: &[u8], t: Duration) -> Result<()>;
    /// 16-bit PCM from the microphone at `t` (MP4 with sound only).
    fn push_audio(&mut self, _pcm: &[u8], _t: Duration) -> Result<()> {
        Ok(())
    }
    /// Close the file; returns the encoded size.
    fn finish(self: Box<Self>) -> Result<(u32, u32)>;
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_lines)]
fn run(
    area: Area,
    kind: MediaKind,
    out: &Path,
    opts: &Options,
    stop: &AtomicBool,
    frames: &AtomicU64,
) -> Result<Recording> {
    let mut grab = grab::Grabber::new(area)?;
    let fps = opts
        .fps
        .unwrap_or(match kind {
            MediaKind::Gif => GIF_FPS,
            MediaKind::Mp4 => VIDEO_FPS,
        })
        .clamp(5, 60);
    let (w, h) = grab.size();
    let t0 = Instant::now();
    // Microphone first (MP4 only): its format must be known before the
    // MP4 writer declares its tracks (#27).
    let (atx, arx) = std::sync::mpsc::sync_channel::<audio::Chunk>(64);
    let mic_stop = Arc::new(AtomicBool::new(false));
    let mut mic_thread = None;
    let mut pcm = None;
    if let (MediaKind::Mp4, Some(id)) = (kind, opts.microphone.clone()) {
        let (rtx, rrx) = std::sync::mpsc::channel();
        let stop2 = Arc::clone(&mic_stop);
        mic_thread = Some(
            std::thread::Builder::new()
                .name("pixtray-mic".into())
                .spawn(move || audio::capture(&id, t0, &rtx, &atx, &stop2))
                .map_err(Error::Io)?,
        );
        pcm = Some(
            rrx.recv_timeout(Duration::from_secs(5))
                .map_err(|_| Error::Encode("microphone: no answer".into()))??,
        );
    } else {
        drop(atx);
    }
    let sink: Box<dyn Sink + Send> = match kind {
        MediaKind::Gif => Box::new(gif_enc::GifSink::create(
            out,
            w,
            h,
            opts.gif_max_width.unwrap_or(GIF_MAX_WIDTH).clamp(160, 3840),
        )?),
        MediaKind::Mp4 => Box::new(mp4::Mp4Sink::create_deferred(
            out,
            w,
            h,
            fps,
            opts.video_bpp.unwrap_or(15).clamp(4, 60),
            pcm,
        )),
    };
    // Encoding runs on its own thread: a slow encoder (GIF quantization)
    // drops frames instead of slowing the capture down; delays come from
    // the capture timestamps, so playback speed stays right. Sound goes
    // through the same thread (one writer), never dropped.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Packet>(8);
    let audio_fwd = pcm.map(|_| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for c in arx {
                if tx.send(Packet::Audio(c.pcm, c.t)).is_err() {
                    break;
                }
            }
        })
    });
    let encoder = std::thread::Builder::new()
        .name("pixtray-encoder".into())
        .spawn(move || -> Result<(u32, u32)> {
            let mut sink = sink;
            sink.open()?;
            for p in rx {
                match p {
                    Packet::Video(px, t) => sink.push(&px, t)?,
                    Packet::Audio(pcm, t) => sink.push_audio(&pcm, t)?,
                }
            }
            sink.finish()
        })
        .map_err(Error::Io)?;
    let period = Duration::from_secs(1) / fps;
    let limit = opts
        .max
        .map_or(kind.max_duration(), |m| m.min(kind.max_duration()));
    let mut next = t0;
    while !stop.load(Ordering::SeqCst) && t0.elapsed() < limit {
        let t = t0.elapsed();
        let mut px = grab.grab()?.to_vec();
        if let Some(m) = &opts.mask {
            let rects = m.lock().map(|r| r.clone()).unwrap_or_default();
            if !rects.is_empty() {
                apply_mask(&mut px, Area { w, h, ..area }, &rects);
            }
        }
        match tx.try_send(Packet::Video(px, t)) {
            Ok(()) => {
                frames.fetch_add(1, Ordering::Relaxed);
            }
            Err(std::sync::mpsc::TrySendError::Full(_)) => {}
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => break,
        }
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    mic_stop.store(true, Ordering::SeqCst);
    if let Some(t) = mic_thread {
        let _ = t.join();
    }
    if let Some(t) = audio_fwd {
        let _ = t.join();
    }
    let duration = t0.elapsed();
    drop(tx);
    let (ew, eh) = encoder
        .join()
        .map_err(|_| Error::Encode("encoder thread panicked".into()))??;
    Ok(Recording {
        path: out.to_path_buf(),
        w: ew,
        h: eh,
        frames: frames.load(Ordering::Relaxed),
        duration,
    })
}

#[cfg(not(target_os = "windows"))]
fn run(
    _: Area,
    _: MediaKind,
    _: &Path,
    _: &Options,
    _: &AtomicBool,
    _: &AtomicU64,
) -> Result<Recording> {
    Err(Error::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_ne!(MediaKind::Gif, MediaKind::Mp4);
        assert_eq!(MediaKind::Gif.ext(), "gif");
        assert!(MediaKind::Gif.max_duration() < MediaKind::Mp4.max_duration());
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn records_a_short_gif_and_mp4() {
        let d = tempfile::tempdir().expect("tmp");
        for kind in [MediaKind::Gif, MediaKind::Mp4] {
            let out = d.path().join(format!("rec.{}", kind.ext()));
            let r = Recorder::start(
                Area {
                    x: 0,
                    y: 0,
                    w: 600,
                    h: 400,
                },
                kind,
                &out,
            )
            .expect("start");
            std::thread::sleep(Duration::from_millis(700));
            let rec = r.stop().expect("stop");
            assert!(rec.frames >= 3, "{kind:?}: {} frames", rec.frames);
            let len = std::fs::metadata(&out).expect("file").len();
            assert!(len > 1000, "{kind:?}: {len} bytes");
            // Read it back (V5).
            let mut n = 0;
            frames::for_each(&out, Duration::from_millis(100), &mut |_, w, h, rgba| {
                assert_eq!(rgba.len(), (w * h * 4) as usize);
                assert!(w >= 300 && h >= 190, "{kind:?}: {w}x{h}");
                n += 1;
                true
            })
            .expect("read back");
            assert!(n >= 2, "{kind:?}: {n} frames read back");
        }
    }

    #[test]
    fn mask_paints_black_inside_the_area_only() {
        let area = Area {
            x: 100,
            y: 50,
            w: 4,
            h: 2,
        };
        let mut px = vec![200u8; 4 * 2 * 4];
        apply_mask(&mut px, area, &[(102, 0, 999, 51), (-50, -50, -10, -10)]);
        let at = |x: usize, y: usize| &px[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
        assert_eq!(at(2, 0), &[0, 0, 0, 255]);
        assert_eq!(at(3, 0), &[0, 0, 0, 255]);
        assert_eq!(at(1, 0), &[200, 200, 200, 200]);
        assert_eq!(at(2, 1), &[200, 200, 200, 200]);
    }
}
