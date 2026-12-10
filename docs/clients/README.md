# Connecting an agent to PixTray

PixTray exposes a **stdio** MCP server: the client starts `pixtray.exe mcp`
on Windows, or `pixtray mcp` on Linux (X11). The Linux binary has no tray:
enable agents in `config.toml` and see the
[Linux section of the MCP reference](../reference/mcp-tools.md#linux).
The easiest way: tray > **Connect an agent…** (Settings > Agents), which
copies the command, writes the config (backup + diff shown first) and tests
the connection (`tools/list`). From the command line:

```powershell
pixtray connect                 # every command
pixtray connect codex --write   # writes ~/.codex/config.toml (with a backup)
pixtray connect --test          # starts pixtray mcp and lists the tools
```

Then **turn agents on** (tray > Allow agents, or Settings > Agents). While
it is OFF, every tool answers `MCP_DISABLED`; no need to restart the client
after turning it on.

| Client | Page | Method |
|---|---|---|
| Claude Code | [claude-code.md](claude-code.md) | command |
| Claude Desktop | [claude-desktop.md](claude-desktop.md) | JSON file |
| Codex CLI | [codex.md](codex.md) | command or TOML |
| Cursor | [cursor.md](cursor.md) | JSON file |
| Gemini CLI | [gemini.md](gemini.md) | command or JSON |
| VS Code | [vscode.md](vscode.md) | command |
| Grok Build | [grok-build.md](grok-build.md) | command or TOML |

Formats checked against each client's official docs on 2026-11-22. If a
client changes its format, follow the "docs" link on its page.

## Manual test scenarios (M12)

1. "Capture the VS Code window" > `list_windows` then `capture` (window).
2. "Read my last bundle" > `bundle_list` / `bundle_get` (a single call).
3. "Bring Chrome to the front then capture it" > PixTray confirmation,
   `focus_window`, `capture`, `restore_focus`.
4. An open KeePass window never shows up (neither in the list nor in a
   capture).
5. "Record what happens when I click Save" > `start_recording` (PixTray
   confirmation, pink frame), `stop_recording`, `extract_frames` (scene):
   a few frames, one per screen state.
6. A PixTray tool fails > the agent offers `report_bug`, shows the English
   report and files it only with the user's OK.
