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
        Some(Command::Capture { .. }) => bail!("capture not implemented yet (phase 1)"),
        Some(Command::Bundle { .. }) => bail!("bundles not implemented yet (phase 4)"),
        Some(Command::Watch { .. }) => bail!("watch mode not implemented yet (task M13)"),
    }
}
