# Codex CLI

```powershell
codex mcp add pixtray -- "C:\Program Files\PixTray\pixtray.exe" mcp
```

Or `~/.codex/config.toml` (`pixtray connect codex --write`):

```toml
[mcp_servers.pixtray]
command = 'C:\Program Files\PixTray\pixtray.exe'
args = ["mcp"]
```

Docs: https://github.com/openai/codex/blob/main/docs/config.md
