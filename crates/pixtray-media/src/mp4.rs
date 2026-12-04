//! MP4 (H.264) through the Media Foundation sink writer: top-down RGB32
//! frames in, the system H.264 encoder (hardware when available) out.
//!
//! SAFETY (whole module): COM interfaces are created and used on the
//! recorder thread only; buffers are locked/unlocked in pairs and the
//! copied length never exceeds the buffer's size.

#![allow(
    unsafe_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap
)]

use std::path::Path;
use std::time::Duration;

use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFSinkWriter, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MFCreateAttributes, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL, MFMediaType_Video,
    MFSTARTUP_FULL, MFShutdown, MFStartup, MFVideoFormat_H264, MFVideoFormat_RGB32,
    MFVideoInterlace_Progressive,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HSTRING;

use crate::{Error, Result, Sink};

/// `MF_VERSION` (`MF_SDK_VERSION << 16 | MF_API_VERSION`).
const MF_VERSION: u32 = 0x0002_0070;

fn enc<E: std::fmt::Display>(e: E) -> Error {
    Error::Encode(e.to_string())
}

pub struct Mp4Sink {
    /// Created on the encoder thread by `open` (COM apartment).
    target: Option<(std::path::PathBuf, u32)>,
    writer: Option<IMFSinkWriter>,
    stream: u32,
    len: usize,
    last: Option<Duration>,
    size: (u32, u32),
}

fn pair(hi: u32, lo: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}

// SAFETY: the sink writer is created by `open` on the encoder thread and
// only used there; before that the struct holds plain data.
#[allow(unsafe_code)]
unsafe impl Send for Mp4Sink {}

impl Mp4Sink {
    /// Plain settings; the writer is made on the encoder thread.
    pub fn create_deferred(out: &Path, w: u32, h: u32, fps: u32) -> Self {
        Self {
            target: Some((out.to_path_buf(), fps)),
            writer: None,
            stream: 0,
            len: (w * h * 4) as usize,
            last: None,
            size: (w, h),
        }
    }

    fn create_writer(out: &Path, w: u32, h: u32, fps: u32) -> Result<(IMFSinkWriter, u32)> {
        // SAFETY: see module docs.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(enc)?;
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&raw mut attrs, 1).map_err(enc)?;
            let attrs = attrs.ok_or_else(|| Error::Encode("no attributes".into()))?;
            attrs
                .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
                .map_err(enc)?;
            let url = HSTRING::from(out.as_os_str());
            let writer = MFCreateSinkWriterFromURL(&url, None, &attrs).map_err(enc)?;

            // About 0.15 bit per pixel per frame: sharp text, small files.
            let bitrate = (u64::from(w) * u64::from(h) * u64::from(fps) * 15 / 100)
                .clamp(1_000_000, 40_000_000) as u32;
            let outt = MFCreateMediaType().map_err(enc)?;
            outt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(enc)?;
            outt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                .map_err(enc)?;
            outt.SetUINT32(&MF_MT_AVG_BITRATE, bitrate).map_err(enc)?;
            outt.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(enc)?;
            outt.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h)).map_err(enc)?;
            outt.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))
                .map_err(enc)?;
            outt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))
                .map_err(enc)?;
            let stream = writer.AddStream(&outt).map_err(enc)?;

            let inp = MFCreateMediaType().map_err(enc)?;
            inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(enc)?;
            inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(enc)?;
            inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(enc)?;
            inp.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h)).map_err(enc)?;
            inp.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))
                .map_err(enc)?;
            inp.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))
                .map_err(enc)?;
            // Positive stride = top-down rows, as the grabber produces.
            inp.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4).map_err(enc)?;
            writer.SetInputMediaType(stream, &inp, None).map_err(enc)?;
            writer.BeginWriting().map_err(enc)?;
            Ok((writer, stream))
        }
    }
}

/// Media Foundation time unit: 100 ns.
fn hns(d: Duration) -> i64 {
    i64::try_from(d.as_nanos() / 100).unwrap_or(i64::MAX)
}

impl Sink for Mp4Sink {
    fn open(&mut self) -> Result<()> {
        if let Some((out, fps)) = self.target.take() {
            let (writer, stream) = Self::create_writer(&out, self.size.0, self.size.1, fps)?;
            self.writer = Some(writer);
            self.stream = stream;
        }
        Ok(())
    }

    fn push(&mut self, bgra: &[u8], t: Duration) -> Result<()> {
        let n = self.len.min(bgra.len());
        let dur = self
            .last
            .map_or(Duration::from_millis(33), |l| t.saturating_sub(l))
            .max(Duration::from_millis(1));
        // SAFETY: see module docs.
        unsafe {
            let buf = MFCreateMemoryBuffer(self.len as u32).map_err(enc)?;
            let mut p: *mut u8 = std::ptr::null_mut();
            buf.Lock(&raw mut p, None, None).map_err(enc)?;
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), p, n);
            buf.Unlock().map_err(enc)?;
            buf.SetCurrentLength(n as u32).map_err(enc)?;
            let s = MFCreateSample().map_err(enc)?;
            s.AddBuffer(&buf).map_err(enc)?;
            s.SetSampleTime(hns(t)).map_err(enc)?;
            s.SetSampleDuration(hns(dur)).map_err(enc)?;
            self.writer
                .as_ref()
                .ok_or_else(|| Error::Encode("writer not open".into()))?
                .WriteSample(self.stream, &s)
                .map_err(enc)?;
        }
        self.last = Some(t);
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<(u32, u32)> {
        // SAFETY: see module docs.
        unsafe {
            let r = match &self.writer {
                Some(wr) => wr.Finalize().map_err(enc),
                None => Err(Error::Encode("writer not open".into())),
            };
            drop(self.writer);
            let _ = MFShutdown();
            CoUninitialize();
            r?;
        }
        Ok(self.size)
    }
}
