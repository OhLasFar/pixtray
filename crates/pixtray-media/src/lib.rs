//! GIF and video recording pipeline.
//!
//! GIF via the `gif` crate (gifski is AGPL and must not enter the main
//! binary); MP4 via Media Foundation (task V2). No bundled ffmpeg.

/// Kind of media a recording session produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaKind {
    /// Animated GIF, size-bounded, from the `gif` crate encoder.
    Gif,
    /// MP4 (H.264 or HEVC) through Media Foundation.
    Mp4,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_kinds_are_distinct() {
        assert_ne!(MediaKind::Gif, MediaKind::Mp4);
    }
}
