# PixTray process architecture

Status: current as of 0.1.2. The process split below has not changed
since F2; the agent side grew the tools listed in
[reference/mcp-tools.md](reference/mcp-tools.md) and the security layer
described in [security/threat-model.md](security/threat-model.md).

Inside the app, agent calls are handled by `pixtray-app/src/agent.rs`
(dispatch, capture, recording, OCR, diff) and every read of stored data
goes through `pixtray-app/src/agent/access.rs` (window policy, masked
copies, bundle views). Local HTTP (`pixtray-mcp/src/http.rs`) opens one
IPC connection per MCP session, bound like the stdio helper's.

## Processes

```text
+------------------------+        local IPC         +------------------------+
| MCP client (agent)     |   \\.\pipe\pixtray-<u>   | pixtray.exe (no args)  |
|  launches:             | -----------------------> |  tray app              |
|  pixtray mcp (stdio)   |  length-prefixed JSON    |  owns state, settings, |
|  thin helper, no logic |                          |  permissions, capture  |
+------------------------+                          |  serialization, UI     |
                                                     +------------------------+
                                                               ^
        +------------------------+                             |
        | pixtray capture/bundle | ----- same IPC --------------
        | scriptable CLI path    |
        +------------------------+
```

- `pixtray.exe` without arguments is the tray application. It binds the IPC
  endpoint and keeps it for its whole lifetime. `FILE_FLAG_FIRST_PIPE_INSTANCE`
  makes the bind fail when an instance already runs, which is the
  single-instance guard.
- `pixtray mcp` is a thin stdio helper launched by the MCP client. It connects
  to the app, handshakes, then relays MCP traffic (rmcp loop lands in M1).
  stdout is reserved for the MCP protocol; diagnostics go to stderr.
- `pixtray capture ...`, `pixtray bundle ...`, `pixtray watch` stay scriptable
  CLI paths; they talk to the app over the same IPC when they need live state.

The app, not the helper, owns policy: allowlists, the MCP on/off flag,
capture serialization across concurrent helpers, and (later) the visible
capture indicator. Helpers never decide anything alone.

## IPC protocol (v1)

Transport: native local pipes/sockets (`pixtray-ipc`, no external transport
crate). On Windows the endpoint is `\\.\pipe\pixtray-<SID>`: every instance
is created with a DACL `D:P(A;;GA;;;<SID>)` granting the owning user's SID
only, `PIPE_REJECT_REMOTE_CLIENTS` blocks remote sessions, and
`FILE_FLAG_FIRST_PIPE_INSTANCE` covers both single-instance and squat
protection. Each `accept` reads the client PID
(`GetNamedPipeClientProcessId`) and resolves the exe path
(`QueryFullProcessImageNameW`) for the audit log. On Unix the endpoint is
`$XDG_RUNTIME_DIR/pixtray.sock` mode 0600 with `SO_PEERCRED` (Linux) and
`/proc/<pid>/exe` for the same audit data. On Linux the app process has
no tray: `pixtray` with no arguments binds the socket and serves MCP.
Capture uses the `xcap` backend (X11). Wayland without `DISPLAY` is
refused. Permission prompts are `zenity` or `pixtray consent`.

Framing: 4-byte little-endian length prefix + JSON payload, capped at 8 MiB.
Bulk image data travels as file paths, never inline. Long-running calls may
stream `progress` frames before the terminal `result`/`error` (recording,
F4).

Envelope:

```jsonc
// request
{ "v": 1, "id": 7, "method": "ping", "params": {} }
// success
{ "id": 7, "result": "pong" }
// failure
{ "id": 7, "error": { "code": "UNKNOWN_METHOD", "message": "..." } }
```

A `v` different from 1 yields a `VERSION_MISMATCH` error before dispatch,
so old helpers and new apps fail loudly instead of drifting.

## Sequence diagrams

### 1. `pixtray mcp`, app already running

```mermaid
sequenceDiagram
    participant C as MCP client
    participant H as pixtray mcp (helper)
    participant A as pixtray app
    C->>H: spawn (stdio)
    H->>A: IPC connect
    H->>A: ping
    A-->>H: pong
    H->>A: mcp.status
    A-->>H: { enabled: bool }
    alt enabled
        H-->>C: MCP stdio session (rmcp, M1)
    else disabled (default)
        H-->>C: stderr MCP_DISABLED + exit 3
    end
```

### 2. `pixtray mcp`, app absent (auto-start, <= 8 s)

```mermaid
sequenceDiagram
    participant C as MCP client
    participant H as pixtray mcp (helper)
    participant A as pixtray app
    C->>H: spawn (stdio)
    H->>A: IPC connect (fails: endpoint absent)
    H->>A: CreateProcessW pixtray.exe
    Note right of H: bInheritHandles=FALSE,<br/>DETACHED_PROCESS: the app<br/>cannot hold the client's<br/>stdio pipe open
    loop every 200 ms, up to 8 s
        H->>A: IPC connect retry
    end
    A-->>H: connected
    H->>A: ping -> pong, then mcp.status
    opt 8 s elapsed without answer
        H-->>C: clean timeout error, exit 1
    end
```

### 3. Concurrent helpers

```mermaid
sequenceDiagram
    participant H1 as helper A
    participant H2 as helper B
    participant A as pixtray app
    par
        H1->>A: request (own connection, own thread)
    and
        H2->>A: request (own connection, own thread)
    end
    Note over A: each connection is served on its own<br/>thread; capture methods are serialized<br/>inside the app (C1+)
    A-->>H1: response
    A-->>H2: response
```

### 4. App dies during a call

```mermaid
sequenceDiagram
    participant H as pixtray mcp (helper)
    participant A as pixtray app
    H->>A: request
    A--xH: process killed (pipe EOF/error)
    H-->>H: recv_response -> UnexpectedEof
    H-->>H: clean error to stderr, non-zero exit
    Note over H: next launch auto-starts a fresh app (flow 2)
```

## Configuration, logs, telemetry (F6)

- `<data root>/config.toml` (`pixtray-core::config`), schema versioned via
  `version = 1`. Defaults are the safe ones: `mcp.enabled = false`,
  `mcp.http.enabled = false` (loopback-only bind enforced), `upload.enabled
  = false`, retention 30 days / 2 GiB. `ConfigHandle::get()` hot-reloads on
  file mtime change - `mcp.status` already reads the live value.
- Corrupt or foreign-version config: moved aside to
  `config.toml.corrupt-<ts>.bak`, defaults rewritten, `ConfigStatus`
  surfaced (log line now, toast in H5).
- Logs: `tracing` to daily-rotating `<root>/logs/pixtray.log.<date>`
  (`tracing-appender`, non-blocking). Level from `logging.level`,
  `RUST_LOG` wins when set. Log lines carry ids, paths and errors - never
  image bytes or OCR text.
- Crash handler: panic hook writes `<root>/logs/crashes/crash-<ts>.txt`
  (message, location, backtrace) locally. Optional real minidumps later.
- **Zero telemetry**: the only network code is the GitHub update check
  (`update.rs`, WinHTTP, api.github.com and github.com); startup does no
  other network I/O. Retention (`retention.rs`) runs a minute after start
  and daily.

## Later hardening (post-F4)

- MCP client identity rules ("always allow this client") keyed on the
  `initialize` name/version, landed with the rmcp server (M1+).
- macOS peer credentials (`LOCAL_PEERCRED` / audit token) when the port
  ships (v2).
