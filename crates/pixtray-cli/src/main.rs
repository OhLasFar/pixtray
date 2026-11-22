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
        /// Output path (file) or directory (with `--dir`). Defaults to
        /// the captures directory with the C9 naming template.
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        /// Treat `--out` as a directory.
        #[arg(long)]
        dir: bool,
        /// Export format: png, jpeg, webp (C9).
        #[arg(long, default_value = "png")]
        format: String,
        /// JPEG/WebP quality 0-100.
        #[arg(long, default_value_t = 90)]
        quality: u8,
        /// Filename template (C9), e.g. `{date}_{time}_{app}_{title}`.
        #[arg(long)]
        name_pattern: Option<String>,
        /// Strip metadata chunks from the output.
        #[arg(long)]
        no_metadata: bool,
        /// Recompress PNG via oxipng level 2.
        #[arg(long)]
        optimize: bool,
        /// Append to the active bundle session instead of a normal export.
        #[arg(long)]
        bundle: bool,
    },
    /// Manage multi-capture bundles (B2 session).
    Bundle {
        /// `new` starts a session, `seal` closes it, `status` shows it.
        #[arg(long, default_value = "status")]
        action: String,
        /// Optional bundle name for `new`.
        #[arg(long)]
        name: Option<String>,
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
        Some(Command::Capture {
            kind,
            delay,
            out,
            dir,
            format,
            quality,
            name_pattern,
            no_metadata,
            optimize,
            bundle,
        }) => run_capture(CaptureArgs {
            kind: &kind,
            delay_secs: delay,
            out,
            out_is_dir: dir,
            format: &format,
            quality,
            name_pattern: name_pattern.as_deref(),
            metadata: !no_metadata,
            optimize,
            bundle,
        }),
        Some(Command::Bundle { action, name }) => run_bundle(&action, name.as_deref()),
        Some(Command::Watch { .. }) => bail!("watch mode not implemented yet (task M13)"),
    }
}

/// `pixtray capture`: region/window go through the selection overlay
/// (C3), display/all are scripted grabs; `--delay` is the C5 timer and
/// the export flags implement C9.
#[allow(clippy::struct_excessive_bools)]
struct CaptureArgs<'a> {
    kind: &'a str,
    delay_secs: u64,
    out: Option<std::path::PathBuf>,
    out_is_dir: bool,
    format: &'a str,
    quality: u8,
    name_pattern: Option<&'a str>,
    metadata: bool,
    optimize: bool,
    bundle: bool,
}

fn run_capture(args: CaptureArgs<'_>) -> Result<()> {
    use std::time::Duration;

    use pixtray_capture::{CaptureKind, CaptureTarget, ExportFormat, ExportMeta, ExportOpts};

    let kind = match args.kind {
        "region" => CaptureKind::Region,
        "window" => CaptureKind::Window,
        "display" | "screen" => CaptureKind::Display,
        "all" => CaptureKind::AllDisplays,
        other => bail!("unknown capture kind {other:?}: region|window|display|all"),
    };
    let delay = Duration::from_secs(args.delay_secs);
    let backend = pixtray_app::capture::default_backend();

    let (target, frame) = match kind {
        CaptureKind::Display | CaptureKind::AllDisplays => (
            if kind == CaptureKind::AllDisplays {
                CaptureTarget::VirtualDesktop
            } else {
                CaptureTarget::Display(String::new())
            },
            pixtray_app::capture::capture(backend.as_ref(), kind, delay)?,
        ),
        CaptureKind::Region | CaptureKind::Window => {
            let Some(pair) = pixtray_app::capture::interactive(backend.as_ref(), delay)? else {
                eprintln!("capture cancelled");
                return Ok(());
            };
            pair
        }
        other => bail!("kind {other:?} is not supported yet"),
    };

    // Fill naming/metadata fields: window captures get app + title +
    // window metadata for the store row (C9 + F5).
    let mut meta = ExportMeta {
        id: pixtray_store::Store::new_id(),
        kind: args.kind.to_string(),
        created_ms: pixtray_store::Store::now_ms(),
        ..ExportMeta::default()
    };
    let mut win: Option<pixtray_capture::WindowInfo> = None;
    if let &CaptureTarget::Window(hwnd) = &target {
        win = backend
            .windows()
            .unwrap_or_default()
            .into_iter()
            .find(|w| w.hwnd == hwnd);
        if let Some(w) = &win {
            meta.app.clone_from(&w.process);
            meta.title.clone_from(&w.title);
        }
    }

    let fmt = ExportFormat::parse(args.format, args.quality)?;
    let opts = ExportOpts {
        format: fmt,
        metadata: args.metadata,
        optimize_png: args.optimize,
    };

    if args.bundle {
        return append_to_active_bundle(&frame, args.kind, win.as_ref(), &meta);
    }

    let path = match (args.out, args.out_is_dir) {
        (Some(p), true) => pixtray_capture::export(&frame, &p, args.name_pattern, &opts, &meta)?,
        (Some(p), false) => {
            let bytes = pixtray_capture::encode(&frame, &opts, &meta)?;
            std::fs::write(&p, &bytes).with_context(|| format!("write {}", p.display()))?;
            p
        }
        (None, _) => {
            let store = pixtray_store::Store::open_default()?;
            pixtray_capture::export(
                &frame,
                &store.captures_dir(),
                args.name_pattern,
                &opts,
                &meta,
            )?
        }
    };

    // Best-effort history row (F5): store errors never lose the file.
    if let Ok(store) = pixtray_store::Store::open_default() {
        let rel = path
            .strip_prefix(store.root())
            .unwrap_or(&path)
            .to_path_buf();
        let _ = store.insert_capture(&pixtray_store::NewCapture {
            kind: pixtray_store::CaptureKind::Image,
            path: rel,
            w: Some(frame.w),
            h: Some(frame.h),
            scale: Some(frame.scale),
            window_title: win.as_ref().map(|w| w.title.clone()),
            window_process: win.as_ref().map(|w| w.process.clone()),
            window_pid: win.as_ref().map(|w| w.pid),
            window_hwnd: win.as_ref().map(|w| w.hwnd),
            sha256: pixtray_store::Store::sha256_file(&path).ok(),
            ..Default::default()
        });
    }

    println!("{}", path.display());
    Ok(())
}

/// `pixtray capture --bundle`: append the frame to the active bundle
/// session (B2); errors when no session is running.
fn append_to_active_bundle(
    frame: &pixtray_capture::Frame,
    kind: &str,
    win: Option<&pixtray_capture::WindowInfo>,
    meta: &pixtray_capture::ExportMeta,
) -> Result<()> {
    let root = pixtray_store::default_root()?;
    let dir = pixtray_bundle::active(&root)
        .context("no active bundle session: run `pixtray bundle --action new` first")?;
    let mut bundle = pixtray_bundle::Bundle::open(&dir).map_err(anyhow::Error::msg)?;
    let png = pixtray_capture::frame_to_png(frame)?;
    bundle
        .add_item(
            &png,
            pixtray_bundle::Item {
                kind: kind.to_string(),
                w: frame.w,
                h: frame.h,
                scale: frame.scale,
                window_title: win.map(|w| w.title.clone()),
                window_process: win.map(|w| w.process.clone()),
                captured_ms: meta.created_ms,
                ..Default::default()
            },
        )
        .map_err(anyhow::Error::msg)?;
    let n = bundle.manifest().items.len();
    println!("{} ({} items)", dir.display(), n);
    Ok(())
}

/// `pixtray bundle --action new|seal|status` (B2 session lifecycle).
fn run_bundle(action: &str, name: Option<&str>) -> Result<()> {
    let root = pixtray_store::default_root()?;
    match action {
        "new" => {
            if let Some(d) = pixtray_bundle::active(&root) {
                bail!("a bundle session is already active: {}", d.display());
            }
            let id = pixtray_store::Store::new_id();
            let b = pixtray_bundle::Bundle::create(&root, &id, name).map_err(anyhow::Error::msg)?;
            pixtray_bundle::set_active(&root, Some(b.dir())).map_err(anyhow::Error::msg)?;
            println!("{}", b.dir().display());
        }
        "seal" => {
            let dir = pixtray_bundle::active(&root).context("no active bundle session")?;
            let mut b = pixtray_bundle::Bundle::open(&dir).map_err(anyhow::Error::msg)?;
            b.seal().map_err(anyhow::Error::msg)?;
            pixtray_bundle::set_active(&root, None).map_err(anyhow::Error::msg)?;
            // Best-effort catalog row (F5).
            if let Ok(store) = pixtray_store::Store::open(&root) {
                let _ = store.insert_bundle(
                    b.manifest().name.as_deref(),
                    &dir,
                    serde_json::to_value(b.manifest()).ok().as_ref(),
                    true,
                );
            }
            println!("{}", dir.display());
        }
        "status" => match pixtray_bundle::active(&root) {
            Some(d) => println!("active: {}", d.display()),
            None => println!("no active bundle session"),
        },
        other => bail!("unknown bundle action {other:?}: new|seal|status"),
    }
    Ok(())
}
