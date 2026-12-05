# Test strategy and QA matrix (P4)

## Automated tests (Windows CI, on every PR)

| Level | Where | Content |
|---|---|---|
| Unit | every crate | annotation model, undo / redo, transforms, window policy, 30 secrets + false positives, quotas, path sandbox, audit, config, update versions and checksums |
| Golden | `pixtray-annotate/tests/golden.rs` | shapes + effects rendering, transformed scene, preview == export, mask with no original pixel |
| Adversarial OCR | `pixtray-security/tests/ocr_redaction.rs` | drawn secrets > local OCR > mask > nothing readable left (skipped without an OCR pack) |
| IPC integration | `pixtray-ipc/tests/ipc.rs` | DACL, framing, streaming, peers |
| MCP end to end | `pixtray-cli/tests/mcp_e2e.rs` | real `pixtray mcp` on stdio against an isolated instance; real capture when the runner has a desktop |
| MCP contract | `pixtray-mcp/tests/schema_snapshot.rs` | snapshot of the tool schemas |
| Recording | `pixtray-media` tests | a real short GIF and MP4 recorded and decoded |
| Licences / network | cargo-deny | allowed licences, no HTTP / TLS client |

## Manual matrix (fill in at each milestone)

Legend: OK, KO (issue link), - not tested.

| Environment | Region capture | Background window | Multi-screen composite | Editor | MCP capture | Deny list |
|---|---|---|---|---|---|---|
| Win11 24H2+, 2×1920×1080 100 % (LasFar's machine) | OK | OK | OK (3840×2160) | OK (auto) | OK | OK (tests) |
| Win11, DPI 125 % | - | - | - | - | - | - |
| Win11, DPI 150 % | - | - | - | - | - | - |
| Win11, DPI 200 % | - | - | - | - | - | - |
| Win10 22H2 | - | - | - | - | - | - |
| 3 screens, 1 portrait and 1 on the left (negative coordinates) | - | - | - | - | - | - |
| HDR screen | - | - | - | - | - | - |
| NVIDIA / AMD / Intel GPU | -/-/- | | | | | |

Applications: Chrome, VS Code, Explorer, Settings, Discord, Steam, CS2
windowed and exclusive full screen (C8 v1), Netflix (DRM, protected
content expected black).

## Manual release checklist

- [ ] First launch: MCP OFF, no network request except the update check (outbound firewall)
- [ ] Print Screen > image pasted in Discord; Ctrl+Print Screen > file pasted in Explorer + path pasted in a terminal
- [ ] Overlay bar: GIF and Video record, Stop / Esc ends, file in My captures and on the clipboard
- [ ] Annotate profile: editor opens, arrow + commented step, Ctrl+Enter > bundle + reference
- [ ] Bundle of 5 captures given to an agent in a single paste
- [ ] Agents: Claude Code, Codex, Grok Build, Cursor (scenarios in `docs/clients/README.md`)
- [ ] Agent recording: confirmation, pink frame + Stop visible, Stop ends it, hidden window black in the file, `extract_frames` gives one frame per screen state
- [ ] Installer: install without admin, Start with Windows / PATH options, update from the About page, uninstall keeps data unless asked
- [ ] `report_bug`: consent dialog, secrets masked, nothing sent by PixTray
- [ ] KeePass open: missing from `list_windows`, blacked out in a full-screen capture
- [ ] Kill switch Ctrl+Alt+Shift+K: the next call answers `MCP_DISABLED`
- [ ] Stylus (pressure) and stroke latency at 144 Hz in the editor
