# Claude Code

```powershell
claude mcp add --scope user pixtray -- "C:\Program Files\PixTray\pixtray.exe" mcp
claude mcp list
```

Docs: https://docs.claude.com/en/docs/claude-code/mcp

## Over HTTP (optional)

For an agent in WSL or a container, or a client that prefers a URL:
Settings > Agents (MCP) > **HTTP access** > turn it on, then **Copy the
command** (it contains the secret token; it is never shown on screen):

```powershell
claude mcp add --transport http pixtray http://127.0.0.1:39120/mcp --header "Authorization: Bearer <token>"
```

The server listens on 127.0.0.1 only. Requests without the token get 401,
a foreign `Origin` or `Host` gets 403, bursts past 60 requests per second
get 429. **New token** invalidates the old one.
