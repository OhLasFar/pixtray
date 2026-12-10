//! Streaming GIF encoder (`gif` crate, `NeuQuant` palette per frame).
//! Frames wider than [`crate::GIF_MAX_WIDTH`] are box-scaled down first.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::Duration;

use crate::{Error, GIF_MAX_WIDTH, Result, Sink};

/// Writes frames as they arrive; delays follow the real capture times.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct GifSink {
    enc: gif::Encoder<BufWriter<File>>,
    src: (u32, u32),
    dst: (u32, u32),
    last: Option<Duration>,
    pending: Option<Vec<u8>>,
}

/// Output size for a `w` x `h` source.
#[must_use]
pub fn scaled(w: u32, h: u32) -> (u32, u32) {
    scaled_to(w, h, GIF_MAX_WIDTH)
}

/// Output size for a `w` x `h` source at most `max` wide.
#[must_use]
pub fn scaled_to(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max {
        return (w, h);
    }
    let nh = (u64::from(h) * u64::from(max) / u64::from(w)).max(1);
    (max, u32::try_from(nh).unwrap_or(1))
}

/// Box-scale top-down BGRA into RGBA at `dst` (alpha forced opaque).
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn to_rgba(bgra: &[u8], src: (u32, u32), dst: (u32, u32)) -> Vec<u8> {
    let (sw, sh) = (src.0 as usize, src.1 as usize);
    let (dw, dh) = (dst.0 as usize, dst.1 as usize);
    let mut out = vec![0u8; dw * dh * 4];
    if (sw, sh) == (dw, dh) {
        for (o, i) in out.chunks_exact_mut(4).zip(bgra.chunks_exact(4)) {
            o.copy_from_slice(&[i[2], i[1], i[0], 255]);
        }
        return out;
    }
    for y in 0..dh {
        let y0 = y * sh / dh;
        let y1 = ((y + 1) * sh / dh).max(y0 + 1).min(sh);
        for x in 0..dw {
            let x0 = x * sw / dw;
            let x1 = ((x + 1) * sw / dw).max(x0 + 1).min(sw);
            let mut acc = [0u32; 3];
            let mut n = 0u32;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = (yy * sw + xx) * 4;
                    acc[0] += u32::from(bgra[i + 2]);
                    acc[1] += u32::from(bgra[i + 1]);
                    acc[2] += u32::from(bgra[i]);
                    n += 1;
                }
            }
            let o = (y * dw + x) * 4;
            out[o] = (acc[0] / n) as u8;
            out[o + 1] = (acc[1] / n) as u8;
            out[o + 2] = (acc[2] / n) as u8;
            out[o + 3] = 255;
        }
    }
    out
}

impl GifSink {
    /// Create `out` for `w` x `h` source frames, at most `max_width` wide.
    pub fn create(out: &Path, w: u32, h: u32, max_width: u32) -> Result<Self> {
        let dst = scaled_to(w, h, max_width);
        let file = BufWriter::new(File::create(out)?);
        let mut enc = gif::Encoder::new(
            file,
            u16::try_from(dst.0).map_err(|_| Error::Encode("GIF too wide".into()))?,
            u16::try_from(dst.1).map_err(|_| Error::Encode("GIF too tall".into()))?,
            &[],
        )
        .map_err(|e| Error::Encode(e.to_string()))?;
        enc.set_repeat(gif::Repeat::Infinite)
            .map_err(|e| Error::Encode(e.to_string()))?;
        Ok(Self {
            enc,
            src: (w, h),
            dst,
            last: None,
            pending: None,
        })
    }

    /// Write the held frame with a delay up to `until`.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    fn flush(&mut self, until: Duration) -> Result<()> {
        if let (Some(mut rgba), Some(from)) = (self.pending.take(), self.last) {
            let cs = ((until.saturating_sub(from)).as_millis() / 10).clamp(2, 6000);
            let mut f = gif::Frame::from_rgba_speed(
                u16::try_from(self.dst.0).unwrap_or(u16::MAX),
                u16::try_from(self.dst.1).unwrap_or(u16::MAX),
                &mut rgba,
                10,
            );
            f.delay = u16::try_from(cs).unwrap_or(u16::MAX);
            self.enc
                .write_frame(&f)
                .map_err(|e| Error::Encode(e.to_string()))?;
        }
        Ok(())
    }
}

impl Sink for GifSink {
    fn push(&mut self, bgra: &[u8], t: Duration) -> Result<()> {
        // A frame's delay is only known when the next one arrives.
        self.flush(t)?;
        self.pending = Some(to_rgba(bgra, self.src, self.dst));
        self.last = Some(t);
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(u32, u32)> {
        let end = self
            .last
            .map_or(Duration::ZERO, |l| l + Duration::from_millis(500));
        self.flush(end)?;
        Ok(self.dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_wide_frames() {
        assert_eq!(scaled(800, 600), (800, 600));
        assert_eq!(scaled(1920, 1080), (960, 540));
        let px = [10u8, 20, 30, 0].repeat(4 * 2);
        let out = to_rgba(&px, (4, 2), (2, 1));
        assert_eq!(out, vec![30, 20, 10, 255, 30, 20, 10, 255]);
    }

    #[test]
    fn writes_an_animated_gif() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("a.gif");
        let mut s: Box<dyn Sink> = Box::new(GifSink::create(&p, 16, 8, 960).expect("create"));
        for i in 0..3u8 {
            let frame = [i * 80, 0, 255 - i * 80, 255].repeat(16 * 8);
            s.push(&frame, Duration::from_millis(u64::from(i) * 83))
                .expect("push");
        }
        assert_eq!(s.finish().expect("finish"), (16, 8));
        let bytes = std::fs::read(&p).expect("read");
        assert!(bytes.starts_with(b"GIF89a"));
    }
}
