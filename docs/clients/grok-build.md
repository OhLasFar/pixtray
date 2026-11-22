# Grok Build

```powershell
grok mcp add pixtray -- "C:\Program Files\PixTray\pixtray.exe" mcp
grok mcp doctor pixtray
```

Stocké dans `~/.grok/config.toml` (`pixtray connect grok --write`) :

```toml
[mcp_servers.pixtray]
command = 'C:\Program Files\PixTray\pixtray.exe'
args = ["mcp"]
```

Logs stderr du serveur : `~/.grok/logs/mcp/pixtray.stderr.log`.
Doc : https://docs.x.ai/build/features/mcp-servers
