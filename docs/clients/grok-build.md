# Grok Build

```powershell
grok mcp add pixtray -- "C:\Program Files\PixTray\pixtray.exe" mcp
grok mcp doctor pixtray
```

Stored in `~/.grok/config.toml` (`pixtray connect grok --write`):

```toml
[mcp_servers.pixtray]
command = 'C:\Program Files\PixTray\pixtray.exe'
args = ["mcp"]
```

Server stderr log: `~/.grok/logs/mcp/pixtray.stderr.log`.
Docs: https://docs.x.ai/build/features/mcp-servers
