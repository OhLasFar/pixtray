# VS Code (Copilot Chat, agent mode)

PixTray writes the entry into your VS Code user `mcp.json`
(`%APPDATA%\Code\User\mcp.json`), keeping your other servers and a backup
of the file:

```powershell
pixtray connect vscode --write
```

Or Settings > Agents > VS Code > Write config. By hand, the entry is:

```json
{
  "servers": {
    "pixtray": {
      "type": "stdio",
      "command": "C:\\Users\\<you>\\AppData\\Local\\Programs\\PixTray\\pixtray.exe",
      "args": ["mcp"]
    }
  }
}
```

Docs: https://code.visualstudio.com/docs/copilot/chat/mcp-servers
