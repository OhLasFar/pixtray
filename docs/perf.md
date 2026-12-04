# Performance budget (U5)

Measured on 2026-11-22, `--release` build, Windows 11, two 1920×1080
screens at 100 %, isolated instance (`PIXTRAY_DATA_DIR` +
`PIXTRAY_INSTANCE`).

| Metric | Target | Measured | Status |
|---|---|---|---|
| Shortcut > overlay visible | < 150 ms | ~33 ms (F3 spike, same overlay code) | OK |
| Capture > PNG file, CLI (process start included) | < 300 ms (to the clipboard) | 328 ms median | Gap: the shortcut path also starts a process now; measure on that path |
| Idle RAM (tray app) | < 60 MB | 32 MB working set, 7 MB private | OK |
| RAM after 5 agent captures | - | 68 MB working set | Info (OCR engine + font loaded) |
| Idle CPU | ≈ 0 % | 0.3 % (tray loop wakes every 100 ms) | OK, can improve (wait on events) |
| Agent `capture` of a screen, OCR + masking | - | 465 ms median, 193 KB base64 image (< 1 MB) | OK |
| `pixtray.exe` binary | installer < 20 MB | 21.7 MB uncompressed | Gap to review at packaging (P1): compressed installer expected ~8 MB |
| GIF recording (800×500) | 12 fps | 36 frames in 3.3 s | OK |

Reproduce: `python scripts/perf.py target/release/pixtray.exe` (see
`scripts/perf.py`).

Not done in the MVP: an automatic CI benchmark with a +20 % alert. The
script above is the manual reference at each milestone.
