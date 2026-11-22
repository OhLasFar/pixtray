# PixTray

Windows-first screenshot app in Rust with a built-in MCP server for AI agents.

Capture, annotate, and bundle screenshots so CLI agents (Claude Code, Codex,
Cursor CLI, Grok Build, Gemini CLI) can *see* your screen through MCP tools,
without ever clicking or typing. The MCP server is **disabled by default** and
everything stays local: no network calls, no telemetry.

## Status

Early development (Phase 0: foundations). Windows 10 22H2+ / Windows 11 only;
macOS and Linux are planned for v2.

## Workspace layout

| Crate | Role |
|---|---|
| `pixtray-core` | Shared types, errors, config model |
| `pixtray-capture` | `CaptureBackend` trait + platform backends (WGC, DXGI/GDI) |
| `pixtray-annotate` | Annotation document model + tiny-skia rendering |
| `pixtray-bundle` | Multi-capture bundle format (`manifest.json`) |
| `pixtray-mcp` | MCP server (rmcp), off by default |
| `pixtray-ipc` | Local IPC between app, CLI and MCP helper |
| `pixtray-media` | GIF / video pipeline (Media Foundation) |
| `pixtray-security` | Allow/deny lists, audit log, redaction policy |
| `pixtray-app` | Tray app + GUI shell |
| `pixtray-cli` | Single `pixtray` binary: `mcp`, `capture`, `bundle`, `watch` |

## Dev

### Prerequisites

- Rust, pinned by `rust-toolchain.toml` (rustup installs it automatically).
- Windows 10 22H2+ or Windows 11.

### Build, test, lint

```powershell
cargo build --workspace
cargo nextest run --workspace    # or: cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo deny check                 # licenses + advisories (cargo install cargo-deny)
```

### Run

```powershell
cargo run -p pixtray-cli --            # tray app (stub until the GUI spike lands)
cargo run -p pixtray-cli -- --help     # CLI subcommands
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[GPL-3.0-or-later](LICENSE). Dependencies keep their own permissive
licenses; `cargo-deny` rejects *dependency* copyleft (GPL/AGPL) so no
third-party copyleft code gets linked in - see `deny.toml`.
