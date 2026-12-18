# PixTray - agent rules (permanent)

Desktop screenshot app in Rust with an MCP server for AI agents. Windows
first, macOS/Linux later. This file is the workflow memory: read it at the
start of every session and after every context compaction.

## Language

**English only** for everything in the repository: code, comments, commit
messages, issues, pull requests, release notes and every Markdown file.
Contributions in another language are refused. The only French content is
the app's French interface (translation tables) and `README.fr.md`.

## Source of truth

The Asana project "PixTray (capture d'écran Rust + MCP agents)":
https://app.asana.com/1/1217507734109571/project/1220772180102784

- Every Asana task holds the goal, crates, edge cases, acceptance
  criteria, tests and dependencies. **The Asana task wins over any
  assumption.** Re-read the description before implementing, never work
  from memory.
- Work order = Asana dependency order. Never start a task whose
  dependencies are not delivered.

## Per-task cycle (always, in order)

1. **Re-read** the Asana task description and recent comments.
2. **Asana: move the task to "In progress"** before coding.
3. **Branch** `task/<id>-<slug>` from `main`.
4. Implement + tests. `cargo fmt --all`,
   `cargo clippy --workspace --all-targets` (pedantic, zero warnings),
   `cargo test --workspace`. Windows end-to-end checks when testable.
5. **Commit as LasFar**:
   `git -c user.name="LasFar" -c user.email="104170187+OhLasFar@users.noreply.github.com" commit`
   Never as Devin.
6. **Push + PR**: title `<id>: <name>`, body = Asana task link + criteria +
   test plan.
7. Watch CI until green. If red: fix, commit, push.
8. **Asana: comment the result** (what shipped + PR link), **complete the
   task**, move it to **"Review"**.
9. **Merge only when LasFar asks for it.** Then move to the next task.
10. **Report**: finished tasks + PR links, blockers + why, decisions,
    next task. Then loop back to step 1.

## If Asana is disconnected

`invalid_client` / MCP failure: follow the `asana-mcp` skill (manual token
refresh in the Devin OAuth store). Do not rewrite
`%APPDATA%\devin\mcp_config.json`. Never print a token. If the connection
stays dead: keep coding (git is the technical truth), catch up on Asana
updates once reconnected, and say so in the report.

Asana skills every agent reads (Devin, Claude Code, Cursor, Grok):

- `C:\Users\LasFar\Documents\_Dev\_DispatternProjects\skills\asana\SKILL.md`
  : workflow (columns, comments, completion).
- `C:\Users\LasFar\Documents\_Dev\_DispatternProjects\_DispatternProjects\DispatternV2\.devin\skills\asana-mcp\SKILL.md`
  : repairing the MCP connection (`invalid_client`, manual refresh).
- Claude Code: configure the `asana` server at user scope with the same
  OAuth client as Devin (command in the `asana` skill), then `/mcp` >
  asana > Authenticate.

## Non-negotiable technical rules

- Stack: `rmcp` (MCP SDK), `xcap` + `windows-capture` (WGC), `tiny-skia`,
  `global-hotkey`, `arboard`, `gif`, Media Foundation (video), Windows OCR,
  bundled `rusqlite` + FTS5. GUI: the PixTray window (gallery + settings)
  is **WebView2** (`pixtray ui`, `web/app.html`, ZoneLock style in electric
  pink, `docs/UI.md`, ADR-001 amendments) on the shared host `webhost.rs`;
  the editor is PixTray Studio in WebView2 (`studio.rs`, export always
  through `pixtray-annotate`); fallbacks without WebView2: egui/eframe 0.35
  (settings), winit + tiny-skia editor; capture overlay and recording UI in
  winit + tiny-skia (+ softbuffer).
- Interface strings: English source in Rust (`i18n.rs`), French table;
  the web pages translate through `web/i18n.js`.
- No gifski in the binary (AGPL), no bundled ffmpeg.
- **MCP off by default.** Stdio + optional local HTTP on 127.0.0.1 with a
  token. The MCP sees the screen and brings windows to the front; it
  **never clicks and never types**. `report_bug` only prepares a report;
  the agent files it with the user's OK.
- Security: window allow/deny lists, visible indicator during captures,
  confirmation before focus, audit log, automatic masking of sensitive
  areas, **no network by default** except the GitHub update check
  (`update.rs`: api.github.com / github.com only, once a day, can be
  turned off, no user data, SHA-256 verified).
- Bundle = folder + `manifest.json`, one path / one MCP resource.
- One global capture shortcut: the clipboard carries every format at
  once (`PNG` + `CF_DIB` image, `CF_HDROP` file, `CF_UNICODETEXT` path);
  the app pasted into picks what it supports. Bundle routing stays
  automatic when a session runs.
- `stdout` is reserved for the MCP protocol; diagnostics go to `stderr` /
  `tracing`.
- No `unwrap()` outside tests; clippy pedantic with zero warnings;
  `unsafe_code = deny` (opt-in OS islands with `#[allow(unsafe_code)]` and
  SAFETY comments).
- No secret in the repo or in commits.
- No em dash in code or copy.

## Project state

- Repo: https://github.com/OhLasFar/pixtray (**public** since 2026-12-04,
  single `main` branch). The previous repo with PRs #1-#24 is
  `OhLasFar/pixtray-archive` (private, never push there).
- Releases: tag `vX.Y.Z[-beta.N]` = the `Cargo.toml` version, pushed on a
  commit whose CI is green; `.github/workflows/release.yml` runs
  cargo-deny, builds, signs if the certificate secrets exist, and opens a
  DRAFT release (installer, exe, zip, THIRD_PARTY_LICENSES.html, CycloneDX
  SBOM, `SHA256SUMS.txt` read by the auto-update, notes = release notes +
  git-cliff log). LasFar publishes it. Steps: `docs/RELEASING.md` (P5).
- MCP: `pixtray mcp` (rmcp 3.11), 23 tools in `pixtray-mcp/src/tools.rs` (stdio, or local HTTP with a token: `pixtray-mcp/src/http.rs`, M9),
  execution + policy in `pixtray-app/src/agent.rs`.
- Shipped since the MVP: gallery (`gallery.rs`), PixTray Studio,
  clickable toasts, annotate the clipboard, annotatable bundles,
  GitHub auto-update, GIF / MP4 recording from the overlay bar
  (`pixtray-media`, `recorder.rs`), English / French interface,
  `report_bug`, first-launch welcome (U2), per-user installer
  (`packaging/windows/pixtray.iss`, P1), agent recordings with key frames
  (`start_recording` / `stop_recording` / `extract_frames`, M10), `ocr` (M6), `wait_for_stable` / `diff_captures` (M5), `get_ui_elements` + element captures (C6), resources / prompts (M8), `pixtray watch` + `get_watch_latest` (M13), pin / colour picker / ruler (C10), hard cases (C8: `protected_content` + warnings on protected or blank frames, HDR tone mapping in `pixtray-capture/src/hard.rs`), signed bundle links for SSH / remote agents (B5: `bundle_get share_link`, `/b/<id>?t=` in `pixtray-mcp/src/http.rs` + `links.rs`, served masked by `agent.rs link_read`), light / dark / system theme + keyboard and Narrator support + translation coverage tests (U4, `docs/UI.md`).
- Still open: E3 (name, trademarks, domains: LasFar's decision). Manual
  checks done on 2026-12-05 (`docs/MANUAL_CHECKS.md`); left: a real
  stylus, a real game, two monitors, Narrator by ear.

## Quick checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
cargo test --workspace
gh pr checks <N>
```

End to end: `pixtray.exe` (app + store); `pixtray mcp` serves MCP on stdio
(tools answer `MCP_DISABLED` while `mcp.enabled = false`); isolated
instance for tests: `PIXTRAY_DATA_DIR=<absolute folder>` +
`PIXTRAY_INSTANCE=<alnum>` (see `crates/pixtray-cli/tests/mcp_e2e.rs`).
