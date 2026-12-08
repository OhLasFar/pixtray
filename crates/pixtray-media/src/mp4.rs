//! MP4 (H.264) through the Media Foundation sink writer: top-down RGB32
//! frames in, the system H.264 encoder (hardware when available) out.
//!
//! SAFETY (whole module): COM interfaces are created and used on the
//! recorder thread only; buffers are locked/unlocked in pairs and the
//! copied length never exceeds the buffer's size.

#![allow(
    unsafe_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::too_many_lines
)]

use std::path::Path;
use std::time::Duration;

use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFSinkWriter, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFMediaType_Audio, MFMediaType_Video, MFSTARTUP_FULL, MFShutdown,
    MFStartup, MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HSTRING;

use crate::audio::PcmFormat;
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
    /// Bits per pixel per frame, in hundredths.
    bpp: u32,
    /// Microphone track: its PCM format and stream index.
    audio: Option<(PcmFormat, u32)>,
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
    pub fn create_deferred(
        out: &Path,
        w: u32,
        h: u32,
        fps: u32,
        bpp: u32,
        audio: Option<PcmFormat>,
    ) -> Self {
        Self {
            target: Some((out.to_path_buf(), fps)),
            writer: None,
            stream: 0,
            bpp,
            audio: audio.map(|f| (f, 0)),
            len: (w * h * 4) as usize,
            last: None,
            size: (w, h),
        }
    }

    #[allow(clippy::type_complexity)]
    fn create_writer(
        out: &Path,
        w: u32,
        h: u32,
        fps: u32,
        bpp: u32,
        audio: Option<PcmFormat>,
    ) -> Result<(IMFSinkWriter, u32, Option<u32>)> {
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

            // 0.15 bit per pixel per frame by default: sharp text, small
            // files; the Recording settings choose lower or higher.
            let bitrate = (u64::from(w) * u64::from(h) * u64::from(fps) * u64::from(bpp) / 100)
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
            // Microphone: AAC 128 kb/s from 16-bit PCM (#27).
            let audio_stream = match audio {
                Some(f) => {
                    let a = MFCreateMediaType().map_err(enc)?;
                    a.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                        .map_err(enc)?;
                    a.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC).map_err(enc)?;
                    a.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).map_err(enc)?;
                    a.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, f.rate)
                        .map_err(enc)?;
                    a.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, f.channels)
                        .map_err(enc)?;
                    a.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)
                        .map_err(enc)?;
                    let s = writer.AddStream(&a).map_err(enc)?;
                    let pcm = MFCreateMediaType().map_err(enc)?;
                    pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                        .map_err(enc)?;
                    pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                        .map_err(enc)?;
                    pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                        .map_err(enc)?;
                    pcm.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, f.rate)
                        .map_err(enc)?;
                    pcm.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, f.channels)
                        .map_err(enc)?;
                    pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, f.channels * 2)
                        .map_err(enc)?;
                    pcm.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, f.bytes_per_second())
                        .map_err(enc)?;
                    writer.SetInputMediaType(s, &pcm, None).map_err(enc)?;
                    Some(s)
                }
                None => None,
            };
            writer.BeginWriting().map_err(enc)?;
            Ok((writer, stream, audio_stream))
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
            let fmt = self.audio.map(|(f, _)| f);
            let (writer, stream, audio) =
                Self::create_writer(&out, self.size.0, self.size.1, fps, self.bpp, fmt)?;
            self.writer = Some(writer);
            self.stream = stream;
            if let (Some((f, _)), Some(s)) = (self.audio, audio) {
                self.audio = Some((f, s));
            }
        }
        Ok(())
    }

    fn push_audio(&mut self, pcm: &[u8], t: Duration) -> Result<()> {
        let (Some((f, stream)), Some(writer)) = (self.audio, self.writer.as_ref()) else {
            return Ok(());
        };
        if pcm.is_empty() {
            return Ok(());
        }
        let dur = Duration::from_secs_f64(
            f64::from(u32::try_from(pcm.len()).unwrap_or(u32::MAX))
                / f64::from(f.bytes_per_second()),
        );
        // SAFETY: see module docs.
        unsafe {
            let buf = MFCreateMemoryBuffer(pcm.len() as u32).map_err(enc)?;
            let mut p: *mut u8 = std::ptr::null_mut();
            buf.Lock(&raw mut p, None, None).map_err(enc)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr(), p, pcm.len());
            buf.Unlock().map_err(enc)?;
            buf.SetCurrentLength(pcm.len() as u32).map_err(enc)?;
            let s = MFCreateSample().map_err(enc)?;
            s.AddBuffer(&buf).map_err(enc)?;
            s.SetSampleTime(hns(t)).map_err(enc)?;
            s.SetSampleDuration(hns(dur)).map_err(enc)?;
            writer.WriteSample(stream, &s).map_err(enc)?;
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

/// Does the MP4 at `path` carry a sound track?
#[must_use]
pub fn has_audio(path: &Path) -> bool {
    use windows::Win32::Media::MediaFoundation::{
        MF_SOURCE_READER_FIRST_AUDIO_STREAM, MFCreateSourceReaderFromURL,
    };
    // SAFETY: see the module comment; COM/MF start and stop in pairs here.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_err() {
            CoUninitialize();
            return false;
        }
        let p = path.to_string_lossy();
        let p = p.strip_prefix(r"\\?\").unwrap_or(&p);
        let found = MFCreateSourceReaderFromURL(&HSTRING::from(p), None)
            .and_then(|r| r.GetCurrentMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32))
            .is_ok();
        let _ = MFShutdown();
        CoUninitialize();
        found
    }
}

/// Decode `path` with the Media Foundation source reader (video
/// processing on, so any H.264 comes out as RGB32) and hand sampled
/// frames to `f` as top-down RGBA.
pub fn read_frames(path: &Path, step: Duration, f: &mut crate::frames::OnFrame<'_>) -> Result<()> {
    use windows::Win32::Media::MediaFoundation::{
        IMF2DBuffer, IMFSample, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
        MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM,
        MFCreateSourceReaderFromURL,
    };
    use windows::core::Interface;

    // SAFETY: see the module comment; everything stays on this thread
    // between CoInitializeEx and CoUninitialize.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(enc)?;
        let result = (|| -> Result<()> {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&raw mut attrs, 1).map_err(enc)?;
            let attrs = attrs.ok_or_else(|| Error::Encode("no attributes".into()))?;
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(enc)?;
            // Media Foundation does not take `\\?\` verbatim paths (what
            // canonicalize returns).
            let p = path.to_string_lossy();
            let p = p.strip_prefix(r"\\?\").unwrap_or(&p);
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(p), &attrs).map_err(enc)?;
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let mt = MFCreateMediaType().map_err(enc)?;
            mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(enc)?;
            mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(enc)?;
            reader.SetCurrentMediaType(stream, None, &mt).map_err(enc)?;
            let cur = reader.GetCurrentMediaType(stream).map_err(enc)?;
            let size = cur.GetUINT64(&MF_MT_FRAME_SIZE).map_err(enc)?;
            let (w, h) = ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32);
            if w == 0 || h == 0 {
                return Err(Error::Encode("empty video".into()));
            }
            let stride = cur
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map_or((w * 4) as i32, |v| v as i32);
            let stride = if stride.unsigned_abs() < w * 4 {
                (w * 4) as i32
            } else {
                stride
            };
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            let mut next = Duration::ZERO;
            loop {
                let mut flags = 0u32;
                let mut ts = 0i64;
                let mut sample: Option<IMFSample> = None;
                reader
                    .ReadSample(
                        stream,
                        0,
                        None,
                        Some(&raw mut flags),
                        Some(&raw mut ts),
                        Some(&raw mut sample),
                    )
                    .map_err(enc)?;
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    break;
                }
                let Some(sample) = sample else { continue };
                let t = Duration::from_nanos(u64::try_from(ts).unwrap_or(0) * 100);
                if t < next {
                    continue;
                }
                while next <= t {
                    next += step.max(Duration::from_millis(1));
                }
                // The first buffer keeps its 2D interface (real pitch); a
                // contiguous copy would lose it.
                let buf = sample.GetBufferByIndex(0).map_err(enc)?;
                let row = (w * 4) as usize;
                if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
                    let mut p: *mut u8 = std::ptr::null_mut();
                    let mut pitch = 0i32;
                    b2.Lock2D(&raw mut p, &raw mut pitch).map_err(enc)?;
                    for y in 0..h as usize {
                        // A negative pitch (bottom-up) walks backwards from p.
                        let src = p.offset(y as isize * pitch as isize);
                        let line = std::slice::from_raw_parts(src, row);
                        bgra_to_rgba(line, &mut rgba[y * row..(y + 1) * row]);
                    }
                    let _ = b2.Unlock2D();
                } else {
                    let mut p: *mut u8 = std::ptr::null_mut();
                    let mut len = 0u32;
                    buf.Lock(&raw mut p, None, Some(&raw mut len))
                        .map_err(enc)?;
                    let data = std::slice::from_raw_parts(p, len as usize);
                    // Decoders pad rows (and sometimes the height) to 16
                    // pixels: 600 px wide comes back with a 2432-byte pitch.
                    let len = len as usize;
                    let pitch = [h as usize, (h as usize + 15) & !15]
                        .into_iter()
                        .find(|&hh| len.is_multiple_of(hh) && len / hh >= row)
                        .map_or(stride.unsigned_abs() as usize, |hh| len / hh);
                    for y in 0..h as usize {
                        // Negative default stride = bottom-up rows.
                        let src = if stride < 0 { h as usize - 1 - y } else { y };
                        if let Some(line) = data.get(src * pitch..src * pitch + row) {
                            bgra_to_rgba(line, &mut rgba[y * row..(y + 1) * row]);
                        }
                    }
                    let _ = buf.Unlock();
                }
                if !f(t, w, h, &rgba) {
                    break;
                }
            }
            Ok(())
        })();
        let _ = MFShutdown();
        CoUninitialize();
        result
    }
}

fn bgra_to_rgba(src: &[u8], dst: &mut [u8]) {
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        d.copy_from_slice(&[s[2], s[1], s[0], 255]);
    }
}
