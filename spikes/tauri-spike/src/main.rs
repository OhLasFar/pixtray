//! Prototype A for the F3 spike: Tauri 2.
//!
//! Settings/editor UI in WebView2 (HTML), while the region-selection overlay
//! stays native (`overlay-common`) exactly as in the all-native prototype.
//! Triggers: HTML button, `Ctrl+Shift+F10`, `--self-test-overlay`.

use std::time::{Duration, Instant};

#[tauri::command]
fn spawn_overlay() {
    let t0 = Instant::now();
    std::thread::spawn(move || {
        let _ = overlay_common::run_overlay(t0, None, "button");
    });
}

#[tauri::command]
fn report_fps(fps: f64) {
    println!("TAURI_FPS {fps:.1}");
}

fn main() {
    let t_start = Instant::now();

    // Scripted overlay-latency measurement; exits without starting the GUI.
    if std::env::args().any(|a| a == "--self-test-overlay") {
        overlay_common::self_test(5, Duration::from_millis(700));
        return;
    }

    let _hotkey = overlay_common::register_hotkey(|| {
        let t0 = Instant::now();
        std::thread::spawn(move || {
            let _ = overlay_common::run_overlay(t0, None, "hotkey");
        });
    })
    .map_err(|e| eprintln!("hotkey registration failed: {e}"))
    .ok();

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![spawn_overlay, report_fps])
        .setup(move |_app| {
            println!("APP_READY tauri ms={:.1}", t_start.elapsed().as_secs_f64() * 1000.0);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
