//! Real-hardware enumeration checks (C1 acceptance). Needs an actual
//! session with displays; the CI windows runner has one.

use pixtray_capture::{CaptureBackend, CaptureOpts, CaptureTarget, FrameData, XcapBackend};

#[test]
fn displays_are_enumerated_with_sane_geometry() {
    let backend = XcapBackend::new();
    let displays = backend.displays().expect("display enumeration");
    assert!(!displays.is_empty(), "at least one display");

    let primaries = displays.iter().filter(|d| d.primary).count();
    assert_eq!(primaries, 1, "exactly one primary display");
    assert!(displays[0].primary, "primary is listed first");

    for d in &displays {
        assert!(!d.bounds_physical.is_empty(), "{d:?}");
        assert!(d.scale >= 1.0 && d.scale <= 5.0, "{d:?}");
        // logical bounds must be physical/scale within rounding
        assert_eq!(d.bounds_logical, d.bounds_physical.to_logical(d.scale));
    }
}

#[test]
fn windows_enumeration_runs() {
    let backend = XcapBackend::new();
    // Headless runners can legitimately show no windows; enumeration
    // must not fail either way.
    let _windows = backend.windows().expect("window enumeration");
}

#[test]
fn primary_display_captures_a_frame() {
    let backend = XcapBackend::new();
    let displays = backend.displays().expect("displays");
    let primary = &displays[0];
    let frame = backend
        .capture(
            &CaptureTarget::Display(primary.id.clone()),
            &CaptureOpts::default(),
        )
        .expect("display capture");
    match &frame.data {
        FrameData::Rgba8(px) => {
            assert_eq!(px.len() as u64, u64::from(frame.w) * u64::from(frame.h) * 4);
        }
        FrameData::F16(_) => panic!("unexpected fp16 frame from xcap"),
    }
    assert_eq!(
        i32::try_from(frame.w).expect("frame width"),
        primary.bounds_physical.width()
    );
    assert_eq!(
        i32::try_from(frame.h).expect("frame height"),
        primary.bounds_physical.height()
    );
    assert_eq!(frame.backend, "xcap");
    assert_eq!(
        frame.origin,
        (primary.bounds_physical.left, primary.bounds_physical.top)
    );
}

#[test]
fn unknown_display_reports_not_found() {
    let backend = XcapBackend::new();
    let err = backend
        .capture(
            &CaptureTarget::Display("no-such-display".into()),
            &CaptureOpts::default(),
        )
        .expect_err("should be NOT_FOUND");
    assert_eq!(err.code(), "NOT_FOUND");
}
