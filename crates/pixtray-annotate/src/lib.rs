//! Annotation editor model and rendering.
//!
//! Will hold the vector-layer document model with undo/redo rendered through
//! tiny-skia (task A1).

/// Raster surface the annotation layers are composited onto.
///
/// Placeholder for the document model defined by task A1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canvas {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
}

impl Canvas {
    /// Create a canvas of `width` x `height` physical pixels.
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_keeps_dimensions() {
        let canvas = Canvas::new(1920, 1080);
        assert_eq!((canvas.width, canvas.height), (1920, 1080));
    }
}
