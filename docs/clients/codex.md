# Codex CLI

```powershell
codex mcp add pixtray -- "C:\Program Files\PixTray\pixtray.exe" mcp
```

Ou `~/.codex/config.toml` (`pixtray connect codex --write`) :

```toml
[mcp_servers.pixtray]
command = 'C:\Program Files\PixTray\pixtray.exe'
args = ["mcp"]
```

Doc : https://github.com/openai/codex/blob/main/docs/config.md
