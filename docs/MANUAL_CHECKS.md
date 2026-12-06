# Manual checks before v0.1.0

Run on 2026-12-05 on a Windows 11 laptop (RTX 4070 Laptop, internal
HDR-capable panel, desktop 1920x1080), on an isolated instance
(`PIXTRAY_DATA_DIR` + `PIXTRAY_INSTANCE`). "Synthetic" means real
Windows input or OS state driven by a script, not a mock.

| Area | How | Result |
|---|---|---|
| Real MCP client | Claude Code 2.1 (`claude -p`, stdio, MCP 2026-07-28 stateless) listed windows, captured, ran OCR, annotated, was asked to click | OK. It cannot click (no tool). Fixed: stateless clients were all named `mcp-client` in the audit and the per-client rules (client info now read from the request `_meta`). Fixed: `ocr include_words` on a busy screen returned ~92 KB, over Claude Code's limit (now `max_words`, default 300) |
| `ssh -R` | Windows OpenSSH client, `-R` into a throwaway SSH server in WSL; an agent in WSL speaks MCP over HTTP through the tunnel and downloads a share link | OK: 401 without the token, 23 tools, capture, bundle link, PNG through the tunnel |
| HTTP / firewall | Listening sockets with HTTP on; connection from the LAN address | Listens on 127.0.0.1 only; the LAN address is refused; no firewall rule or prompt needed |
| DPI 150 % / 175 % | Scale changed live (same call as Settings), app started before and after; DPI-aware and DPI-unaware test windows; overlay size | OK: physical pixels everywhere, window / element bounds and captures match for both kinds of windows, overlay covers the screen. Fixed: window and element captures reported `dpi_scale` 1.0. 200 % is not offered at 1920x1080 |
| HDR | HDR turned on (DisplayConfig), sRGB patches captured (screen and window) | Fixed: HDR was never detected (buffer sizing bug), so `hdr` was always false and the tone mapping never ran. Now `hdr: true` and white, greys, primaries and the brand pink come back exact. Real HDR content (video, game) not checked |
| Exclusive full screen | A D3D11 app in exclusive full screen (`SetFullscreenState`, confirmed) | Screen, window and `capture --window` captures are correct (no black frame) |
| Narrator | UI Automation tree (what Narrator reads) of the gallery, settings pages and Studio; toggle states | Every control named; switches expose on/off. Fixed: Studio tool buttons were named "V", "P"... and the Agents page had identical names per client row. Narrator itself was not listened to |
| Stylus | Synthetic Windows pen (pointer injection with pressure) in Studio, events logged over CDP | Pen tap picks a tool, strokes follow pressure. Fixed: the eraser end drew instead of erasing |

Not checked here: a real stylus and a real game, a second monitor with a
different scale, the Print Screen hotkey inside a full-screen game,
Narrator by ear.

Scripts: the session scratchpad (not in the repo); the hard cases are
also covered by `cargo test -p pixtray-capture -- --ignored`.
