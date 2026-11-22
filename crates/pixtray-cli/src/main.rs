//! `pixtray`: single binary for the tray app, the MCP helper and scripting.
//!
//! `pixtray` (no arguments) launches the tray app. Subcommands are scriptable
//! entry points used by MCP clients and rebuild hooks (tasks F2, M13).

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "pixtray",
    version,
    about = "Windows-first screenshot app with a built-in MCP server for agents"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the MCP server on stdio. Relays to the running app over IPC.
    Mcp,
    /// Take a screenshot.
    Capture {
        /// What to capture: region, window, display or all.
        #[arg(long, default_value = "region")]
        kind: String,
        /// Delay in seconds before capturing (C5 timer).
        #[arg(long, default_value_t = 0)]
        delay: u64,
        /// Output file. Defaults to the configured captures directory.
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    /// Manage multi-capture bundles.
    Bundle {
        /// Sub-action such as `new`, `list` or `show`.
        #[arg(long)]
        action: Option<String>,
    },
    /// Watch a directory and capture the app on every rebuild.
    Watch {
        /// Directory to watch.
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    // The tray app owns its own file logging (F6, rolling files under the
    // data root). Subcommands log to stderr: stdout is reserved for the
    // MCP protocol and scriptable output.
    if cli.command.is_none() {
        return pixtray_app::run().context("app failed");
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    match cli.command {
        None => unreachable!("handled above"),
        Some(Command::Mcp) => match pixtray_mcp::run_stdio_helper() {
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e).context("mcp helper failed"),
        },
        Some(Command::Capture { kind, delay, out }) => run_capture(&kind, delay, out),
        Some(Command::Bundle { .. }) => bail!("bundles not implemented yet (phase 4)"),
        Some(Command::Watch { .. }) => bail!("watch mode not implemented yet (task M13)"),
    }
}

/// `pixtray capture`: region/window go through the selection overlay
/// (C3), display/all are scripted grabs; `--delay` is the C5 timer.
fn run_capture(kind: &str, delay_secs: u64, out: Option<std::path::PathBuf>) -> Result<()> {
    use std::time::Duration;

    use pixtray_capture::CaptureKind;

    let kind = match kind {
        "region" => CaptureKind::Region,
        "window" => CaptureKind::Window,
        "display" | "screen" => CaptureKind::Display,
        "all" => CaptureKind::AllDisplays,
        other => bail!("unknown capture kind {other:?}: region|window|display|all"),
    };
    let delay = Duration::from_secs(delay_secs);
    let backend = pixtray_app::capture::default_backend();

    let frame = match kind {
        CaptureKind::Display | CaptureKind::AllDisplays => {
            pixtray_app::capture::capture(backend.as_ref(), kind, delay)?
        }
        CaptureKind::Region | CaptureKind::Window => {
            if let Some((_target, frame)) =
                pixtray_app::capture::interactive(backend.as_ref(), delay)?
            {
                frame
            } else {
                eprintln!("capture cancelled");
                return Ok(());
            }
        }
        other => bail!("kind {other:?} is not supported yet"),
    };

    let path = match out {
        Some(p) => p,
        None => default_capture_path(&frame)?,
    };
    let png = pixtray_capture::frame_to_png(&frame)?;
    std::fs::write(&path, &png).with_context(|| format!("write {}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}

/// Default output: `<data root>/captures/capture-<utc>.png` (interim
/// naming until C9 lands the full export pipeline).
fn default_capture_path(frame: &pixtray_capture::Frame) -> Result<std::path::PathBuf> {
    let root = pixtray_store::default_root()?;
    let dir = root.join("captures");
    std::fs::create_dir_all(&dir).with_context(|| format!("mkdir {}", dir.display()))?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Ok(dir.join(format!("capture-{secs}-{}x{}.png", frame.w, frame.h)))
}
