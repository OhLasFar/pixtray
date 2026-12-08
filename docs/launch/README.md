# Launch plan (L3)

Drafts only. **Nothing here is posted without LasFar's go**, and LasFar
posts it himself. Order matters: each step links to the previous one.

## Before launch day

- [x] v0.1.0 published (draft release from the tag, P5, read and
      published by LasFar).
- [ ] Landing online with the 20 s demo (L2, `site/README.md`), domain
      chosen (E3).
- [x] Screenshots in English (README, landing; French ones in
      `docs/images/fr`).
- [ ] Competition re-scan the same week (see below), comparison table
      re-checked.
- [x] `.mcpb` bundle for the registry: built by the release workflow
      (`scripts/mcpb.ps1`, validated with `@anthropic-ai/mcpb`).
- [x] Manual checks (`docs/MANUAL_CHECKS.md`). Left: a real stylus,
      a real game, two monitors, Narrator by ear.

## Day 1: GitHub + MCP directories

### GitHub release (v0.1.0)

Title: `PixTray 0.1.0`. Body: `docs/release-notes/v0.1.0.md` (to write
from the beta notes) + the git-cliff log the workflow adds. Key points:
two shortcuts, Studio, gallery, GIF/MP4, MCP server (23 tools, read-only,
off by default), privacy, installer + portable, SBOM and checksums.

### MCP registry (registry.modelcontextprotocol.io)

`server.json` in this folder. Steps:

1. `pixtray-mcp-v0.1.0-windows-x64.mcpb` is already in the release
   (manifest 0.3, `server.type = "binary"`, `server/pixtray.exe mcp`).
   The registry requires "mcp" in the URL, which the file name has.
2. Fill `fileSha256` from `SHA256SUMS.txt`.
3. `mcp-publisher login github` (as OhLasFar, namespace
   `io.github.OhLasFar`, case-sensitive), then `mcp-publisher publish`.
   The description is limited to 100 characters.
   Done for 0.1.0 on 2026-12-08: `io.github.OhLasFar/pixtray` is active.

### Glama, Smithery

- Glama lists GitHub MCP servers on its own; claim the entry, check the
  tool list, add the screenshot.
- Smithery: local (stdio) server, Windows only; submit the repo, say it
  needs the PixTray app running (the MCP relays to it).

### awesome-mcp-servers (PR)

Section: "Screen / desktop" (or the closest). Line:

```
- [OhLasFar/pixtray](https://github.com/OhLasFar/pixtray) 🦀 🏠 🪟 - Windows screenshots for agents: windows, regions, UI elements, OCR, wait/diff, bundles, annotations. Read-only (never clicks or types), local, off by default.
```

## Day 2: Show HN

Title: `Show HN: PixTray, Windows screenshots your AI agent can see (local MCP, read-only)`

> I use Claude Code and Codex all day on Windows, and the loop
> "screenshot, find the file, copy the path, explain what's on it" got
> old. PixTray is a tray app in Rust: Print Screen copies the image for
> people, Ctrl+Print Screen copies the file and its path for an agent.
>
> It also ships a local MCP server (off by default) so the agent can
> look by itself: list windows, capture one, read the text on screen
> with positions, wait until a page settles, diff two captures, read
> the numbered steps you drew, or annotate a capture back to show you
> something.
>
> The rule I built around: it sees, it never touches. No tool clicks,
> types or runs anything (a test enforces it). Password managers and
> your deny list are never shown to agents, and secrets are masked in
> the copy they get. No account, no telemetry; the only network call is
> the GitHub update check.
>
> GPL-3.0, Windows 10/11 for now. I'd love feedback on the MCP tool
> design and on what is missing for your agent workflow.

## Day 2-3: Reddit

**r/ClaudeAI**: "I built a read-only screen MCP for Claude Code on
Windows". Body: the problem, the two shortcuts, the `claude mcp add`
line, a GIF of the agent annotating a capture, the safety rules.

**r/LocalLLaMA**: angle "works with any MCP client, fully local". Body:
no cloud, no account, stdio or 127.0.0.1 HTTP with a token, OCR on the
device (Windows OCR), image masking before the model sees it.

**r/rust**: angle "a Windows desktop app in Rust". Body: WGC + DXGI
capture with HDR tone mapping, WebView2 UI on a small host, tiny-skia
annotations, rmcp, `unsafe` kept to OS islands, clippy pedantic, an
SBOM per release. Ask for feedback on the architecture.

Rules: read each subreddit's self-promotion rules the day before; one
post per community; answer every comment the first day.

## Day 3: X (@lasfar)

> PixTray 0.1: Windows screenshots for humans and AI agents.
> Print Screen: image for people. Ctrl+Print Screen: file + path for
> your agent. And a local MCP server so Claude Code / Codex can see your
> screen. It never clicks or types.
> Free, open source, no telemetry. [link] [demo GIF]

Thread (optional): 1. the annotate-back GIF, 2. privacy rules, 3. the
`claude mcp add` line.

## Competition re-scan (E1)

To redo the week of the launch: search "screenshot MCP server",
"screen MCP Windows", the MCP registry, Glama and Smithery for desktop
(not web) screenshot servers, and the Microsoft Store for new capture
apps with agent features.

Notes from December 2026:

- Most "screenshot MCP" servers capture **web pages** from a URL
  (ScreenshotOne, Urlbox, Site-Shot, Grabbit, Playwright MCP...). They
  do not see the desktop: the comparison table groups them.
- Agent-oriented desktop tools exist (AgentShot, AgentScreenshots CLI):
  check their features and platforms before launch.
- "Snap2Link" and "Lukla" (named in L2) could not be found; left out of
  the table until someone confirms what they are.
