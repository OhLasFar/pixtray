# GUI spike (task F3)

Throwaway prototypes used to pick the GUI stack for PixTray. Nothing in this
directory ships; the main workspace lives in `../crates`.

## Candidates

| Prototype | Stack | What is measured |
|---|---|---|
| `tauri-spike` | Tauri 2, settings UI in WebView2 (HTML) | exe size, idle RAM incl. `msedgewebview2` children, `APP_READY`, WebView2 dependency |
| `native-spike` | eframe/egui 0.37 + winit | exe size, idle RAM, `APP_READY`, egui repaint FPS |

`overlay-common` is the shared native selection overlay: one topmost layered
window per monitor, per-pixel alpha via `UpdateLayeredWindow`, rubber-band
drawn with tiny-skia. The overlay is native **in both architectures** (F3), so
its trigger-to-visible latency is measured once, through the same code path,
by `--self-test-overlay`.

## Triggers

- `Ctrl+Shift+F10` global hotkey (registered while either app runs)
- "Simulate region capture" button (French label in the mock) in each settings mock
- `Esc` or mouse release dismisses the overlay

## Bench

```powershell
powershell -File spikes\measure.ps1
```

Builds in release, then reports binary size, idle RAM (4 s), `APP_READY`
startup time and the median overlay latency over 5 self-closing sessions.

## Results (LasFar's box, 2026-11-21)

Machine: Windows 11, 2 displays 1920x1080 stacked, WebView2 157.0.4341.60.

| Metric | native (egui) | Tauri 2 |
|---|---|---|
| Release exe size | 15.4 MB | 9.3 MB |
| Idle RAM (6 s) | ~192 MB | ~341 MB (incl. WebView2 children) |
| `APP_READY` | ~486 ms | ~266 ms |
| Overlay median (5 runs) | ~33 ms (shared path) | ~32 ms (shared path) |
| UI repaint FPS (240 Hz screen) | ~173 | ~240 |

Decision: native stack (egui). See `docs/adr/ADR-001-gui-framework.md`.

Toolchain note: egui/eframe 0.37 require rustc >= 1.95; the spike pins
`1.100.0` in `spikes/rust-toolchain.toml`.
