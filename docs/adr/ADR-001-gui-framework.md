# ADR-001: GUI framework - native (egui) rather than Tauri 2

- Status: proposed (to be validated by LasFar), amended twice (below)
- Date: 2026-11-21
- Asana task: F3 · GUI spike - Tauri 2 vs native (egui / iced / Slint / GPUI)

## Context

PixTray has three UI surfaces: the region selection overlay (native in any
case, an F3 requirement), the annotation editor (vector layers, stylus,
144 Hz, potentially sensitive screen pixels), and the Settings panel. The
app lives in the tray all the time: idle RAM matters. Target: Windows 10
22H2+ / 11, including LTSC builds that may lack WebView2.

Two throwaway prototypes under `spikes/`: `tauri-spike` (Tauri 2.12,
Settings in WebView2) and `native-spike` (eframe/egui 0.37). The overlay is
the same shared native code (`overlay-common`: winit + layered window +
tiny-skia), so the shortcut > overlay latency is measured once on the real
path.

## Measurements (LasFar's machine, Win11, 2 screens 1920×1080, WebView2 v157)

| Metric | native (egui 0.37) | Tauri 2.12 |
|---|---|---|
| Release binary | 15.4 MB | 9.3 MB |
| Idle RAM (6 s) | ~192 MB | ~341 MB (incl. WebView2 processes) |
| `APP_READY` (main > first frame) | ~486 ms | ~266 ms |
| UI refresh FPS | ~173 | ~240 |
| Shortcut > overlay visible latency (median, 5 runs) | ~33 ms | ~32 ms (same code) |
| Runtime dependency | none | WebView2 (missing on some Win10 LTSC) |

F3 target "< 150 ms" for the overlay: ~33 ms, easily met in both cases
since the code is shared. Smoothness at 144 Hz is met in both cases too
(173 / 240 FPS on a 240 Hz screen).

## Decision

**Native stack: egui 0.37 (eframe) + winit + wgpu for real-time rendering,
tiny-skia for the editor's software compositing.**

Deciding reasons:

1. **Captured pixels never go through a Chromium engine.** With Tauri,
   every capture (potentially sensitive screen content) would go into the
   WebView2 renderer for annotation. Natively, the buffers stay in our
   process: consistent with the threat model (S1) and automatic masking
   (S3).
2. **No runtime dependency.** No WebView2 to deploy, no bootstrapper mode;
   the app works on Win10 LTSC and in locked-down environments.
3. **Lower resident RAM** (~150 MB less) for a permanent tray process.
4. **A single stack** for overlay, editor and settings: the editor canvas
   reaches the capture buffers directly, with no IPC serialization to a
   WebView.

Accepted trade-offs:

- egui: theming, i18n and accessibility are poorer than the web; the API
  moves fast (0.37 renamed `App::update` > `ui` and reworked panels, seen
  during the spike). Versions will be pinned.
- egui 0.37 requires rustc ≥ 1.95: raise `rust-toolchain.toml` to 1.100.0
  and the workspace MSRV to 1.95 when `pixtray-app` adopts egui (CI
  follows `rust-toolchain.toml`).
- Heavier binary (+6 MB): acceptable.

Tauri stays the documented plan B: if a hard problem blocks egui (see E2:
"if the GUI spike takes more than a week, take Tauri"), Settings and
history move to a WebView without touching the overlay or the core.

## Rejected alternatives

- **iced 0.14**: multi-window and overlay use cases less proven; the Elm
  loop is overkill for a canvas editor.
- **Slint 1.19**: licence (GPL-3.0 / royalty-free / commercial)
  incompatible with our `cargo-deny` and MIT/Apache distribution; DSL
  outside Rust.
- **GPUI 0.2**: young Windows support, thin ecosystem; risky for a solo
  side project (Cap did it with a dedicated team).

## Consequences

- `pixtray-app`: eframe shell (tray through `tray-icon`, multi-window for
  the editor and Settings).
- The overlay reuses the code proven in `spikes/overlay-common` (one
  layered window per screen, `UpdateLayeredWindow`, Per-Monitor-V2 input).
- Stylus input: pressure through winit events; to validate on hardware
  (F3 edge case, not tested for lack of a stylus).
- `spikes/` stays in the repo as documentation; none of these crates is
  published or packaged.

## Amendment 2026-11-26: PixTray window in WebView2 (U2)

LasFar's request: an interface like ZoneLock (same visual system, in
electric pink) and a history that is a real gallery (thumbnails,
multi-select, folders, rename). The "PixTray" window (captures + settings)
therefore becomes a WebView2 page compiled into the exe
(`crates/pixtray-app/src/web/app.html`, `webui.rs`), like ZoneLock.

- What does not change: the overlay stays native (winit + tiny-skia), and
  so does the tray. The binary ships no browser: it uses the Windows
  WebView2 runtime.
- RAM cost: the window runs in its own process (`pixtray ui`); WebView2
  only exists while it is open. The idle tray pays nothing.
- No network: page loaded with `NavigateToString`, every navigation
  cancelled, CSP `default-src 'none'`, images served by two local folder
  mappings (`thumbs.pixtray`, `captures.pixtray`), the browser's
  background networking turned off (`--disable-background-networking`...).
- Without the WebView2 runtime (some LTSC): this ADR's egui settings stay
  the fallback, and the gallery opens Explorer.

## Amendment 2026-12-04: editor in WebView2 (PixTray Studio)

LasFar's feedback: the native editor was neither smooth nor complete
enough (blur only appeared on release, a bar of text buttons). The editor
becomes a WebView2 page (`studio.rs`, `web/studio.html`): accelerated
canvas, live preview of every object including blur / pixelate / mask,
tool palette, options bar, layers, steps, handles, smooth zoom and pan,
stylus pressure (Pointer Events). The document is still the same
`.pixtray.json`; **export always goes through `pixtray-annotate`** (Rust),
so the saved image is the one agents see. The winit + tiny-skia editor
stays the fallback without WebView2.
