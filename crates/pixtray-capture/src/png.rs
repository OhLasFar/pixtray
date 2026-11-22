//! PNG encoding of captured frames.

use std::io::Cursor;

use crate::error::{Error, Result};
use crate::types::{Frame, FrameData};

/// Encode an RGBA8 frame as PNG bytes.
pub fn frame_to_png(frame: &Frame) -> Result<Vec<u8>> {
    let FrameData::Rgba8(px) = &frame.data else {
        return Err(Error::Unsupported("png encode on fp16".into()));
    };
    let img = image::RgbaImage::from_raw(frame.w, frame.h, px.clone())
        .ok_or_else(|| Error::Backend("invalid frame buffer".into()))?;
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| Error::Backend(format!("png encode: {e}")))?;
    Ok(out.into_inner())
}
