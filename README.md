<div align="center">

<img src="docs/images/logo.svg" width="88" alt="">

# PixTray

**English** · [Français](README.fr.md)

**Windows screenshots for humans and AI agents.**
Capture, annotate, organize, and let your agent (Claude Code, Codex, Cursor...) see your screen over MCP.
**It sees, it never touches**: no clicks, no keystrokes.

[![CI](https://github.com/OhLasFar/pixtray/actions/workflows/ci.yml/badge.svg)](https://github.com/OhLasFar/pixtray/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/OhLasFar/pixtray?include_prereleases&label=release&color=ff2d95)](https://github.com/OhLasFar/pixtray/releases)
[![Downloads](https://img.shields.io/github/downloads/OhLasFar/pixtray/total?color=ff2d95)](https://github.com/OhLasFar/pixtray/releases)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)
![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows)
![Linux MCP](https://img.shields.io/badge/Linux-MCP%20on%20X11-FCC624?logo=linux&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-1.93-000000?logo=rust)
![MCP](https://img.shields.io/badge/MCP-23%20tools-ff2d95)
![No telemetry](https://img.shields.io/badge/telemetry-none-34d399)

[Download](https://github.com/OhLasFar/pixtray/releases) ·
[Features](#features) ·
[AI agents](#ai-agents-mcp) ·
[Security](#security-and-privacy) ·
[Build](#build) ·
[User guide](docs/guide.md) ·
[MCP reference](docs/reference/mcp-tools.md)

<img src="docs/images/gallery.png" width="860" alt="The My captures gallery: thumbnails, folders, multi-select and quick actions">

</div>

## Why

Working with an AI agent means taking a screenshot, finding it again,
copying its path, explaining it. PixTray removes those steps:

- **`Print Screen`**: the image, the file **and** its path go to the clipboard. Paste into Discord and you get the image; paste into a terminal and you get the path (`C:\...\capture.png`). One shortcut, nothing to choose.
- **MCP**: your agent can list windows itself, capture the right one, read your annotations, and even annotate a capture to show you something.

## Features

<table>
<tr>
<td width="50%">

### My captures
Left click on the tray icon.

- Thumbnails grouped by day, search, sort
- Multi-select: Ctrl, Shift, rubber band, Ctrl+A
- Quick actions: copy the image, copy the agent reference, annotate, delete
- **Folders** (real folders), drag and drop, rename, pin
- **Bundles**: several captures, one path for the agent
- Full-screen viewer

</td>
<td width="50%">

### PixTray Studio
The editor: tool palette, options bar, **layers**, live preview (blur
shows while you drag), smooth zoom, handles. Pen (stylus pressure),
highlighter, shapes, curved arrows, text and bubbles, **numbered steps
with comments**, blur / pixelate / redact, crop, rotate, mirror. Live
`x, y` coordinates.

Saving keeps the work editable: reopen the annotated copy from the
gallery, even renamed or moved to a folder, and every shape comes back
as a layer. Only the shapes are stored (a small `.pixtray.json` next to
the original), never a second full image.

Right click on the tray icon > **Annotate the clipboard**: opens the
editor on a copied image, a file, a reference or a whole bundle.

</td>
</tr>
</table>

<div align="center">
<img src="docs/images/editor.png" width="860" alt="PixTray Studio with numbered steps, a blur and a callout">
</div>

## AI agents (MCP)

PixTray ships a local [MCP](https://modelcontextprotocol.io) server.
**It is off by default**: turn it on in the PixTray window (AI agents
switch) or from the tray menu.

```powershell
claude mcp add --scope user pixtray -- "C:\path\to\pixtray.exe" mcp
```

The **Agents** page has the command ready to copy for Claude Code, Codex,
Gemini CLI, VS Code and Grok Build, and can write the config for Claude
Desktop, Cursor, Codex, Gemini and Grok (with a backup and a preview
first). Per-client details: [docs/clients](docs/clients/README.md).

| Tool | What the agent does |
|---|---|
| `list_displays`, `list_windows` | See which screens and windows exist |
| `capture` | Capture a screen, a window, a region or one UI element (optional coordinate grid) |
| `get_ui_elements` | List a window's buttons, fields and panes (UI Automation) |
| `ocr` | Read the text on screen with positions, without an image |
| `wait_for_stable`, `diff_captures` | Wait until the screen settles; see what changed between two captures |
| `start_recording`, `stop_recording`, `extract_frames` | Record a short GIF / video (you confirm, you can stop it) and read its key frames |
| `focus_window`, `restore_focus` | Bring a window to the front, with your confirmation |
| `get_latest`, `get_capture` | Read your latest captures |
| `bundle_create`, `bundle_add`, `bundle_finalize`, `bundle_get`, `bundle_list` | Work with bundles |
| `get_annotations` | Read your numbered steps ("1 = this button, 2 = this message") |
| `annotate_capture` | **Annotate a capture** in the same coordinates as you |
| `get_watch_latest` | The newest capture of `pixtray watch` (your app after each rebuild) |
| `report_bug` | Prepare an English bug report for PixTray; you review it before it is filed |

Every tool, argument and example: [MCP tool reference](docs/reference/mcp-tools.md).

<table>
<tr>
<td width="50%"><img src="docs/images/agent-annotated.png" alt="A capture annotated by an agent with annotate_capture"></td>
<td width="50%">

The agent boxed the error, numbered the steps, added a callout and
**blurred the email**, in one `annotate_capture` call. The result is a
normal document: reopen it in the editor and change it.

No tool clicks, types or runs anything, and a test makes sure none ever
will. What agents can do besides looking: bring a window to the front
(after your OK), draw on PixTray's copy of a capture, build bundles and
record the screen (after your OK, with a visible frame).

</td>
</tr>
</table>

<div align="center">
<img src="docs/images/agents.png" width="860" alt="The Agents page: turn MCP on and connect Claude Code, Codex, Cursor...">
</div>

## Security and privacy

- **Sensitive windows are hidden from agents**: password managers,
  Windows Security, protected windows, PixTray itself, plus your own list
  (apps, titles, or a strict allowlist). The rule applies to live
  captures, your saved captures, bundles and shared links alike.
- **Automatic redaction** of everything an agent gets, images and the
  files it may open: API keys, tokens, credit cards (Luhn), IBANs,
  password fields, emails optionally. OCR runs locally (Windows OCR).
  It is best effort: OCR can miss text, so the hidden-window list is the
  real protection. If a check cannot run, nothing is shared.
- Confirmations (new client, bring to front, whole screen), per-client
  quotas, an **audit log** of every call, and `Ctrl+Alt+Shift+K` to cut
  agents off at once. `security.confirm.bypass_all` (Settings > Agents)
  auto-approves every prompt: agents act without asking, still logged
  and masked.
- **No telemetry.** PixTray itself sends nothing anywhere. The only
  network access is the GitHub update check, once a day, can be turned
  off, and sends nothing about you; updates are installed only if the
  PixTray release key signed them. What you let an agent see goes
  wherever that agent's app sends it (often its AI provider).

Threat model: [docs/security/threat-model.md](docs/security/threat-model.md) ·
Report a vulnerability: [SECURITY.md](SECURITY.md).

## Install

1. Download `pixtray-setup-v….exe` from the
   [releases](https://github.com/OhLasFar/pixtray/releases) and run it.
   No admin rights needed: it installs for your account only, with
   optional "Start with Windows" and "Add to PATH" (for `pixtray mcp`).
   Prefer no installer? Take `pixtray.exe` or the zip (portable).
2. The welcome walks you through the shortcuts, the profile and the
   agents; then the pink icon stays in the tray (under "^" if Windows
   hides it; drag it next to the clock).
3. Left click = your captures and the settings. Right click = the menu.

Uninstall from Windows Settings > Apps. Your captures and settings stay
unless you choose to delete them.

Windows 10 22H2 or 11, 64-bit. The interface is in English and French
and follows the Windows language (Settings > General to change it).
Updates install themselves afterwards (SHA-256 checked before the exe is
replaced). The binary is not signed yet: SmartScreen may ask "Run
anyway".

### Linux (MCP server only)

The tray, the gallery, Studio and the capture overlay are Windows-only.
On Linux, `pixtray mcp` lists X11 displays and windows and captures a
screen, a region or a window as PNG. It does not click or type.

**Needs** an X11 session (`DISPLAY` set) with a window manager, which any
desktop has. PixTray reads the window list to hide the windows you block;
on a bare X server with no window manager it refuses screen captures and
says so. On a Wayland session only windows of X11 (XWayland) apps can be
captured: screen and region captures are refused there, because PixTray
cannot see native Wayland windows and so could not hide them.

**Build.** Install Rust with [rustup](https://rustup.rs) (the distribution
`cargo` is too old; the pinned toolchain downloads itself), then the
headers (Debian/Ubuntu): `libxcb1-dev`, `libxrandr-dev`, `libdbus-1-dev`,
`libpipewire-0.3-dev`, `libwayland-dev`, `libegl-dev`, `libglib2.0-dev`,
`libgbm-dev`, `clang`, `pkg-config`.

```sh
cargo build --release -p pixtray-cli
install -m 755 target/release/pixtray ~/.local/bin/   # or anywhere on PATH
```

**Turn agents on.** They are off by default. OCR and password-field
masking cannot run on Linux, so while they stay on (the default), no
image is shared (`REDACTION_FAILED`). Settings live in
`${XDG_DATA_HOME:-~/.local/share}/PixTray/config.toml` (capital P and T).
Missing keys keep their safe defaults:

```sh
dir="${XDG_DATA_HOME:-$HOME/.local/share}/PixTray"
mkdir -p "$dir"
cat > "$dir/config.toml" << 'EOF'
version = 1

[mcp]
enabled = true

[security.redact]
ocr = false
password_fields = false
EOF
```

The file is read live: no restart. When PixTray saves a setting (an
"always" answer, for example), it rewrites the whole file with every
default and drops comments. If agents are still off, `pixtray mcp` prints
the path of the file it actually reads.

**Connect an agent.** `pixtray connect` lists the supported clients and
the command or file for each one, for example
`pixtray connect claude-code`. `pixtray connect --test` checks the setup.
`pixtray mcp` starts the background app by itself if it is not running;
it keeps running afterwards (stop it with `pkill -x pixtray`).

**Permission prompt.** The first call of a new agent asks you. With
`zenity` installed, a dialog offers "for this session", "always" or
"deny". Without it (or with no display), run `pixtray consent` in a
terminal to see the question, then `pixtray consent allow`, `always` or
`deny`. No answer in 45 seconds is a refusal. The prompt shows the
program asking (read from `/proc`), not only the name the agent gives.

`get_ui_elements`, `ocr`, `focus_window`, `restore_focus` and recording
answer `UNSUPPORTED_ON_PLATFORM`, like `capture` of a UI element. `extract_frames`
only reads GIF captures already in the history. Outside MCP, only
`pixtray capture --kind display --out FILE` works on Linux (your own
full-screen PNG, no agent rules apply). Data stays private to your
account (folder mode 0700). What works, and what does not:
[MCP tool reference](docs/reference/mcp-tools.md#linux).

<div align="center">
<img src="docs/images/profile.png" width="860" alt="Settings: after-capture profile Auto, Friends, Agent or Annotate">
</div>

## Build

```powershell
cargo build --release -p pixtray-cli     # target\release\pixtray.exe
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
```

On Linux the same checks apply (`cargo build --release -p pixtray-cli`
writes `target/release/pixtray`). CI runs them on Windows and on Linux.

Rust is pinned by `rust-toolchain.toml`. A release is published by
pushing a `v*` tag on a commit whose CI is green: GitHub Actions builds
and publishes the exe, the zip and `SHA256SUMS.txt`
([release.yml](.github/workflows/release.yml)).

| Crate | Role |
|---|---|
| `pixtray-cli` | The `pixtray` binary: tray, `ui`, `edit`, `capture`, `mcp`, `connect`... |
| `pixtray-app` | Tray, PixTray window (WebView2), Studio, agents, updates, i18n |
| `pixtray-capture` | Captures (Windows Graphics Capture, GDI fallback; X11 via xcap on Linux) and export |
| `pixtray-annotate` | Annotation model and rendering (tiny-skia, cosmic-text) |
| `pixtray-mcp` | MCP server ([rmcp](https://github.com/modelcontextprotocol/rust-sdk)), tool contract |
| `pixtray-security` | Window lists, redaction, OCR, audit, quotas |
| `pixtray-store` | History (SQLite + FTS5) and retention |
| `pixtray-bundle` | Bundle format (`manifest.json`) |
| `pixtray-ipc` | Local IPC: Windows named pipe, or a Unix socket mode 0600 |
| `pixtray-core` | Config and shared types |

Architecture: [docs/architecture.md](docs/architecture.md) ·
Interface: [docs/UI.md](docs/UI.md) · Contributing: [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[GPL-3.0-or-later](LICENSE). Dependencies keep their own licenses;
`cargo-deny` checks that none is incompatible ([deny.toml](deny.toml)).
