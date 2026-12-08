//! Read the frames of a recording back (V5 / M10): GIF with the `gif`
//! crate on every OS, MP4 through the Media Foundation source reader on
//! Windows. Frames are streamed to a callback, sampled at most once per
//! `step`, as top-down RGBA.

use std::path::Path;
use std::time::Duration;

use crate::{Error, Result};

/// Called for each sampled frame: `(time, width, height, rgba)`. Return
/// `false` to stop early.
pub type OnFrame<'a> = dyn FnMut(Duration, u32, u32, &[u8]) -> bool + 'a;

/// Does `path` (an MP4) have a sound track? `false` for a GIF.
#[must_use]
pub fn has_audio(path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
            && crate::mp4::has_audio(path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        false
    }
}

/// Stream the frames of `path` (`.gif` or `.mp4`).
pub fn for_each(path: &Path, step: Duration, f: &mut OnFrame<'_>) -> Result<()> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "gif" => gif_frames(path, step, f),
        #[cfg(target_os = "windows")]
        "mp4" => crate::mp4::read_frames(path, step, f),
        _ => Err(Error::Encode(format!("cannot read frames of .{ext} files"))),
    }
}

/// GIF frames composited on a canvas (offsets, transparency, disposal).
#[allow(clippy::many_single_char_names)]
fn gif_frames(path: &Path, step: Duration, f: &mut OnFrame<'_>) -> Result<()> {
    let file = std::fs::File::open(path)?;
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut dec = opts
        .read_info(std::io::BufReader::new(file))
        .map_err(|e| Error::Encode(e.to_string()))?;
    let (w, h) = (u32::from(dec.width()), u32::from(dec.height()));
    let mut canvas = vec![0u8; (w * h * 4) as usize];
    for p in canvas.chunks_exact_mut(4) {
        p[3] = 255;
    }
    let mut t = Duration::ZERO;
    let mut next = Duration::ZERO;
    while let Some(fr) = dec
        .read_next_frame()
        .map_err(|e| Error::Encode(e.to_string()))?
    {
        let before = (fr.dispose == gif::DisposalMethod::Previous).then(|| canvas.clone());
        let (fx, fy, fw, fh) = (
            u32::from(fr.left),
            u32::from(fr.top),
            u32::from(fr.width),
            u32::from(fr.height),
        );
        for y in 0..fh {
            let cy = fy + y;
            if cy >= h {
                break;
            }
            for x in 0..fw {
                let cx = fx + x;
                if cx >= w {
                    break;
                }
                let s = ((y * fw + x) * 4) as usize;
                let d = ((cy * w + cx) * 4) as usize;
                if let (Some(src), true) = (fr.buffer.get(s..s + 4), d + 4 <= canvas.len())
                    && src[3] != 0
                {
                    canvas[d..d + 3].copy_from_slice(&src[..3]);
                    canvas[d + 3] = 255;
                }
            }
        }
        if t >= next {
            if !f(t, w, h, &canvas) {
                return Ok(());
            }
            while next <= t {
                next += step.max(Duration::from_millis(1));
            }
        }
        t += Duration::from_millis(u64::from(fr.delay) * 10);
        match fr.dispose {
            gif::DisposalMethod::Background => {
                for y in fy..(fy + fh).min(h) {
                    for x in fx..(fx + fw).min(w) {
                        let d = ((y * w + x) * 4) as usize;
                        canvas[d..d + 4].copy_from_slice(&[0, 0, 0, 255]);
                    }
                }
            }
            gif::DisposalMethod::Previous => {
                if let Some(b) = before {
                    canvas = b;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_a_written_gif() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("a.gif");
        {
            let mut s = crate::gif_enc::GifSink::create(&p, 16, 8, 960).expect("create");
            for i in 0..10u8 {
                let px = [i * 20, 0, 255 - i * 20, 255].repeat(16 * 8);
                crate::Sink::push(&mut s, &px, Duration::from_millis(u64::from(i) * 100))
                    .expect("push");
            }
            crate::Sink::finish(Box::new(s)).expect("finish");
        }
        let mut got = Vec::new();
        for_each(&p, Duration::from_millis(300), &mut |t, w, h, rgba| {
            assert_eq!((w, h), (16, 8));
            assert_eq!(rgba.len(), 16 * 8 * 4);
            got.push(t);
            true
        })
        .expect("read");
        assert!(got.len() >= 3 && got.len() <= 5, "{got:?}");
        assert_eq!(got[0], Duration::ZERO);
    }
}
