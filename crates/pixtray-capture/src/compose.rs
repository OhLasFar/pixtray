//! Region and virtual-desktop compositing (C5).
//!
//! All math is in virtual-desktop physical pixels, so a region spanning
//! displays with different DPI is just a rect intersection - frames are
//! already physical pixels.

use crate::error::{Error, Result};
use crate::types::{Frame, FrameData, Rect};

/// Crop `frame` to `rect` (frame-local origin is `frame.origin`).
/// `rect` is in virtual-desktop physical pixels.
pub fn crop(frame: &Frame, rect: Rect) -> Result<Frame> {
    let local = Rect::new(
        rect.left - frame.origin.0,
        rect.top - frame.origin.1,
        rect.right - frame.origin.0,
        rect.bottom - frame.origin.1,
    );
    let bounds = Rect::new(
        0,
        0,
        i32::try_from(frame.w).unwrap_or(0),
        i32::try_from(frame.h).unwrap_or(0),
    );
    let local = local
        .intersection(&bounds)
        .ok_or_else(|| Error::NotFound("region outside frame".into()))?;
    let FrameData::Rgba8(px) = &frame.data else {
        return Err(Error::Unsupported("crop on fp16".into()));
    };
    let fw = usize::try_from(frame.w).unwrap_or(0);
    let (x, y) = (
        usize::try_from(local.left).unwrap_or(0),
        usize::try_from(local.top).unwrap_or(0),
    );
    let (w, h) = (
        usize::try_from(local.width()).unwrap_or(0),
        usize::try_from(local.height()).unwrap_or(0),
    );
    let mut out = Vec::with_capacity(w * h * 4);
    for row in 0..h {
        let start = ((y + row) * fw + x) * 4;
        out.extend_from_slice(&px[start..start + w * 4]);
    }
    Ok(Frame {
        data: FrameData::Rgba8(out),
        w: u32::try_from(w).unwrap_or(0),
        h: u32::try_from(h).unwrap_or(0),
        scale: frame.scale,
        origin: (rect.left, rect.top),
        timestamp: frame.timestamp,
        backend: frame.backend,
        hdr: frame.hdr,
    })
}

/// Composite per-display frames into one virtual-desktop image.
/// `frames` must be Rgba8; transparent outside covered rects.
pub fn composite(frames: &[Frame]) -> Result<Frame> {
    let mut bounds: Option<Rect> = None;
    for f in frames {
        let r = Rect::new(
            f.origin.0,
            f.origin.1,
            f.origin.0 + i32::try_from(f.w).unwrap_or(0),
            f.origin.1 + i32::try_from(f.h).unwrap_or(0),
        );
        bounds = Some(match bounds {
            None => r,
            Some(b) => b.union(&r),
        });
    }
    let bounds = bounds.ok_or_else(|| Error::NotFound("no frames".into()))?;
    let w = usize::try_from(bounds.width()).unwrap_or(0);
    let h = usize::try_from(bounds.height()).unwrap_or(0);
    let mut out = vec![0u8; w * h * 4];
    for f in frames {
        let FrameData::Rgba8(px) = &f.data else {
            return Err(Error::Unsupported("composite on fp16".into()));
        };
        let fw = usize::try_from(f.w).unwrap_or(0);
        let ox = usize::try_from(f.origin.0 - bounds.left).unwrap_or(0);
        let oy = usize::try_from(f.origin.1 - bounds.top).unwrap_or(0);
        let fh = usize::try_from(f.h).unwrap_or(0);
        for row in 0..fh {
            let src = row * fw * 4;
            let dst = ((oy + row) * w + ox) * 4;
            out[dst..dst + fw * 4].copy_from_slice(&px[src..src + fw * 4]);
        }
    }
    Ok(Frame {
        data: FrameData::Rgba8(out),
        w: u32::try_from(w).unwrap_or(0),
        h: u32::try_from(h).unwrap_or(0),
        scale: 1.0, // composited image is desktop-scale agnostic
        origin: (bounds.left, bounds.top),
        timestamp: std::time::SystemTime::now(),
        backend: "composite",
        hdr: frames.iter().any(|f| f.hdr),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn frame(origin: (i32, i32), w: u32, h: u32, fill: u8) -> Frame {
        Frame {
            data: FrameData::Rgba8(vec![fill; (w * h * 4) as usize]),
            w,
            h,
            scale: 1.0,
            origin,
            timestamp: SystemTime::now(),
            backend: "test",
            hdr: false,
        }
    }

    #[test]
    fn crop_extracts_subrect() {
        let mut px = vec![0u8; 4 * 4 * 4];
        px[(2 * 4 + 3) * 4] = 255; // (x=3, y=2)
        let f = Frame {
            data: FrameData::Rgba8(px),
            w: 4,
            h: 4,
            scale: 1.0,
            origin: (0, 0),
            timestamp: SystemTime::now(),
            backend: "t",
            hdr: false,
        };
        let c = crop(&f, Rect::new(2, 1, 4, 4)).expect("crop");
        assert_eq!((c.w, c.h), (2, 3));
        assert_eq!(c.origin, (2, 1));
        let FrameData::Rgba8(p) = &c.data else {
            panic!()
        };
        // source (3,2) -> local (1,1) = index (2+1)
        assert_eq!(p[(2 + 1) * 4], 255);
    }

    #[test]
    fn crop_with_negative_origin() {
        let f = frame((-1920, 0), 1920, 1080, 7);
        let c = crop(&f, Rect::new(-1920, 0, -1000, 500)).expect("crop");
        assert_eq!((c.w, c.h), (920, 500));
        assert_eq!(c.origin, (-1920, 0));
    }

    #[test]
    fn composite_two_displays_negative_x() {
        // Primary at origin, secondary left at -1920.
        let left = frame((-1920, 0), 1920, 1080, 3);
        let right = frame((0, 0), 1920, 1080, 9);
        let v = composite(&[left, right]).expect("composite");
        assert_eq!((v.w, v.h), (3840, 1080));
        assert_eq!(v.origin, (-1920, 0));
        let FrameData::Rgba8(px) = &v.data else {
            panic!()
        };
        assert_eq!(px[0], 3); // left half
        assert_eq!(px[1920 * 4], 9); // start of right display
    }

    #[test]
    fn composite_stacked_displays() {
        let top = frame((0, -1080), 1920, 1080, 1);
        let bottom = frame((0, 0), 1920, 1080, 2);
        let v = composite(&[top, bottom]).expect("composite");
        assert_eq!((v.w, v.h), (1920, 2160));
        assert_eq!(v.origin, (0, -1080));
    }
}
