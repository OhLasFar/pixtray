# F7 - ZoneLock audit: reusable Windows building blocks

Date: 2026-11-22. Audited source: `C:\Users\LasFar\Documents\_Dev\ZoneLock`
(v1.0.7, `windows` 0.62 / windows-rs, static exe, no injection).

## Licence

ZoneLock and PixTray are both **GPL-3.0-or-later**, with `OhLasFar` as the
only contributor (checked in `git log`). Porting code from ZoneLock to
PixTray therefore needs no licence juggling: the GPL covers both repos.

If an outside contributor ever joins ZoneLock: their code stays GPL,
compatible with PixTray as long as PixTray stays GPL, but provenance
marking is still required for attribution.

## Inventory

| ZoneLock block | File | Size | Reusable for | Verdict |
|---|---|---|---|---|
| Monitor enumeration + DPI + EDID hw_id + internal / virtual / clone detection | `monitor.rs` | 19 KB | C1-C5 (per-screen capture, `display_id`, `scale` in `captures`), stable display identity | **Port** |
| Pure rectangle maths (testable without a session) | `rect.rs` | 7.8 KB | everywhere (region, bounds, OCR boxes) | **Port** (small) |
| `DWMWA_EXTENDED_FRAME_BOUNDS` = visible rect without invisible borders; `SWP_NOSENDCHANGING` | `place.rs` | 10 KB | C4/C9 (capture a window's real geometry) | **Port** (the bounds part) |
| Window inspection: rect, class, exe, pid, `DWMWA_CLOAKED`, iconic, shell class deny list | `wininfo.rs` | 4.7 KB | C4/C9 (window capture), MCP list-windows tool (M3), S1 allow list | **Port** |
| Shortcut parser (`"Win+Alt+Z"` -> mods + VK), `vk_from_name`, `mods_held` (polling, OS-reserved combos) | `hotkeys.rs` | 10.7 KB | H1/H2. Spec = `global-hotkey` crate for the 2 hotkeys; `mods_held` is the fallback for combos the OS reserves | **Port** (parse / labels; not RegisterHotKey) |
| Click-through multi-screen overlay (`WS_EX_TRANSPARENT`, layered, one HWND per monitor) | `dragzones.rs` | 13 KB | S3 visible indicator during agent captures + C2 region selection (dim + rect) | **Port the pattern** (egui could do it too, decide at C2) |
| GDI "card" window `WS_EX_NOACTIVATE` + `MA_NOACTIVATE` (never takes focus) | `planprompt.rs`, `cheatsheet.rs`, `welcome.rs` | 10-14 KB | S3 non-intrusive capture indicator | **Pattern** (egui / Win32 code to rewrite) |
| PerMonitorV2 manifest + `winresource` + ICO encoder (BGRA -> .ico) in build.rs | `build.rs`, `logo.rs`, `icon.rs` | 4 KB | exe packaging + H5 tray icon | **Port** (almost as is) |
| Tray icon + menu + hidden message window, `UiCmd` | `tray.rs` | 12 KB | H5. Spec suggests the `tray-icon` crate; this raw Win32 code is the proven plan B | **Reference** (decide at H5) |
| WinEvent hook `WINEVENT_OUTOFCONTEXT` + dedicated message loop + thread-local ctx | `watcher.rs` | 43 KB | S tasks (watch target windows), injection-free pattern already proven | **Pattern** |
| `segoe(pt,w,dpi)` = `pt*dpi/72` (never /96), `GetDpiForWindow`, `WM_DPICHANGED`, `AdjustWindowRectExForDpi` | `uidraw.rs`, UI notes | 6.4 KB | A* annotation editor, any custom window | **DPI recipes** (port the formulas, not the GDI code) |
| HKCU Run key autostart without admin | `autostart.rs` | 2.6 KB | U1/U5 (start at login) | **Port** |
| WebView2 settings panel + `uimodel` | `webui.rs`, `uimodel.rs` | 26+37 KB | Settings | Originally **No** (ADR-001 picked egui); later adopted, see the ADR-001 amendments |
| `update.rs` WinHTTP -> api.github.com | `update.rs` | 24.8 KB | update check | Originally **No** (no network); later adopted as the only network exception (SHA256SUMS, generic UA, can be turned off) |
| Minimal file log | `log.rs` | 2.5 KB | - | **No**: F6 ships tracing-appender |
| Zones / plans / memory / resnap / setups / drag-snap / unsnap engine | `engine.rs`, `plans.rs`, `memory.rs`, `resnap.rs`, `setups.rs`, `unsnap.rs`, `dragzones.rs` (logic), `state.rs`, `zones.rs`, `presets.rs` | ~90 KB | none: ZoneLock business logic | **No** |

## Decision

**Copy / adapt file by file into the relevant PixTray crates. Both projects
being GPL-3.0, ported code keeps its licence as is: no relicensing needed.
No shared `lasfar-win` crate for now.**

Why no shared crate now:
- ~6 useful modules, windows-rs 0.62 vs windows-sys 0.61 dependencies to
  translate: porting is already work, better do it in PixTray style
  (unsafe deny + SAFETY, `thiserror`, scoped `#[allow]`).
- A shared crate creates a third artefact to version / publish between two
  repos for little code. Re-evaluate if a third project needs it.
- If `lasfar-win` ever exists, it will be GPL-3.0 like both consumers.

Marking when porting: a `// ported from ZoneLock <file>` comment + an entry
in this file if the list changes.

## Non-code recipes to keep in mind (from ZoneLock's AGENTS.md)

- `Win+Alt+arrows` are eaten by Windows 11 keyboard snap; avoid
  Ctrl+Alt+letter (AltGr on AZERTY); probe RegisterHotKey in the
  interactive session only.
- Always `SWP_NOACTIVATE` on any placement: never steal focus.
- `WS_CHILD` excluded from inspected windows (WebView2 / Chromium
  children).
- Measure `DWMWA_EXTENDED_FRAME_BOUNDS` AFTER restoring a maximized window
  (~8 px of invisible borders otherwise).
- `OnceLock<T>` Send+Sync for wndproc statics (an AtomicIsize pointer
  already crashed ZoneLock on WM_COMMAND).
- Windows moves windows BEFORE the WinEvents arrive: resnaps must compare
  rect + work + name + dpi, not just the rect.
