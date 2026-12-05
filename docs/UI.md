# PixTray interface

The PixTray window (`pixtray ui`, left click on the tray icon) follows
ZoneLock's visual system (Dispattern V2, see `ZoneLock/docs/UI.md`) with a
single change: the accent is **electric pink**. Every new screen uses these
tokens and components; if something does not fit, extend this file first.

## Tokens

| Token | Value | Role |
|---|---|---|
| `--dp-bg` | `#09080b` | window |
| `--dp-void` | `#050407` | thumbnail background |
| `--dp-card` | `#131016` | cards, fields |
| `--dp-elevated` | `#1b171f` | hover, menus, toasts |
| `--dp-muted-bg` | `#241e28` | switch off |
| `--dp-fg` | `#f1eef2` | text |
| `--dp-muted` | `#9a8f9e` | hints, labels |
| `--dp-primary` | `#ff2d95` | accent, selection, focus |
| `--dp-primary-fg` | `#1f0011` | text on the accent |
| `--dp-accent` | accent at 16 % | active nav, selection |
| `--dp-ice` | `#ffb3da` | info, links |
| `--dp-ok` `--dp-warn` `--dp-danger` | `#34d399` `#fbbf24` `#f43f5e` | statuses |

Themes (U4): dark (above), light, or the Windows app mode (Settings >
General > Theme, default). The light theme keeps the same roles with AA
colours (`--dp-primary` `#be0065`, `--dp-muted` `#5f5367` on `#f6f3f7` /
white); the lightbox and the overlays drawn on thumbnails stay dark. The
page sets `data-theme` on `<html>` and posts `{type: "theme"}` so the
host matches the title bar. Studio follows the same setting.

Fonts: Figtree (text), Syne (titles), JetBrains Mono (labels,
numbers), embedded as data URIs (licences in
`crates/pixtray-app/src/web/fonts/OFL.txt`). Static background (glow + 48 px
grid), no background animation.

Logo: four pink capture corners around one pixel, transparent background
(`docs/images/logo.svg`, `logo.rs` for the tray and window icons; the
centre pixel turns red while a capture runs).

## Language

English and French. Rust strings are English with a French table
(`i18n.rs`); the pages keep French source strings translated by
`web/i18n.js` (exact strings, rules for dynamic text, markup through
`I18N.html`). The language follows Windows unless set in Settings >
General. Two tests keep it complete: `every_rust_string_is_translated`
(every `t("...")` has a French row) and `every_web_string_is_translated`
(every French string of the pages has an English entry).

## Accessibility (U4)

- Every control has a name for Narrator: rows name their field, icon
  buttons carry a title, gallery tiles are `option`s (name, app, size) in
  a multi-select `listbox` per day.
- Keyboard: Tab moves through the page; in the gallery, arrows move
  between tiles, Space selects (Ctrl+Space adds), Enter opens the viewer,
  the Menu key or Shift+F10 opens the tile or folder menu; menus take
  arrows, Home, End, Escape. Dialogs and the viewer are modal: focus
  stays inside and goes back where it was on close.
- Text contrast is AA in both themes (checked with an audit over every
  page, menu, dialog and the viewer); `prefers-reduced-motion` turns
  animations off, Windows high contrast (`forced-colors`) keeps borders.

## Pages

- **My captures**: search (name, app, title, folder, and the text inside the captures, read by local OCR), sort, thumbnail size
  (slider, remembered per machine), folder chips (All, No folder, folders,
  + New folder), grid grouped by day.
  - Click = select, Ctrl = add / remove, Shift = range, drag on empty
    space = rubber band, Ctrl+A, Esc.
  - Hover on a thumbnail: copy the image, copy the agent reference,
    annotate, delete, "…" menu (view large, open, Explorer, rename, move,
    pin). Right click = same menu.
  - Selection bar at the bottom: Copy, References, Bundle, Move, Delete.
  - Drag thumbnails onto a folder chip = move.
  - Double click / Enter = viewer (arrows, Esc).
  - Shortcuts: Ctrl+C image(s), Ctrl+Shift+C references, F2 rename,
    E annotate, Del delete.
- **Bundles**: list, copy the path, annotate, open.
- **Settings**: General, Capture, Shortcuts (key recording boxes),
  After-capture profile (Auto / Friends / Agent / Annotate + "agent"
  apps), Agents (MCP), Security, Storage, About (updates). Every change
  applies at once (toast "Saved"); a refused rule is rolled back with a
  red toast.

## Welcome (U2)

On first launch the tray opens the PixTray window with a three-step
welcome (`general.onboarded` in the config, set when it is finished or
skipped; About > Show the welcome again):

1. The two shortcuts with their current keys. If Windows sends Print
   Screen to the Snipping Tool (`PrintScreenKeyForSnippingEnabled`), a
   button gives it back (per-user setting, reversible).
2. The after-capture profile (Auto recommended).
3. AI agents: off by default, what they can and cannot do, Allow and
   Connect an agent.

Isolated instances (`PIXTRAY_INSTANCE`) never show it.

## Capture overlay

Print Screen dims every screen. A bar at the top of the screen under the
cursor picks the output (**Screenshot** by default, **GIF**, **Video**,
**Pin**) and the shape or tool (**Region**, **Window**, **Screen**,
**Color**, **Ruler**), like the Snipping Tool; keys C / G / V / P and
R / W / S / I / L. Color copies the pixel under the click as HEX, RGB and
HSL; Ruler shows the distance while dragging and copies it on release; a
pinned capture floats where it was taken (drag to move, wheel to zoom,
Ctrl+wheel for opacity, T to let clicks through, Ctrl+C to copy, Esc or a
double click to close). The overlay never appears in captures. The area being dragged has a pink border and
a live "width × height" label. GIF and Video then record with a pink frame
and a timer / Stop control, both excluded from the recording.

## PixTray Studio (editor)

`pixtray edit <image>` (Annotate, tray menu, gallery). Same tokens.

- Top bar: file (pink dot = not saved), undo / redo, zoom (fitted until
  you zoom yourself), Copy, Reference, **Save** (primary), "…" menu (save
  as, bundle, send to the agent, steps as Markdown).
- Tool palette on the left (shortcut shown on each button), contextual
  options bar (colours, width, opacity, fill, corners, arrow head and
  curve, text size / bold / bubble / outline, blur strength, block size,
  mask colour).
- Right panel: layers (select, move up / down, delete), steps for the
  agent (editable comments), image (rotate, mirror, export size, full
  frame).
- Status bar: x, y in image pixels, current area, selection, export size.
  These are the coordinates `annotate_capture` uses.
- Everything is drawn live during the gesture, effects included.

## Behaviour

- Folders are real folders under `captures/`. Renaming or moving changes
  the file on disk and the database together; the annotation document
  follows its image. Never overwrite: `name (2)`.
- Deleting always asks first (no recycle bin).
- The MCP HTTP token is never sent to the page.
- Opening again (tray, notification) brings the open window to the right
  page and selects the capture.
