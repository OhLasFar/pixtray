# Changelog

Every release of PixTray. Built from the commit history with
[git-cliff](https://git-cliff.org) (`cliff.toml`); the release notes in
`docs/release-notes/` tell the same story for people.

## 0.6.0 (2026-12-26)

### Other

- Point server.json at v0.5.2
- Add security.confirm.bypass_all to auto-approve every consent prompt (#69)
- Settings UI and docs for security.confirm.bypass_all (#70)

## 0.5.2 (2026-12-21)

### Build and release

- V0.5.2

### Other

- Magnify small regions before OCR (issue #67) (#68)

## 0.5.1 (2026-12-20)

### Build and release

- V0.5.1

### Other

- Surface the PrtScn warning and the Win+Shift+S remap guide (issue #63)
- Merge pull request #66 from OhLasFar/fix/win-shift-s

## 0.5.0 (2026-12-20)

### Build and release

- V0.5.0

### Other

- Add-ons page: live PixPilot control (U7)
- Merge pull request #65 from OhLasFar/task/u7-pixpilot-settings

## 0.4.0 (2026-12-20)

### Features

- **ui**: Add-ons page installs companions (PixPilot) from GitHub

### Fixes

- **ui**: No lingering focus ring on the current nav entry

### Documentation

- **launch**: Registry entry for 0.3.0

### Build and release

- V0.4.0

### Other

- Merge pull request #62 from OhLasFar/task/nav-focus-ring
- Merge pull request #64 from OhLasFar/feat/addons-tab

## 0.3.0 (2026-12-18)

### Features

- **capture**: One shortcut puts image, file and path on the clipboard

### Fixes

- **deps**: Bump owned_ttf_parser off a yanked release
- **ci**: Give install-action an unzip on windows runners

### Documentation

- **launch**: Registry entry for 0.2.2

### Build and release

- V0.3.0

### Other

- Merge pull request #60 from OhLasFar/task/unified-clipboard
- Merge pull request #61 from OhLasFar/task/release-unzip-fix

## 0.2.2 (2026-12-10)

### Fixes

- **mcp**: Reconnect after the app restarts; errors fit every client
- **bundle**: A lock file being deleted means busy, not an error
- **overlay**: Window and Screen modes take the click again

### Documentation

- **launch**: Registry entry for 0.2.1

### Build and release

- V0.2.2

## 0.2.1 (2026-12-10)

### Features

- **site**: Fill the version and download links from the latest release

### Fixes

- **gallery**: Show captures taken elsewhere without reopening the window
- **annotate**: A saved annotation stays editable from its copy
- **report**: Mask the home folder on Linux and macOS too

### Documentation

- **launch**: Registry entry for 0.2.0

### Build and release

- **pages**: Let the deploy job read this run's artifacts
- V0.2.1

## 0.2.0 (2026-12-10)

### Features

- **site**: Publish the landing page on GitHub Pages
- Run pixtray mcp on Linux over X11

### Fixes

- Windows clippy and Xvfb capture tests
- **linux**: Mask blocked windows stacked above others; fail closed on Wayland
- **linux**: Private data folder; talk only to a socket of the same user
- **security**: Allow rules match process names exactly
- **linux**: Clear consent, messages and audit identity for Linux users
- **overlay**: Hide the overlay the moment a selection is made

### Documentation

- **launch**: Registry entry for 0.1.4
- **linux**: Setup, config path, window manager and Wayland limits

### Build and release

- Pin Linux jobs to Ubuntu 24.04
- **release**: No persisted token in the Linux job; publish a checksum
- V0.2.0

## 0.1.4 (2026-12-09)

### Fixes

- **overlay**: Dim the screen from the first frame, not black (#35)
- **mcp**: A pending permission prompt no longer blocks other calls (#36)
- **bundles**: Accept watch bundle ids like watch-myapp-exe (#37)
- **validation**: Refuse unknown target fields and unknown ui pages (#38)

### Documentation

- **launch**: Registry entry for 0.1.3

### Build and release

- Serde 1.0.230 (1.0.229 was yanked)
- V0.1.4

### Maintenance

- **security**: Build fake key fixtures with concat! so secret scanners skip them
- **agent**: Split agent.rs by tool family (#18)
- **agent**: Typed arguments for focus and recording tools; catalogue test (#18)

## 0.1.3 (2026-12-08)

### Features

- **ui**: Uniform gallery cards, list view, storage usage bar
- **recording**: Recording settings and microphone sound
- **tray**: Menu with icons and the user's shortcuts

### Fixes

- **overlay**: No window flash, crosshair cursor, icon bar

### Build and release

- V0.1.3
- The icon set is Windows-only like tiny-skia

## 0.1.2 (2026-12-08)

### Features

- **release**: Signed updates, hardened CI, tested MSRV, weekly fuzzing
- **agents**: Clear permission prompts, readable permanent permissions
- **agents**: Permission prompt in PixTray's own style

### Fixes

- **mcp**: Agent-reported protocol bugs, bug reports name the agent and model
- **security**: One access checkpoint for everything agents read
- Robustness findings of the 0.1.1 audit

### Documentation

- Guarantees that match the code; clippy fixes for the new MSRV

### Build and release

- Rustfmt, and fuzz on the gnu target
- V0.1.2

## 0.1.1 (2026-12-08)

### Fixes

- **capture**: Black screen captures on Windows 11 23H2
- **capture**: Window titles outside Latin-1 no longer fail the export
- **hotkeys**: Apply shortcut changes live and report conflicts
- **cli**: Capture --window honours the export flags, says when minimized
- **mcp**: Stop an agent's recording when its session ends; tighter input checks
- **gallery**: MP4 recordings get a thumbnail
- **connect**: Translated output, VS Code written as a file

### Documentation

- **launch**: V0.1.0 published, registry .mcpb sha256
- **launch**: PixTray 0.1.0 published to the MCP registry

### Build and release

- V0.1.1

## 0.1.0 (2026-12-08)

### Features

- **mcp**: Ocr tool with positions (M6)
- **mcp**: Wait_for_stable and diff_captures (M5)
- **mcp**: Capture a single UI element (C6)
- **mcp**: Optional MCP over local HTTP (M9)
- **mcp**: Resources, subscription and prompts (M8)
- **cli**: Scriptable window captures and watch mode (M13)
- **gallery**: Search the text inside captures (U3)
- Contact sheets (B4)
- **editor**: Spotlight and magnifier (A8)
- **overlay**: Pin to screen, colour picker, ruler (C10)
- **capture**: Flag protected and blank frames, tone map HDR (C8)
- **mcp**: Signed bundle links for agents over SSH or remote (B5)
- **ui**: Light theme, keyboard and screen reader support, full translation (U4)
- **site**: Static landing page, not published yet (L2)

### Fixes

- **agent**: UI element cache is Windows-only (macOS/Linux builds)
- **mcp**: Name stateless clients, cap OCR word boxes, ship an .mcpb bundle
- **capture**: Detect HDR displays, window DPI scale, distinct button names
- **studio**: Stylus eraser end erases, tool buttons named for Narrator
- **deps**: Serde_json 1.0.157 (RUSTSEC-2026-0649, -0650), document unmaintained transitive crates

### Documentation

- User guide, generated MCP reference, llms.txt (L1)
- **launch**: Launch plan and drafts, nothing posted (L3)
- Manual checks before v0.1.0 (clients, ssh -R, DPI, HDR, full screen, Narrator, stylus)
- English screenshots for the README and the landing page

### Build and release

- **release**: Draft releases with changelog, SBOM and third-party licenses (P5)
- **release**: Let cargo-about fetch the crates of other targets
- V0.1.0 notes and version
- V0.1.0 changelog
- V0.1.0 changelog (dependency fix)

### Maintenance

- Cargo fmt

## 0.1.0-beta.3 (2026-12-05)

### Features

- **ui**: First-launch welcome (U2)
- **packaging**: Per-user Windows installer (P1)
- **mcp**: Agent recordings and key frames (M10, V5)

### Fixes

- **update**: Installer update path is Windows-only (macOS/Linux builds)

### Documentation

- Threat model rows in order

### Build and release

- V0.1.0-beta.3 (installer, welcome, agent recordings)
- **release**: Fix the installer step path (escape sequences broke the YAML)

## 0.1.0-beta.2 (2026-12-04)

### Features

- Bootstrap Cargo workspace, CI and project docs (F1)
- GUI spike Tauri 2 vs native egui + ADR-001 (F3)
- Process architecture - tray app, mcp stdio helper, IPC ping (F2)
- Secure local IPC - SID-scoped pipe DACL, peer audit, streaming (F4)
- **capture**: CaptureBackend trait + display/window enumeration (C1)
- **capture**: Dedicated Windows backend WGC + DXGI + GDI fallbacks (C2)
- **capture**: Window capture with Win32 enum + DWM bounds (C4)
- **capture**: C3 selection overlay + C5 region/desktop compositing and delay
- **capture**: C9 export pipeline (formats, naming, metadata, output)
- **app**: H5 tray icon, menu and Windows notifications
- **app**: H1-H4 global hotkeys + clipboard handoff
- H3/H4 fin + bundles B1/B2 (CF_HDROP, formats agent, sessions)
- H2 profils post-capture nommés (Amis / Agent / Annoter)
- A1-A7 coeur de l'editeur d'annotation (modele vectoriel, undo/redo, rendu tiny-skia)
- A2/A4/A7/A9/A10 fenetre d'editeur d'annotation + profil Annoter
- S1-S5 socle securite (modele de menace, denylist, masquage, audit, quotas)
- M1-M4, M7, M12 serveur MCP rmcp + S4 runtime (kill switch, badge, confirmations)
- M11 connecter un agent, U1 Settings (egui), U5 perf, P4 matrice QA
- U2 fenêtre PixTray (galerie + réglages WebView2), profil Auto, annotate_capture
- Éditeur fluide, annoter le presse-papiers, bundles annotables, mises à jour GitHub
- PixTray Studio, l'éditeur passe en WebView2 (aperçu en direct, calques)
- **i18n**: English source strings in Rust, French table
- New logo, English-first README
- **i18n**: PixTray window and Studio in English and French
- GIF and video recording from the capture overlay
- **mcp**: Report_bug tool; English-only contribution rules

### Fixes

- **ci**: Image png-only features, GPL/NCSA allowlist, xcap linux sysdeps
- Rendre hotkeys/profiles cross-plateforme (CI unix)
- Cfg par item dans hotkeys (deps arboard/global-hotkey Windows)
- Impr écran ne faisait rien (overlay impossible dans le process du tray)
- No console window, smooth capture overlay

### Documentation

- Agent workflow rules (AGENTS.md)
- Asana skill paths in AGENTS.md (Claude Code compat)
- README complet (badges, captures d'écran de démo), finitions galerie
- **agents**: Dépôt public, archive privée, procédure de release
- Every Markdown file and code comment in English

### Build and release

- Let rustup resolve the pinned toolchain from rust-toolchain.toml
- Allow 0BSD license (doctest-file, recvmsg via interprocess)
- Add libgbm-dev for xcap DRM backend on Ubuntu
- **release**: Ship only commits whose CI is green instead of re-running tests
- V0.1.0-beta.2 (GIF and video, report_bug)

### Maintenance

- Initial commit
- Bump rusqlite to 0.41 (RUSTSEC-2026-0459, bundled SQLite 3.54.1)
- Relicense to GPL-3.0-or-later (align with ZoneLock, allows direct code sharing)
- Cargo fmt on c4 test additions
- Reintegrer main (AGENTS.md) dans la pile F2-H2
- Squash d'historique annule en une etape
- Clippy pedantic sur le test E2E MCP
- Version 0.1.0-beta.1 + workflow de release Windows sur tag

### Other

- Data model and storage (pixtray-store)
- Config, logging, crash handler, zero telemetry
- Bump time to 0.3.55 (RUSTSEC-2026-0009 DoS via stack exhaustion)
- ZoneLock audit - reusable Windows pieces + decision
- Merge pull request #18 from OhLasFar/task/h2-profiles
- Merge pull request #1 from OhLasFar/task/f1-repo-workspace-ci
- Merge pull request #6 from OhLasFar/chore/agents-md
- Merge pull request #19 from OhLasFar/chore/restore-main
- Merge pull request #20 from OhLasFar/task/a1-a7-annotate-core
- Merge pull request #21 from OhLasFar/task/s1-s5-security
- Merge pull request #22 from OhLasFar/task/m1-m12-mcp
- Merge pull request #23 from OhLasFar/task/m11-u1-settings
- Merge pull request #24 from OhLasFar/task/u2-ui-gallery


