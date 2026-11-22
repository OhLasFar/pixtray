#![no_main]

use libfuzzer_sys::fuzz_target;

// Feeds arbitrary bytes to the IPC frame and envelope parsers. Exercises the
// same entry points as the deterministic corpus test in
// `crates/pixtray-ipc/tests/ipc.rs`; a panic here is a bug.
fuzz_target!(|data: &[u8]| {
    pixtray_ipc::fuzz::decode_frames(data);
    pixtray_ipc::fuzz::decode_request(data);
});
