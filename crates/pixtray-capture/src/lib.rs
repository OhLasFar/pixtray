//! Screen and window capture.
//!
//! Will expose the `CaptureBackend` trait (task C1) with a Windows Graphics
//! Capture backend and a DXGI/GDI fallback (task C2).

/// What part of the screen a capture targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CaptureKind {
    /// User-drawn rectangle on a region overlay.
    Region,
    /// A single window, by handle, including occluded windows when the
    /// backend allows it.
    Window,
    /// One whole display.
    Display,
    /// All displays composited into one image.
    AllDisplays,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_kind_serializes_as_snake_case() {
        let json = serde_json::to_string(&CaptureKind::AllDisplays)
            .expect("enum serialization is infallible");
        assert_eq!(json, "\"all_displays\"");
    }
}
