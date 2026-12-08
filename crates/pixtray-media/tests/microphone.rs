//! #27: an MP4 recorded with the microphone has an audio track. Needs a
//! desktop and a microphone: `cargo test -p pixtray-media --test
//! microphone -- --ignored`.

#![cfg(target_os = "windows")]

use std::time::Duration;

use pixtray_media::{Area, MediaKind, Options, Recorder};

#[test]
#[ignore = "needs a desktop and a microphone"]
fn mp4_with_microphone_has_an_audio_track() {
    let mics = pixtray_media::audio::microphones();
    eprintln!("microphones: {}", mics.len());
    assert!(!mics.is_empty(), "no microphone on this machine");
    let dir = tempfile::tempdir().expect("tmp");
    let out = dir.path().join("mic.mp4");
    let rec = Recorder::start_with(
        Area {
            x: 0,
            y: 0,
            w: 64,
            h: 64,
        },
        MediaKind::Mp4,
        &out,
        Options {
            microphone: Some("default".into()),
            ..Options::default()
        },
    )
    .expect("start");
    std::thread::sleep(Duration::from_secs(2));
    let r = rec.stop().expect("stop");
    assert!(r.frames > 10, "frames {}", r.frames);
    assert!(
        pixtray_media::frames::has_audio(&out),
        "no audio track in {}",
        out.display()
    );
}
