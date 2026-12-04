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

pub mod gif_enc;
#[cfg(target_os = "windows")]
mod grab;
#[cfg(target_os = "windows")]
mod mp4;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
        if area.w < 2 || area.h < 2 {
            return Err(Error::Grab("area too small".into()));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicU64::new(0));
        let (s, f, out) = (Arc::clone(&stop), Arc::clone(&frames), out.to_path_buf());
        let handle = std::thread::Builder::new()
            .name("pixtray-recorder".into())
            .spawn(move || run(area, kind, &out, &s, &f))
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

/// Encoder interface shared by GIF and MP4.
trait Sink {
    /// Prepare on the encoder thread (COM objects live there).
    fn open(&mut self) -> Result<()> {
        Ok(())
    }
    /// One top-down BGRA frame (`w`*`h`*4) at `t` since the start.
    fn push(&mut self, bgra: &[u8], t: Duration) -> Result<()>;
    /// Close the file; returns the encoded size.
    fn finish(self: Box<Self>) -> Result<(u32, u32)>;
}

#[cfg(target_os = "windows")]
fn run(
    area: Area,
    kind: MediaKind,
    out: &Path,
    stop: &AtomicBool,
    frames: &AtomicU64,
) -> Result<Recording> {
    let mut grab = grab::Grabber::new(area)?;
    let fps = match kind {
        MediaKind::Gif => GIF_FPS,
        MediaKind::Mp4 => VIDEO_FPS,
    };
    let (w, h) = grab.size();
    let sink: Box<dyn Sink + Send> = match kind {
        MediaKind::Gif => Box::new(gif_enc::GifSink::create(out, w, h, fps)?),
        MediaKind::Mp4 => Box::new(mp4::Mp4Sink::create_deferred(out, w, h, fps)),
    };
    // Encoding runs on its own thread: a slow encoder (GIF quantization)
    // drops frames instead of slowing the capture down; delays come from
    // the capture timestamps, so playback speed stays right.
    let (tx, rx) = std::sync::mpsc::sync_channel::<(Vec<u8>, Duration)>(8);
    let encoder = std::thread::Builder::new()
        .name("pixtray-encoder".into())
        .spawn(move || -> Result<(u32, u32)> {
            let mut sink = sink;
            sink.open()?;
            for (px, t) in rx {
                sink.push(&px, t)?;
            }
            sink.finish()
        })
        .map_err(Error::Io)?;
    let period = Duration::from_secs(1) / fps;
    let t0 = Instant::now();
    let mut next = t0;
    while !stop.load(Ordering::SeqCst) && t0.elapsed() < kind.max_duration() {
        let t = t0.elapsed();
        let px = grab.grab()?.to_vec();
        match tx.try_send((px, t)) {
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
fn run(_: Area, _: MediaKind, _: &Path, _: &AtomicBool, _: &AtomicU64) -> Result<Recording> {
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
                    w: 320,
                    h: 200,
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
        }
    }
}
