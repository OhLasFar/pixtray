# PixTray user guide

PixTray takes screenshots, GIFs and videos from the Windows tray, lets you
annotate them, and can show your screen to AI agents through a local MCP
server. Agents see; they never click or type.

- [Install](#install)
- [Shortcuts](#shortcuts)
- [Capturing](#capturing)
- [GIF and video](#gif-and-video)
- [After a capture: profiles](#after-a-capture-profiles)
- [My captures](#my-captures)
- [PixTray Studio](#pixtray-studio)
- [Bundles](#bundles)
- [AI agents](#ai-agents)
- [Command line and watch mode](#command-line-and-watch-mode)
- [Privacy and security](#privacy-and-security)
- [Updates and uninstall](#updates-and-uninstall)
- [FAQ](#faq)

## Install

1. Download `pixtray-setup-v….exe` from the
   [releases](https://github.com/OhLasFar/pixtray/releases) and run it. No
   admin rights: it installs for your account in
   `%LOCALAPPDATA%\Programs\PixTray`. Options: start with Windows, add to
   PATH (handy for `pixtray mcp`), desktop shortcut.
   With winget: `winget install OhLasFar.PixTray` (once the package is
   accepted).
   Portable instead: `pixtray.exe` or the zip, anywhere you like.
2. A welcome shows the shortcuts, the profile and the agents (About >
   Show the welcome again).
3. The pink icon lives in the tray, under "^" if Windows hides it; drag it
   next to the clock. Left click = your captures and the settings. Right
   click = the menu.

Windows 10 22H2 or 11, 64-bit. The PixTray window and the editor use
WebView2 (built in on Windows 11 and up-to-date Windows 10).

## Shortcuts

| Keys | What it does |
|---|---|
| `Print Screen` | Capture; the image, the file **and** its path go to the clipboard - the app you paste into picks what it supports |
| `Ctrl+Alt+Shift+K` | Cut every agent off at once (kill switch) |

Change them in Settings > Shortcuts (click a box, press the keys). If
Windows opens the Snipping Tool on Print Screen, the welcome has a button
to give the key back (it is Windows' "Use the Print screen key to open
screen capture" setting).

### `Win+Shift+S`

Muscle memory sends many of us to `Win+Shift+S`, but that combo belongs
to Windows' Snipping Tool: the shell owns it and `RegisterHotKey` cannot
take it for another app, so PixTray (or any other app) can never register
it directly. Two ways to keep the reflex:

- **PowerToys Keyboard Manager** (no code): install
  [PowerToys](https://learn.microsoft.com/windows/powertoys/), open
  Keyboard Manager > Remap a shortcut, map `Win+Shift+S` to your PixTray
  capture shortcut (default `Print Screen`, shown in Settings >
  Shortcuts). PixTray then fires on `Win+Shift+S`.
- **AutoHotkey**: the same remap as a script, for example with the
  default shortcut: `#+s::Send "{PrintScreen}"` (`#` = Win, `+` =
  Shift), or send whatever you configured in Settings > Shortcuts.

PixTray shows the same hint under Settings > Shortcuts.

## Capturing

Print Screen dims every screen and shows a bar at the top:

- output: **Screenshot** (default), **GIF**, **Video** (keys C / G / V);
- shape: **Region** (drag), **Window** (click one), **Screen** (keys R / W
  / S).

The size of the area shows while you drag. Esc cancels.

The same bar has three tools:

- **Pin** (P): the capture floats on top of everything, where it was
  taken. Drag to move it, wheel to zoom, Ctrl+wheel for opacity, T to let
  clicks go through it, Ctrl+C to copy it, Esc or a double click to close.
- **Color** (I): click a pixel to copy its colour (`#RRGGBB`, `rgb()`,
  `hsl()`).
- **Ruler** (L): drag between two points; the distance shows live and is
  copied on release.

The tray menu also has Region / Window / Screen captures and a timer.

## GIF and video

Pick GIF or Video in the bar, then the area. A pink frame and a small
control with a timer and **Stop** stay on screen; neither is recorded.
Esc or Stop ends it. GIFs stop by themselves after a minute.

- GIF: 12 frames per second, at most 960 px wide (smaller files).
- Video: MP4 (H.264) at 30 frames per second through Windows Media
  Foundation; no sound.

The file lands in My captures and on the clipboard, like a screenshot.

## After a capture: profiles

Every capture puts **three things on the same clipboard**: the image
(`PNG`/bitmap), the file itself, and its path as text. The app you
paste into picks the format it understands: Discord, Slack or Word get
the image, Explorer or Outlook get the file, a terminal or an editor
gets the path. The path's shape (plain, `@path`, Markdown, `file://`
URI or WSL `/mnt/c/...`) is set in Settings > After-capture profile.

Right click on the icon > Profile, or Settings > After-capture profile:

- **Clipboard** (default): image + file + path, as described above.
- **Annotate**: opens PixTray Studio first.

## My captures

Left click on the icon. Thumbnails grouped by day, search (name, app,
window title, folder), folders, rename, pin, delete (always asks), copy
one or many images or references, make a bundle, open the viewer
(double click). Ctrl / Shift select several; drag onto a folder to move.
Folders are real folders under `%LOCALAPPDATA%\PixTray\captures`.

Keyboard: arrows move between thumbnails, Space selects, Enter opens the
viewer, Shift+F10 opens the menu, Delete deletes (after asking). Every
control has a name for screen readers such as Narrator. Theme: Settings >
General > Theme (light, dark, or like Windows).

## PixTray Studio

The editor (Annotate in the gallery, the tray menu, or the Annotate
profile). Tools: select, pen, highlighter, rectangle, ellipse, line,
arrow, text and callouts, numbered steps with comments, blur, pixelate,
redact, crop. Layers, undo / redo, zoom. The status bar shows `x, y` in
image pixels: the same coordinates agents use with `annotate_capture`.
Blur, pixelate and redact are burnt into the exported image.

Right click on the tray icon > **Annotate the clipboard** opens what you
copied (an image, a file, a bundle).

## Bundles

A bundle is a folder with a `manifest.json`: one path to hand several
captures to an agent. Make one from a selection in My captures, from the
editor, or let an agent build it (`bundle_create`, `bundle_add`).

## AI agents

PixTray runs a local MCP server: `pixtray mcp` (stdio). Agents are **off
by default**.

1. Settings > Agents (MCP) > **Connect an agent**: copies the command or
   writes the client config (with a backup and a preview). Per-client
   pages: [docs/clients](clients/README.md).
2. Turn agents on (the switch in the window or the tray menu).

What an agent can do: list screens and windows, capture a screen, a
region, a window (even behind others) or one UI element, read your
captures and bundles, read text with OCR, wait for the screen to settle,
compare two captures, record a short GIF / video and read its key frames,
annotate a capture, bring a window to the front (you confirm), and
prepare a bug report for PixTray. Full list and arguments:
[MCP tool reference](reference/mcp-tools.md).

What it cannot do: click, type, move the mouse, run anything, touch your
clipboard, reach the network.

### Linux

The tray app is Windows-only. On a Linux machine with X11 and a window
manager (any desktop), `pixtray mcp` can list displays and windows and
capture a screen, a region or a window. On a Wayland session only windows
of X11 apps can be captured.
Build and the `config.toml` keys are in the [README](../README.md#linux-mcp-server-only).
`get_ui_elements`, `ocr`, `focus_window`, `restore_focus` and recording
return `UNSUPPORTED_ON_PLATFORM`. OCR and password-field masking cannot
run here: while those settings stay on, capture shares nothing.

### Agents in WSL, over SSH or in a container

- **WSL**: nothing to set up. `bundle_get` returns `wsl_path`, the same
  folder as `/mnt/c/...`, and the copied path can be a WSL path
  (Settings > After-capture profile).
- **SSH, a remote box, a container that cannot see your disk**: turn on
  Settings > Agents > **HTTP access**. An agent can then ask
  `bundle_get` with `share_link: true` and gets signed links such as
  `http://127.0.0.1:39120/b/<bundle>?t=<token>` for the manifest and
  every image. The images are masked exactly like the agent would see
  them in PixTray, and a link opens only that bundle, for one hour at
  most. **Revoke all links** (same card) kills every link at once.
- PixTray only listens on `127.0.0.1`. To reach it from the remote
  machine, open a reverse tunnel from this PC when you connect:

  ```sh
  ssh -R 39120:127.0.0.1:39120 you@remote-host
  ```

  On the remote host, `http://127.0.0.1:39120/b/...` now reaches
  PixTray through the tunnel; nothing is open to the network. Use your
  port if you changed it.
- WSL 2 does not share `127.0.0.1` with Windows by default: read the
  files through `/mnt/c`, or use `networkingMode=mirrored` in
  `.wslconfig` if the agent there must use the HTTP links.
- Cloud upload (S3, R2, Drive) is not built in.

## Command line and watch mode

`pixtray.exe` is also a command-line tool (add it to PATH from the
installer):

```powershell
# Capture a window without the overlay, wait until it stops changing,
# add it to the active bundle (made if needed), print JSON
pixtray capture --window "MyApp" --wait-stable --out-bundle current --json

# Bundles for scripts
pixtray bundle new --name "Login bug"
pixtray bundle add ./before.png
pixtray bundle path
pixtray bundle done

# Capture the app after every rebuild into a rotating bundle (last 20)
pixtray watch --window "MyApp" --on-file-change ./dist --debounce 800
pixtray watch --window "MyApp" --on-window-change
```

`--window` takes a title fragment or a program name (`msedge.exe`); a
rebuilt app with a new window is found again. Agents read the newest
capture of a watch with `get_watch_latest`, so the loop "edit the code >
rebuild > look" needs no script.

## Privacy and security

- Agents off by default; the first time a new agent connects, you are
  asked.
- Windows hidden from agents: password managers, Windows Security, the
  credential prompts, windows that exclude themselves from capture, and
  PixTray itself, plus your own list (Settings > Security). They are
  blacked out in screen captures and recordings.
- Automatic masking on what agents receive: keys and tokens, card
  numbers, IBANs, password fields, and text found by local OCR.
- Confirmations for bringing a window to the front, recording the
  screen and (optionally) full-screen captures; "Always" is remembered
  per agent. Settings > Agents > **Bypass all agent permission prompts**
  (`security.confirm.bypass_all`) auto-approves every prompt instead:
  the agent acts without asking, still logged and masked, and the deny
  lists still apply.
- A visible sign during agent captures (red dot in the tray icon, a
  toast), quotas, and an audit log of every call (Settings > Security).
- No telemetry. The only network call is the daily update check on
  GitHub (Settings > About to turn it off). Your captures never leave
  your PC unless you paste them somewhere.

Details: [threat model](security/threat-model.md).

## Updates and uninstall

PixTray checks GitHub once a day and offers new versions (Settings >
About > Check now). Downloads are checked against the release's SHA-256
list before anything is replaced. Installed copies update through the
installer; portable copies replace their exe.

Uninstall from Windows Settings > Apps > PixTray. Your captures, settings
and logs (`%LOCALAPPDATA%\PixTray`) stay unless you choose to delete them
when asked.

## FAQ

**Print Screen does nothing / opens the Snipping Tool.** Windows keeps
the key for the Snipping Tool: use the welcome's button (About > Show the
welcome again) or turn off Settings > Accessibility > Keyboard > "Use the
Print screen key to open screen capture". Another app (ShareX,
Greenshot, Lightshot...) can also hold it: change PixTray's shortcut or
the other app's.

**SmartScreen says the app is unrecognised.** The binary is not signed
yet. "More info" > "Run anyway". Check the file against `SHA256SUMS.txt`
from the release.

**The agent says `MCP_DISABLED`.** Agents are off: turn them on in the
PixTray window or the tray menu; no need to restart the agent.

**A window is black in captures.** It is hidden from agents (Settings >
Security), protected content (DRM video, password managers and other
apps that block screen capture), or a window that excludes itself from
capture. PixTray never works around a protection, but it never hands
over such an image silently either: the toast says "Heads up", agents
get `protected_content: true` with a warning that names the app, and
`pixtray capture` prints the warning on stderr (and in `--json`).

**Colours look washed out on my HDR screen.** They should not: on a
display with HDR on, PixTray captures the desktop in 16-bit float and
tone maps it to a normal (SDR) image. When nothing HDR is on screen,
windows keep their exact colours; when there is (videos, games), the
highlights are compressed instead of clipped. Saving the HDR image itself (16-bit PNG / JXR) is planned.

**Games in full screen.** PixTray only uses the public Windows capture
APIs: nothing is injected into games, so anti-cheat systems have nothing
to object to. Borderless and modern full-screen games (DirectX 11/12
flip model, with Windows "fullscreen optimisations") are normally
captured like any window or screen. A game in legacy exclusive full
screen may come out black: PixTray then flags the capture. Switch the
game to borderless window mode to capture it.

**OCR misses a language.** Windows OCR uses the languages installed in
Windows: Settings > Time & language > Language & region > add the
language with "Optical character recognition".

**Where are my files?** `%LOCALAPPDATA%\PixTray\captures` (folders you
create in My captures are real folders there).

**How do I report a bug?** In English, with the
[bug template](https://github.com/OhLasFar/pixtray/issues/new/choose). An
agent connected to PixTray can prepare it for you with `report_bug`; you
review it before it is filed.
