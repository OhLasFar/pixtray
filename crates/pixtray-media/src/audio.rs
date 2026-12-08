//! Microphone capture for MP4 recordings (#27): list the capture devices
//! and read one as 16-bit PCM through the Media Foundation source reader,
//! which converts and resamples to what the AAC encoder takes.
//!
//! SAFETY (whole module): COM objects are created and used on the thread
//! that called `CoInitializeEx`; the activation array from
//! `MFEnumDeviceSources` is released and freed exactly once; locked
//! buffers are unlocked before the next call.

#![allow(unsafe_code, clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFSample, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_ENDPOINT_ID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_GUID, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MFAudioFormat_PCM,
    MFCreateAttributes, MFCreateDeviceSource, MFCreateMediaType,
    MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources, MFMediaType_Audio, MFSTARTUP_FULL,
    MFShutdown, MFStartup,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::core::{GUID, HSTRING, PWSTR};

use crate::{Error, Result};

/// `MF_VERSION`.
const MF_VERSION: u32 = 0x0002_0070;

fn err<E: std::fmt::Display>(e: E) -> Error {
    Error::Encode(format!("microphone: {e}"))
}

/// A microphone Windows knows about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Microphone {
    /// Endpoint id (stable across restarts), what the settings store.
    pub id: String,
    /// Name shown to the user.
    pub name: String,
}

/// PCM format the microphone is read in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcmFormat {
    /// Samples per second (44 100 or 48 000: what AAC takes).
    pub rate: u32,
    /// 1 or 2.
    pub channels: u32,
}

impl PcmFormat {
    /// Bytes per second of 16-bit PCM.
    #[must_use]
    pub fn bytes_per_second(self) -> u32 {
        self.rate * self.channels * 2
    }
}

/// One block of PCM, at `t` since the recording started.
pub struct Chunk {
    /// Interleaved 16-bit little-endian samples.
    pub pcm: Vec<u8>,
    /// Start time.
    pub t: Duration,
}

struct Mf;

impl Mf {
    fn start() -> Result<Self> {
        // SAFETY: COM and MF start/stop in pairs on this thread (Drop).
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(err)?;
        }
        Ok(Self)
    }
}

impl Drop for Mf {
    fn drop(&mut self) {
        // SAFETY: paired with `start`.
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

fn audcap_attrs() -> Result<IMFAttributes> {
    // SAFETY: see module docs.
    unsafe {
        let mut a: Option<IMFAttributes> = None;
        MFCreateAttributes(&raw mut a, 2).map_err(err)?;
        let a = a.ok_or_else(|| err("no attributes"))?;
        a.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_GUID,
        )
        .map_err(err)?;
        Ok(a)
    }
}

fn string(act: &IMFActivate, key: &GUID) -> Option<String> {
    // SAFETY: the returned string is freed with CoTaskMemFree.
    unsafe {
        let mut p = PWSTR::null();
        let mut len = 0u32;
        act.GetAllocatedString(key, &raw mut p, &raw mut len).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// The microphones plugged in now, the system default first when Windows
/// lists it first (it usually does).
#[must_use]
pub fn microphones() -> Vec<Microphone> {
    let Ok(_mf) = Mf::start() else {
        return Vec::new();
    };
    let Ok(attrs) = audcap_attrs() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // SAFETY: `list` holds `count` activations, each released by its
    // Option drop, then the array itself is freed.
    unsafe {
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        if MFEnumDeviceSources(&attrs, &raw mut list, &raw mut count).is_err() || list.is_null() {
            return out;
        }
        for i in 0..count as usize {
            let slot = &mut *list.add(i);
            if let Some(act) = slot.take()
                && let (Some(id), Some(name)) = (
                    string(&act, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_ENDPOINT_ID),
                    string(&act, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME),
                )
            {
                out.push(Microphone { id, name });
            }
        }
        CoTaskMemFree(Some(list as *const _));
    }
    out
}

/// Read microphone `id` (`""` or `"default"` = the first one) until
/// `stop`, sending PCM chunks to `tx`. `ready` gets the negotiated format
/// first (or the error), so the MP4 writer can declare the audio track
/// before it starts. Runs on its own thread; blocks.
pub fn capture(
    id: &str,
    t0: Instant,
    ready: &std::sync::mpsc::Sender<Result<PcmFormat>>,
    tx: &SyncSender<Chunk>,
    stop: &AtomicBool,
) {
    let run = || -> Result<()> {
        let _mf = Mf::start()?;
        let attrs = audcap_attrs()?;
        let id = if id.is_empty() || id == "default" {
            microphones()
                .into_iter()
                .next()
                .map(|m| m.id)
                .ok_or_else(|| err("no microphone found"))?
        } else {
            id.to_string()
        };
        // SAFETY: see module docs.
        unsafe {
            attrs
                .SetString(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_ENDPOINT_ID,
                    &HSTRING::from(id.as_str()),
                )
                .map_err(err)?;
            let source = MFCreateDeviceSource(&attrs).map_err(err)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, None).map_err(err)?;
            let stream = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
            let mut fmt = None;
            for (rate, channels) in [(48_000, 2), (44_100, 2), (48_000, 1), (44_100, 1)] {
                let mt = MFCreateMediaType().map_err(err)?;
                mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                    .map_err(err)?;
                mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                    .map_err(err)?;
                mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                    .map_err(err)?;
                mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)
                    .map_err(err)?;
                mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)
                    .map_err(err)?;
                if reader.SetCurrentMediaType(stream, None, &mt).is_ok() {
                    fmt = Some(PcmFormat { rate, channels });
                    break;
                }
            }
            let fmt = fmt.ok_or_else(|| err("no PCM format the encoder takes"))?;
            let _ = ready.send(Ok(fmt));
            // Sample times are the device's: rebase them on the first one,
            // placed at the moment it arrived (minus its own length).
            let mut base: Option<(i64, Duration)> = None;
            while !stop.load(Ordering::SeqCst) {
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
                    .map_err(err)?;
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    break;
                }
                let Some(sample) = sample else { continue };
                let buf = sample.ConvertToContiguousBuffer().map_err(err)?;
                let mut p: *mut u8 = std::ptr::null_mut();
                let mut len = 0u32;
                buf.Lock(&raw mut p, None, Some(&raw mut len))
                    .map_err(err)?;
                let pcm = std::slice::from_raw_parts(p, len as usize).to_vec();
                let _ = buf.Unlock();
                let length = Duration::from_secs_f64(
                    f64::from(u32::try_from(pcm.len()).unwrap_or(u32::MAX))
                        / f64::from(fmt.bytes_per_second()),
                );
                let (ts0, start) = *base.get_or_insert((ts, t0.elapsed().saturating_sub(length)));
                let t = start + Duration::from_nanos(u64::try_from(ts - ts0).unwrap_or(0) * 100);
                if tx.send(Chunk { pcm, t }).is_err() {
                    break;
                }
            }
        }
        Ok(())
    };
    if let Err(e) = run() {
        let _ = ready.send(Err(e));
    }
}
