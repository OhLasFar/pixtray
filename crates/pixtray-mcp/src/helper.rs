//! `pixtray mcp` stdio helper.
//!
//! The MCP client (Claude Code, Codex, ...) launches this process. It must
//! stay thin: connect to the running app over IPC and relay MCP traffic.
//! If the app is absent it is started (same binary, no arguments) and we
//! wait up to [`APP_START_TIMEOUT`].
//!
//! stdout is reserved for the MCP protocol; every diagnostic goes to stderr.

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

/// Process exit code when the user has not enabled MCP. Actionable for the
/// agent: the helper exits and the message surfaces in the client's MCP logs.
pub const EXIT_MCP_DISABLED: i32 = 3;

/// Run the stdio helper. Returns the process exit code.
///
/// F2 scope: connect to the app (starting it if needed), handshake with
/// `ping`, then report the MCP status. Since MCP is off by default, the
/// typical result today is `MCP_DISABLED`; the rmcp stdio loop lands in M1.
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

    let status = pixtray_ipc::call(&mut stream, "mcp.status", serde_json::json!({}))?;
    let enabled = status
        .result
        .as_ref()
        .and_then(|v| v.get("enabled"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);

    if !enabled {
        eprintln!(
            "MCP_DISABLED: the PixTray MCP server is off. \
             Enable it in PixTray Settings (MCP section), then restart your agent."
        );
        return Ok(EXIT_MCP_DISABLED);
    }

    // Reached only once Settings can flip the flag (F6) and rmcp lands (M1).
    Err(Error::Mcp(
        "mcp server loop not implemented yet (task M1)".to_string(),
    ))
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
