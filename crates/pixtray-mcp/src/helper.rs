//! `pixtray mcp` stdio helper.
//!
//! The MCP client (Claude Code, Codex, ...) launches this process. It must
//! stay thin: connect to the running app over IPC and relay MCP traffic.
//! If the app is absent it is started (same binary, no arguments) and we
//! wait up to [`APP_START_TIMEOUT`].
//!
//! stdout is reserved for the MCP protocol; every diagnostic goes to stderr.
//! The rmcp server itself is in [`crate::server`].

use std::io::ErrorKind;
#[cfg(not(windows))]
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use pixtray_core::{Error, Result};
use pixtray_ipc::Connection;

/// How long the helper waits for a freshly spawned app to answer IPC (F2: 8 s).
const APP_START_TIMEOUT: Duration = Duration::from_secs(8);

/// Poll interval while waiting for the app to come up.
const RETRY_INTERVAL: Duration = Duration::from_millis(200);

/// Run the stdio helper. Returns the process exit code.
///
/// Connects to the app (starting it if needed), checks it answers, then
/// serves MCP on stdio until the client closes the pipe. MCP being OFF in
/// Settings does not stop the server: `tools/list` still works and every
/// tool call returns `MCP_DISABLED` until the user turns it on (no client
/// restart needed).
pub fn run_stdio_helper() -> Result<i32> {
    let mut stream = match connect_or_start_app() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("pixtray mcp: cannot reach the PixTray app: {e}");
            return Ok(1);
        }
    };

    let pong = pixtray_ipc::call(&mut stream, "ping", serde_json::json!({}))?;
    if pong.result != Some(serde_json::json!("pong")) {
        eprintln!("pixtray mcp: unexpected handshake response");
        return Ok(1);
    }
    if let Ok(status) = pixtray_ipc::call(&mut stream, "mcp.status", serde_json::json!({}))
        && status.result.as_ref().and_then(|v| v.get("enabled")) != Some(&serde_json::json!(true))
    {
        #[cfg(windows)]
        eprintln!(
            "pixtray mcp: MCP_DISABLED - agents are off. Enable them in PixTray (tray menu or Settings > Agents); tool calls will work right away."
        );
        #[cfg(not(windows))]
        {
            // The file the running app actually reads (issue #42).
            let config = status
                .result
                .as_ref()
                .and_then(|v| v.get("config"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("config.toml");
            eprintln!(
                "pixtray mcp: MCP_DISABLED - agents are off. In {config} set [mcp] enabled = true. To receive images also set [security.redact] ocr = false and password_fields = false (Linux has no Windows OCR or UI Automation; those checks fail closed). The file is read live: tool calls work right away."
            );
        }
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::Mcp(format!("tokio runtime: {e}")))?;
    rt.block_on(async move {
        use rmcp::ServiceExt as _;
        // Binds the connection as the agent's session (issue #7).
        // #57: when the app restarts (an update), calls wait for it and
        // reconnect; if it does not come back, this starts it.
        let server = crate::server::PixServer::with_reconnect(
            stream,
            Box::new(|| crate::server::wait_for_app().or_else(|| connect_or_start_app().ok())),
        );
        let running = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| Error::Mcp(format!("mcp serve: {e}")))?;
        running
            .waiting()
            .await
            .map_err(|e| Error::Mcp(format!("mcp loop: {e}")))?;
        Ok::<(), Error>(())
    })?;
    Ok(0)
}

/// Connect to the app's IPC endpoint; if absent, spawn the app once and
/// poll until it answers or [`APP_START_TIMEOUT`] elapses.
fn connect_or_start_app() -> Result<Connection> {
    let name = pixtray_ipc::endpoint_name();
    match pixtray_ipc::connect(&name) {
        Ok(s) => return Ok(s),
        Err(e) if !looks_absent(&e) => return Err(Error::Ipc(e.to_string())),
        Err(_) => {}
    }

    spawn_app()?;
    let deadline = Instant::now() + APP_START_TIMEOUT;
    loop {
        match pixtray_ipc::connect(&name) {
            Ok(s) => return Ok(s),
            Err(e) => {
                if !looks_absent(&e) {
                    return Err(Error::Ipc(e.to_string()));
                }
                if Instant::now() >= deadline {
                    return Err(Error::Ipc(pixtray_ipc::Error::Timeout.to_string()));
                }
                std::thread::sleep(RETRY_INTERVAL);
            }
        }
    }
}

/// `true` when the endpoint is absent or refuses connections.
fn looks_absent(e: &pixtray_ipc::Error) -> bool {
    match e {
        pixtray_ipc::Error::Io(io) => matches!(
            io.kind(),
            ErrorKind::NotFound | ErrorKind::ConnectionRefused | ErrorKind::TimedOut
        ),
        _ => false,
    }
}

/// Spawn the tray app: the same `pixtray` binary without arguments.
///
/// Detached on purpose: the helper's stdio belongs to the MCP client. On
/// Windows `Command::spawn` would inherit the client's pipe handles, keeping
/// them open after the helper exits and hanging the client. `CreateProcessW`
/// with `bInheritHandles = FALSE` and `DETACHED_PROCESS` avoids both.
///
/// SAFETY: all `unsafe` below builds and calls a single `CreateProcessW`.
/// `STARTUPINFOW`/`PROCESS_INFORMATION` are POD out/in structs for which an
/// all-zero bit pattern is valid, `cmd` is a mutable NUL-terminated UTF-16
/// buffer that outlives the call, and `pi` is only read after a success
/// return so both handles are valid when closed.
#[cfg(windows)]
#[allow(unsafe_code)]
fn spawn_app() -> Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION, STARTUPINFOW,
    };

    let exe = std::env::current_exe().map_err(|e| Error::Ipc(format!("current_exe: {e}")))?;
    let mut cmd: Vec<u16> = OsStr::new(&format!("\"{}\"", exe.display()))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let cb = u32::try_from(std::mem::size_of::<STARTUPINFOW>())
        .map_err(|_| Error::Ipc("STARTUPINFOW size does not fit u32".to_string()))?;
    let si = STARTUPINFOW {
        cb,
        ..unsafe { std::mem::zeroed() }
    };
    let mut pi = unsafe { std::mem::zeroed::<PROCESS_INFORMATION>() };

    let ok = unsafe {
        CreateProcessW(
            std::ptr::null(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            DETACHED_PROCESS,
            std::ptr::null(),
            std::ptr::null(),
            &raw const si,
            &raw mut pi,
        )
    };
    if ok == 0 {
        return Err(Error::Ipc(format!(
            "spawn pixtray app: {}",
            std::io::Error::last_os_error()
        )));
    }
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

/// Unix fallback: `Command::spawn` sets CLOEXEC on every inherited fd, so
/// nulling stdio is enough to detach the app from the client's streams.
#[cfg(not(windows))]
fn spawn_app() -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| Error::Ipc(format!("current_exe: {e}")))?;
    Command::new(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Error::Ipc(format!("spawn pixtray app: {e}")))?;
    Ok(())
}
