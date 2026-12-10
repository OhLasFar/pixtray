//! `pixtray`: single binary for the tray app, the MCP helper and scripting.
//!
//! `pixtray` (no arguments) launches the tray app. Subcommands are scriptable
//! entry points used by MCP clients and rebuild hooks (tasks F2, M13).
//!
//! Built as a Windows GUI program so the tray, the editor and the gallery
//! never open a console window; a command typed in a terminal re-attaches
//! to it (`attach_parent_console`), and MCP stdio uses the client's pipes.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "pixtray",
    version,
    about = "Screenshot app with a built-in MCP server for agents (Windows app, Linux MCP over X11)"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Internal: started by an update; waits for the old process (pid)
    /// to exit, removes the old exe, then runs the tray app.
    #[arg(long, value_name = "PID", hide = true)]
    after_update: Option<u32>,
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
        /// Delay in seconds before capturing (C5 timer). Default: Settings.
        #[arg(long)]
        delay: Option<u64>,
        /// Output path (file) or directory (with `--dir`). Defaults to
        /// the captures directory with the C9 naming template.
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        /// Treat `--out` as a directory.
        #[arg(long)]
        dir: bool,
        /// Export format: png, jpeg, webp (C9). Default: Settings.
        #[arg(long, value_parser = ["png", "jpeg", "jpg", "webp"])]
        format: Option<String>,
        /// JPEG/WebP quality 0-100. Default: Settings.
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
        quality: Option<u8>,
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
        /// Post-capture profile (H2): `amis` copies the image, `agent`
        /// copies file + reference, `annoter` opens the editor.
        #[arg(long)]
        profile: Option<String>,
        /// M13: capture this window without the overlay: a title
        /// fragment or a program name (`MyApp`, `msedge.exe`).
        #[arg(long)]
        window: Option<String>,
        /// With `--window`: wait until it stops changing first (5 s max).
        #[arg(long)]
        wait_stable: bool,
        /// With `--window`: add to a bundle instead of the gallery:
        /// `current` (the active one, created if none), `new`, or an id.
        #[arg(long, requires = "window", conflicts_with_all = ["out", "dir", "bundle"])]
        out_bundle: Option<String>,
        /// With `--window`: print a JSON line instead of the path.
        #[arg(long)]
        json: bool,
    },
    /// Manage multi-capture bundles (B2 session).
    Bundle {
        /// `new` starts a session, `add <file>` appends an image to it,
        /// `done` (or `seal`) closes it, `path` prints it, `status`.
        #[arg(default_value = "status")]
        action: String,
        /// Image to append with `add`.
        file: Option<std::path::PathBuf>,
        /// Same as the positional action (older scripts).
        #[arg(long = "action")]
        action_flag: Option<String>,
        /// Optional bundle name for `new`.
        #[arg(long)]
        name: Option<String>,
    },
    /// Open the `PixTray` window: capture gallery + settings (U1/U2).
    Ui {
        /// Page: captures, bundles, general, capture, shortcuts, profile,
        /// agents, security, storage, about.
        #[arg(long, default_value = "captures", value_parser = UI_PAGES)]
        page: String,
        /// Capture file to select and scroll to in the gallery.
        #[arg(long)]
        select: Option<std::path::PathBuf>,
    },
    /// Open the settings (the `PixTray` window on a settings page).
    Settings {
        /// Tab to open: general, capture, shortcuts, clipboard, bundles,
        /// agents, security, storage, about.
        #[arg(long, value_parser = UI_PAGES)]
        tab: Option<String>,
    },
    /// Set up an MCP client to use `PixTray` (M11).
    Connect {
        /// Client id: claude-code, claude-desktop, codex, cursor, gemini,
        /// vscode, grok. Lists them all when omitted.
        client: Option<String>,
        /// Write the client's config file (backup + diff shown first).
        #[arg(long)]
        write: bool,
        /// Launch `pixtray mcp` and run a real tools/list.
        #[arg(long)]
        test: bool,
    },
    /// Permission prompt.
    ///
    /// Windows: internal UI. The app runs `pixtray consent` and reads the
    /// answer on stdout.
    /// Linux: `allow`, `always` or `deny` answers the running app. With no
    /// argument, print the question that is waiting.
    #[cfg_attr(target_os = "windows", command(hide = true))]
    Consent {
        /// Linux: `allow`, `always` or `deny`.
        #[arg(value_parser = ["allow", "always", "deny"])]
        answer: Option<String>,
    },
    /// Record a GIF or an MP4 video of a screen area (the capture overlay
    /// starts it when GIF or Video is picked in its bar).
    Record {
        /// `gif` or `video`.
        #[arg(long, default_value = "gif")]
        kind: String,
        /// `x,y,w,h` in virtual-desktop physical pixels.
        #[arg(long, allow_hyphen_values = true)]
        area: String,
        /// After-capture profile: the clipboard gets the file (`amis`) or
        /// the file + its agent reference (`agent`).
        #[arg(long)]
        profile: Option<String>,
        /// Stop by itself after this many seconds.
        #[arg(long)]
        max_secs: Option<u64>,
        /// Stop when this file appears.
        #[arg(long)]
        stop_file: Option<PathBuf>,
        /// Record for this MCP client: hidden windows are blacked out, the
        /// clipboard is left alone and a JSON line is printed.
        #[arg(long)]
        agent: Option<String>,
        /// With `--agent`: record the microphone set in Settings too (the
        /// user allowed it). Without `--agent` the setting alone decides.
        #[arg(long)]
        audio: bool,
    },
    /// C10: show an image pinned on screen (topmost, movable, zoomable).
    Pin {
        /// Image file.
        image: std::path::PathBuf,
        /// Top-left corner `x,y` in virtual-desktop pixels.
        #[arg(long, default_value = "100,100", allow_hyphen_values = true)]
        at: String,
    },
    /// Open the annotation editor on a PNG capture.
    Edit {
        /// Capture file.
        image: std::path::PathBuf,
        /// Capture top-left on the virtual desktop, `x,y` (step markers
        /// are also reported in screen coordinates).
        #[arg(long, default_value = "0,0", allow_hyphen_values = true)]
        origin: String,
    },
    /// Watch a directory and capture the app on every rebuild.
    /// M13: capture a window into a rotating bundle after every rebuild.
    Watch {
        /// Window to capture: a title fragment or a program name.
        #[arg(long)]
        window: String,
        /// Capture when files under this folder change (build output).
        #[arg(long)]
        on_file_change: Option<std::path::PathBuf>,
        /// Capture when the window is recreated or its title changes.
        #[arg(long)]
        on_window_change: bool,
        /// Quiet time after the last change before capturing (ms).
        #[arg(long, default_value_t = 800)]
        debounce: u64,
        /// Captures kept in the watch bundle.
        #[arg(long, default_value_t = 20)]
        keep: usize,
        /// Do not wait for the window to stop changing.
        #[arg(long)]
        no_wait: bool,
    },
}

#[allow(clippy::too_many_lines)] // one arm per subcommand
fn main() -> Result<()> {
    if std::env::args_os().len() > 1 {
        pixtray_app::attach_parent_console();
    }
    let cli = Cli::parse();

    // The tray app owns its own file logging (F6, rolling files under the
    // data root). Subcommands log to stderr: stdout is reserved for the
    // MCP protocol and scriptable output.
    if cli.command.is_none() {
        #[cfg(target_os = "windows")]
        if let Some(pid) = cli.after_update {
            pixtray_app::update::after_update(pid);
        }
        return pixtray_app::run().context("app failed");
    }
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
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
            profile,
            window,
            wait_stable,
            out_bundle,
            json,
        }) => {
            let c = load_config().capture;
            let format = format.unwrap_or_else(|| c.format.clone());
            let quality = quality.unwrap_or(c.quality);
            // Issue #6: a bad format (also one from Settings) fails before
            // the delay, the overlay and the capture, not after.
            pixtray_capture::ExportFormat::parse(&format, quality)?;
            let name_pattern = name_pattern
                .or_else(|| (!c.name_pattern.is_empty()).then(|| c.name_pattern.clone()));
            let (out, dir) = match out {
                Some(o) => (Some(o), dir),
                None if !c.folder.is_empty() => (Some(std::path::PathBuf::from(&c.folder)), true),
                None => (None, dir),
            };
            let args = CaptureArgs {
                kind: &kind,
                delay_secs: delay.unwrap_or(c.delay_s),
                out,
                out_is_dir: dir,
                format: &format,
                quality,
                name_pattern: name_pattern.as_deref(),
                metadata: !no_metadata,
                optimize,
                bundle,
                profile: profile.as_deref(),
            };
            if let Some(q) = window {
                if bundle {
                    bail!("--bundle cannot be combined with --window: use --out-bundle");
                }
                return run_capture_window(&q, wait_stable, out_bundle.as_deref(), json, &args);
            }
            run_capture(&args)
        }
        Some(Command::Bundle {
            action,
            file,
            action_flag,
            name,
        }) => run_bundle(
            action_flag.as_deref().unwrap_or(&action),
            file.as_deref(),
            name.as_deref(),
        ),
        Some(Command::Ui { page, select }) => run_ui(&page, select.as_deref()),
        Some(Command::Settings { tab }) => run_ui(tab.as_deref().unwrap_or("general"), None),
        Some(Command::Connect {
            client,
            write,
            test,
        }) => run_connect(client.as_deref(), write, test),
        Some(Command::Pin { image, at }) => {
            let mut it = at
                .split(',')
                .map(|v| v.trim().parse::<i32>().unwrap_or(100));
            let at = (it.next().unwrap_or(100), it.next().unwrap_or(100));
            #[cfg(target_os = "windows")]
            return pixtray_app::pin::run(&image, at).map_err(anyhow::Error::msg);
            #[cfg(not(target_os = "windows"))]
            {
                let _ = (image, at);
                bail!("pinning is Windows-only for now")
            }
        }
        Some(Command::Consent { answer }) => {
            #[cfg(target_os = "windows")]
            {
                let _ = answer;
                pixtray_app::consent_ui::run().map_err(anyhow::Error::msg)
            }
            #[cfg(not(target_os = "windows"))]
            {
                pixtray_app::consent_linux::run_cli(answer.as_deref()).map_err(anyhow::Error::msg)
            }
        }
        Some(Command::Record {
            kind,
            area,
            profile,
            max_secs,
            stop_file,
            agent,
            audio,
        }) => run_record(
            &kind,
            &area,
            profile.as_deref(),
            &RecordFlags {
                max_secs,
                stop_file,
                agent,
                audio,
            },
        ),
        Some(Command::Edit { image, origin }) => {
            let mut it = origin
                .split(',')
                .map(|v| v.trim().parse::<i32>().unwrap_or(0));
            let origin = (it.next().unwrap_or(0), it.next().unwrap_or(0));
            {
                let args = pixtray_app::editor::EditorArgs { image, origin };
                #[cfg(target_os = "windows")]
                let r = pixtray_app::studio::run(args);
                #[cfg(not(target_os = "windows"))]
                let r = pixtray_app::editor::run(args);
                r
            }
            .map_err(anyhow::Error::msg)
        }
        Some(Command::Watch {
            window,
            on_file_change,
            on_window_change,
            debounce,
            keep,
            no_wait,
        }) => run_watch(&WatchArgs {
            window,
            dir: on_file_change,
            on_window: on_window_change,
            debounce: std::time::Duration::from_millis(debounce),
            keep: keep.max(1),
            wait: !no_wait,
        }),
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
    profile: Option<&'a str>,
}

/// Current config (defaults when unreadable).
fn load_config() -> pixtray_core::Config {
    pixtray_store::default_root()
        .ok()
        .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
        .map(|(c, _)| c.get())
        .unwrap_or_default()
}

/// `pixtray connect` (M11): print the setup for every client, or write /
/// test one.
fn run_connect(client: Option<&str>, write: bool, test: bool) -> Result<()> {
    let exe = std::env::current_exe()?;
    let all = pixtray_app::connect::clients(&exe);
    let Some(id) = client else {
        for c in &all {
            let how = match &c.kind {
                pixtray_app::connect::Kind::Command => c.command.clone(),
                pixtray_app::connect::Kind::JsonMcpServers(p)
                | pixtray_app::connect::Kind::VsCodeMcp(p)
                | pixtray_app::connect::Kind::CodexToml(p) => {
                    if c.command.is_empty() {
                        pixtray_app::i18n::tf("--write: {}", &[&p.display()])
                    } else {
                        pixtray_app::i18n::tf("{}  (or --write: {})", &[&c.command, &p.display()])
                    }
                }
            };
            println!("{:<15} {how}", c.id);
        }
        if test {
            let n = pixtray_app::connect::test_server(&exe).map_err(anyhow::Error::msg)?;
            println!(
                "{}",
                pixtray_app::i18n::tf("test: pixtray mcp answers, {} tools", &[&n])
            );
        }
        return Ok(());
    };
    let c = all
        .iter()
        .find(|c| c.id == id)
        .with_context(|| pixtray_app::i18n::tf("unknown client {}", &[&format!("{id:?}")]))?;
    println!("{}: {}", c.name, c.doc);
    if !c.command.is_empty() {
        println!("{}", pixtray_app::i18n::tf("command: {}", &[&c.command]));
    }
    if write {
        let plan = pixtray_app::connect::plan(c, &exe).map_err(anyhow::Error::msg)?;
        println!(
            "{}",
            pixtray_app::i18n::tf("file: {}", &[&plan.path.display()])
        );
        print!("{}", pixtray_app::connect::diff(&plan.before, &plan.after));
        pixtray_app::connect::apply(&plan).map_err(anyhow::Error::msg)?;
        if let Some(b) = &plan.backup {
            println!("{}", pixtray_app::i18n::tf("backup: {}", &[&b.display()]));
        }
        println!("{}", pixtray_app::i18n::t("written."));
    }
    if test {
        let n = pixtray_app::connect::test_server(&exe).map_err(anyhow::Error::msg)?;
        println!(
            "{}",
            pixtray_app::i18n::tf("test: pixtray mcp answers, {} tools", &[&n])
        );
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn run_capture(args: &CaptureArgs<'_>) -> Result<()> {
    use std::time::Duration;

    use pixtray_capture::{CaptureKind, CaptureTarget, ExportMeta};

    let kind = match args.kind {
        "region" => CaptureKind::Region,
        "window" => CaptureKind::Window,
        "display" | "screen" => CaptureKind::Display,
        "all" => CaptureKind::AllDisplays,
        other => bail!("unknown capture kind {other:?}: region|window|display|all"),
    };
    let delay = Duration::from_secs(args.delay_secs);
    let backend = pixtray_app::capture::default_backend();

    // C10: a pinned capture opens on screen once it is saved.
    let mut pin_after: Option<(i32, i32)> = None;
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
            match pixtray_app::capture::interactive(backend.as_ref(), delay)? {
                None => {
                    eprintln!("capture cancelled");
                    return Ok(());
                }
                Some(pixtray_app::capture::Picked::Image(t, f)) => (t, f),
                Some(pixtray_app::capture::Picked::Record(area, kind)) => {
                    return record_in_child(area, kind, args.profile);
                }
                Some(pixtray_app::capture::Picked::Info(text)) => {
                    // Colour or measurement, already on the clipboard.
                    println!("info: {text}");
                    return Ok(());
                }
                Some(pixtray_app::capture::Picked::Pin(t, f)) => {
                    pin_after = Some(f.origin);
                    (t, f)
                }
            }
        }
        other => bail!("kind {other:?} is not supported yet"),
    };
    report_integrity(
        &frame,
        match &target {
            CaptureTarget::Window(h) => Some(*h),
            _ => None,
        },
    );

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

    if args.bundle {
        return append_to_active_bundle(&frame, args.kind, win.as_ref(), &meta);
    }

    let path = save_frame(&frame, &meta, args)?;

    // Best-effort history row (F5): store errors never lose the file.
    catalog_capture(&frame, win.as_ref(), &path);

    println!("{}", path.display());
    if let Some((x, y)) = pin_after {
        // Detached and without our pipes: the tray waits for this process.
        let exe = std::env::current_exe()?;
        #[cfg(target_os = "windows")]
        pixtray_app::spawn_detached(
            &exe,
            &[
                "pin",
                &path.display().to_string(),
                "--at",
                &format!("{x},{y}"),
            ],
        )?;
        #[cfg(not(target_os = "windows"))]
        let _ = (exe, x, y);
        return Ok(());
    }

    // H2: named post-capture pipeline (tray passes its active profile).
    if let Some(name) = args.profile {
        run_profile_pipeline(&frame, &path, name);
    }
    Ok(())
}

/// The overlay picked GIF / Video: record in a fresh process (this one
/// already used its window loop for the overlay) and pass its output on.
fn record_in_child(
    area: pixtray_media::Area,
    kind: pixtray_media::MediaKind,
    profile: Option<&str>,
) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut cmd = pixtray_app::child(&exe);
    cmd.args([
        "record",
        "--kind",
        if kind == pixtray_media::MediaKind::Gif {
            "gif"
        } else {
            "video"
        },
        "--area",
        &format!("{},{},{},{}", area.x, area.y, area.w, area.h),
    ]);
    if let Some(p) = profile {
        cmd.args(["--profile", p]);
    }
    let out = cmd.output()?;
    print!("{}", String::from_utf8_lossy(&out.stdout));
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// `pixtray record`: recording UI, then the file goes to the history and
/// the clipboard like a screenshot; prints its path.
/// Extra `pixtray record` options (agent recordings, M10).
struct RecordFlags {
    max_secs: Option<u64>,
    stop_file: Option<PathBuf>,
    agent: Option<String>,
    audio: bool,
}

#[cfg(not(target_os = "windows"))]
fn run_record(kind: &str, area: &str, profile: Option<&str>, flags: &RecordFlags) -> Result<()> {
    let _ = (
        kind,
        area,
        profile,
        flags.max_secs,
        flags.stop_file.as_ref(),
        flags.agent.as_ref(),
        flags.audio,
    );
    bail!("recording is Windows-only for now")
}

#[cfg(target_os = "windows")]
#[allow(clippy::many_single_char_names)]
fn run_record(kind: &str, area: &str, profile: Option<&str>, flags: &RecordFlags) -> Result<()> {
    let kind = match kind {
        "gif" => pixtray_media::MediaKind::Gif,
        "video" | "mp4" => pixtray_media::MediaKind::Mp4,
        other => bail!("unknown recording kind {other:?}: gif|video"),
    };
    let n: Vec<i64> = area
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    let [x, y, w, h] = n[..] else {
        bail!("--area takes x,y,w,h");
    };
    let area = pixtray_media::Area {
        x: i32::try_from(x)?,
        y: i32::try_from(y)?,
        w: u32::try_from(w)?,
        h: u32::try_from(h)?,
    };
    let store = pixtray_store::Store::open_default()?;
    let path = store.captures_dir().join(format!(
        "recording-{}.{}",
        pixtray_store::Store::new_id(),
        kind.ext()
    ));
    #[cfg(target_os = "windows")]
    let rec = pixtray_app::recorder::run(
        area,
        kind,
        &path,
        &pixtray_app::recorder::RecordOpts {
            max: flags.max_secs.map(std::time::Duration::from_secs),
            stop_file: flags.stop_file.clone(),
            agent: flags.agent.clone(),
            // The user's own recordings follow the setting; an agent's only
            // when it asked and the user allowed it (#27).
            audio: flags.agent.is_none() || flags.audio,
        },
    )
    .map_err(anyhow::Error::msg)?;
    #[cfg(not(target_os = "windows"))]
    let rec: pixtray_media::Recording = {
        let _ = (area, &path, flags);
        bail!("recording is Windows-only for now");
    };
    let id = store.insert_capture(&pixtray_store::NewCapture {
        kind: if kind == pixtray_media::MediaKind::Gif {
            pixtray_store::CaptureKind::Gif
        } else {
            pixtray_store::CaptureKind::Video
        },
        path: rec.path.clone(),
        w: Some(rec.w),
        h: Some(rec.h),
        size_bytes: std::fs::metadata(&rec.path).ok().map(|m| m.len()),
        sha256: pixtray_store::Store::sha256_file(&rec.path).ok(),
        source: flags
            .agent
            .as_ref()
            .map_or(pixtray_store::Source::User, |c| {
                pixtray_store::Source::Agent(c.clone())
            }),
        ..Default::default()
    })?;
    if flags.agent.is_some() {
        // For the agent: no clipboard, a JSON line on stdout.
        println!(
            "{}",
            serde_json::json!({
                "capture_id": id,
                "path": rec.path.display().to_string(),
                "duration_ms": u64::try_from(rec.duration.as_millis()).unwrap_or(u64::MAX),
                "frames": rec.frames,
                "w": rec.w,
                "h": rec.h,
            })
        );
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        let agent = profile.is_some_and(|p| p == "agent");
        let fmt = pixtray_store::default_root()
            .ok()
            .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
            .map(|(c, _)| pixtray_app::hotkeys::RefFormat::parse(&c.get().shortcuts.agent_ref))
            .unwrap_or_default();
        let files = [rec.path.as_path()];
        let _ = if agent {
            pixtray_app::clipboard_files::copy_file_and_text(
                &files,
                &pixtray_app::hotkeys::format_ref(&rec.path, fmt),
            )
        } else {
            pixtray_app::clipboard_files::copy_files(&files)
        };
    }
    #[cfg(not(target_os = "windows"))]
    let _ = profile;
    println!("{}", rec.path.display());
    Ok(())
}

/// Bundle directory for `--out-bundle`: `current` (the active one, made
/// if none), `new`, or a bundle id.
fn bundle_for(which: &str) -> Result<std::path::PathBuf> {
    let root = pixtray_store::default_root()?;
    let make = |root: &Path| -> Result<std::path::PathBuf> {
        let id = pixtray_store::Store::new_id();
        let b = pixtray_bundle::Bundle::create(root, &id, None).map_err(anyhow::Error::msg)?;
        pixtray_bundle::set_active(root, Some(b.dir())).map_err(anyhow::Error::msg)?;
        Ok(b.dir().to_path_buf())
    };
    match which {
        "current" => pixtray_bundle::active(&root).map_or_else(|| make(&root), Ok),
        "new" => make(&root),
        id => {
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                bail!("bundle id {id:?}: letters, digits and dashes only");
            }
            let d = root.join("bundles").join(id);
            if !d.join("manifest.json").exists() {
                bail!("no bundle {id}");
            }
            Ok(d)
        }
    }
}

/// Add a captured frame to a bundle; returns the new item's file path.
fn add_frame(
    dir: &Path,
    frame: &pixtray_capture::Frame,
    win: &pixtray_capture::WindowInfo,
) -> Result<std::path::PathBuf> {
    let mut b = pixtray_bundle::Bundle::open(dir).map_err(anyhow::Error::msg)?;
    let png = pixtray_capture::frame_to_png(frame)?;
    b.add_item(
        &png,
        pixtray_bundle::Item {
            kind: "window".into(),
            w: frame.w,
            h: frame.h,
            scale: frame.scale,
            window_title: Some(win.title.clone()),
            window_process: Some(win.process.clone()),
            captured_ms: pixtray_store::Store::now_ms(),
            ..Default::default()
        },
    )
    .map_err(anyhow::Error::msg)?;
    let file = b
        .manifest()
        .items
        .last()
        .map(|i| i.file.clone())
        .unwrap_or_default();
    Ok(dir.join(file))
}

/// `pixtray capture --window` (M13): no overlay, scriptable.
/// C8: never hand over a capture that may not show the screen without
/// saying so. Warnings go to stderr (stdout carries the path); the
/// `pixtray-check:` line is what the tray turns into a toast.
fn report_integrity(
    frame: &pixtray_capture::Frame,
    window: Option<u64>,
) -> pixtray_capture::Integrity {
    let i = pixtray_capture::check(frame, window);
    for w in &i.warnings {
        eprintln!("warning: {w}");
    }
    if i.protected_content {
        eprintln!("pixtray-check: protected");
    } else if i.blank.is_some() {
        eprintln!("pixtray-check: blank");
    }
    i
}

/// Encode and write a capture where the export flags say (`--out`,
/// `--dir`, the Settings folder, or the captures folder), in the chosen
/// format and naming template.
fn save_frame(
    frame: &pixtray_capture::Frame,
    meta: &pixtray_capture::ExportMeta,
    args: &CaptureArgs<'_>,
) -> Result<std::path::PathBuf> {
    let opts = pixtray_capture::ExportOpts {
        format: pixtray_capture::ExportFormat::parse(args.format, args.quality)?,
        metadata: args.metadata,
        optimize_png: args.optimize,
    };
    Ok(match (&args.out, args.out_is_dir) {
        (Some(p), true) => pixtray_capture::export(frame, p, args.name_pattern, &opts, meta)?,
        (Some(p), false) => {
            let bytes = pixtray_capture::encode(frame, &opts, meta)?;
            std::fs::write(p, &bytes).with_context(|| format!("write {}", p.display()))?;
            p.clone()
        }
        (None, _) => {
            let store = pixtray_store::Store::open_default()?;
            pixtray_capture::export(frame, &store.captures_dir(), args.name_pattern, &opts, meta)?
        }
    })
}

fn run_capture_window(
    query: &str,
    wait: bool,
    out_bundle: Option<&str>,
    json: bool,
    args: &CaptureArgs<'_>,
) -> Result<()> {
    let Some(w) = pixtray_app::script::find_window(query) else {
        // Issue #5: a minimized match is not "no match".
        if let Some(m) = pixtray_app::script::find_minimized_window(query) {
            bail!(
                "window {:?} ({}) is minimized: restore it, then capture again",
                m.title,
                m.process
            );
        }
        bail!("no visible window matches {query:?}");
    };
    let stable = !wait || pixtray_app::script::wait_stable(&w, std::time::Duration::from_secs(5));
    let frame = pixtray_app::script::capture_window(&w)?;
    let integrity = report_integrity(&frame, Some(w.hwnd));
    let (path, bundle) = if let Some(which) = out_bundle {
        let dir = bundle_for(which)?;
        (add_frame(&dir, &frame, &w)?, Some(dir))
    } else {
        let meta = pixtray_capture::ExportMeta {
            id: pixtray_store::Store::new_id(),
            kind: "window".into(),
            created_ms: pixtray_store::Store::now_ms(),
            app: w.process.clone(),
            title: w.title.clone(),
        };
        // Issue #4: --out, --dir, --format, --quality, --name-pattern,
        // --no-metadata and --optimize apply here too.
        let p = save_frame(&frame, &meta, args)?;
        catalog_capture(&frame, Some(&w), &p);
        (p, None)
    };
    if json {
        println!(
            "{}",
            serde_json::json!({
                "path": path.display().to_string(),
                "bundle_dir": bundle.map(|b| b.display().to_string()),
                "w": frame.w,
                "h": frame.h,
                "stable": stable,
                "window": {"process": w.process, "title": w.title},
                "protected_content": integrity.protected_content,
                "blank": integrity.blank,
                "hdr": integrity.hdr_tone_mapped,
                "warnings": integrity.warnings,
            })
        );
    } else {
        println!("{}", path.display());
    }
    Ok(())
}

/// `pixtray watch` options.
struct WatchArgs {
    window: String,
    dir: Option<std::path::PathBuf>,
    on_window: bool,
    debounce: std::time::Duration,
    keep: usize,
    wait: bool,
}

/// `pixtray watch` (M13): capture the window into a rotating bundle after
/// each rebuild (files changed under a folder, or the window recreated).
/// One JSON line per capture on stdout; runs until stopped.
#[allow(clippy::too_many_lines)]
fn run_watch(a: &WatchArgs) -> Result<()> {
    use std::time::{Duration, Instant};

    if a.dir.is_none() && !a.on_window {
        bail!("give --on-file-change <folder> and / or --on-window-change");
    }
    let root = pixtray_store::default_root()?;
    let id = pixtray_app::script::watch_id(&a.window);
    let dir = root.join("bundles").join(&id);
    if !dir.join("manifest.json").exists() {
        let mut b =
            pixtray_bundle::Bundle::create(&root, &id, Some(&format!("watch: {}", a.window)))
                .map_err(anyhow::Error::msg)?;
        b.set_source("watch").map_err(anyhow::Error::msg)?;
    }
    let mut st = pixtray_app::script::WatchState {
        watch_id: id.clone(),
        window: a.window.clone(),
        trigger: a
            .dir
            .as_ref()
            .map_or_else(|| "window".to_string(), |d| format!("file:{}", d.display())),
        bundle_dir: dir.clone(),
        pid: std::process::id(),
        updated_ms: pixtray_store::Store::now_ms(),
        ..Default::default()
    };
    let _ = pixtray_app::script::save_watch(&root, &st);

    // File events arrive on a channel; the window is polled.
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let _watcher = match &a.dir {
        Some(d) => {
            use notify::Watcher as _;
            let tx = tx.clone();
            let mut w = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
                if ev.is_ok_and(|e| !e.kind.is_access()) {
                    let _ = tx.send(());
                }
            })?;
            w.watch(d, notify::RecursiveMode::Recursive)
                .with_context(|| format!("watch {}", d.display()))?;
            Some(w)
        }
        None => None,
    };
    let shot = |st: &mut pixtray_app::script::WatchState| -> Result<()> {
        // A rebuilt app can take a moment to show its window again.
        let t0 = Instant::now();
        let w = loop {
            if let Some(w) = pixtray_app::script::find_window(&a.window) {
                break w;
            }
            if t0.elapsed() > Duration::from_secs(15) {
                bail!("window {:?} did not come back", a.window);
            }
            std::thread::sleep(Duration::from_millis(250));
        };
        let stable = !a.wait || pixtray_app::script::wait_stable(&w, Duration::from_secs(8));
        let frame = pixtray_app::script::capture_window(&w)?;
        let path = add_frame(&dir, &frame, &w)?;
        let mut b = pixtray_bundle::Bundle::open(&dir).map_err(anyhow::Error::msg)?;
        b.retain_last(a.keep).map_err(anyhow::Error::msg)?;
        st.latest = Some(path.clone());
        st.latest_ms = pixtray_store::Store::now_ms();
        st.updated_ms = st.latest_ms;
        st.process.clone_from(&w.process);
        st.title.clone_from(&w.title);
        st.count += 1;
        let _ = pixtray_app::script::save_watch(&root, st);
        println!(
            "{}",
            serde_json::json!({
                "watch_id": st.watch_id,
                "path": path.display().to_string(),
                "count": st.count,
                "stable": stable,
                "w": frame.w,
                "h": frame.h,
            })
        );
        Ok(())
    };
    let report = |r: Result<()>| {
        if let Err(e) = r {
            eprintln!("pixtray watch: {e}");
        }
    };
    report(shot(&mut st));
    let key =
        |w: &Option<pixtray_capture::WindowInfo>| w.as_ref().map(|w| (w.hwnd, w.title.clone()));
    let mut last_win = key(&pixtray_app::script::find_window(&a.window));
    loop {
        let mut fire = rx.recv_timeout(Duration::from_millis(500)).is_ok();
        if a.on_window {
            let now = key(&pixtray_app::script::find_window(&a.window));
            if now.is_some() && now != last_win {
                fire = true;
            }
            last_win = now;
        }
        if !fire {
            continue;
        }
        // Debounce: wait for a quiet period (builds write many files).
        let mut quiet = Instant::now();
        while quiet.elapsed() < a.debounce {
            if rx.recv_timeout(Duration::from_millis(50)).is_ok() {
                quiet = Instant::now();
            }
        }
        report(shot(&mut st));
        last_win = key(&pixtray_app::script::find_window(&a.window));
    }
}

/// U1/U2 window; the classic egui settings off Windows / without `WebView2`.
/// Pages of the `PixTray` window (`web/app.html` PAGES), plus the old
/// settings tab names it still maps (`SETTINGS_ALIASES`). Anything else is
/// refused instead of opening the gallery (issue #38).
const UI_PAGES: [&str; 13] = [
    "captures",
    "bundles",
    "general",
    "capture",
    "shortcuts",
    "profile",
    "agents",
    "security",
    "storage",
    "about",
    "clipboard",
    "video",
    "history",
];

fn run_ui(page: &str, select: Option<&Path>) -> Result<()> {
    #[cfg(target_os = "windows")]
    return pixtray_app::webui::run(page, select).map_err(anyhow::Error::msg);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = select;
        pixtray_app::settings::run(Some(page)).map_err(anyhow::Error::msg)
    }
}

/// Insert the exported capture into the catalog (F5); best-effort.
fn catalog_capture(
    frame: &pixtray_capture::Frame,
    win: Option<&pixtray_capture::WindowInfo>,
    path: &Path,
) {
    if let Ok(store) = pixtray_store::Store::open_default() {
        let rel = path
            .strip_prefix(store.root())
            .unwrap_or(path)
            .to_path_buf();
        let _ = store.insert_capture(&pixtray_store::NewCapture {
            kind: pixtray_store::CaptureKind::Image,
            path: rel,
            w: Some(frame.w),
            h: Some(frame.h),
            scale: Some(frame.scale),
            window_title: win.map(|w| w.title.clone()),
            window_process: win.map(|w| w.process.clone()),
            window_pid: win.map(|w| w.pid),
            window_hwnd: win.map(|w| w.hwnd),
            sha256: pixtray_store::Store::sha256_file(path).ok(),
            ..Default::default()
        });
    }
}

/// H2: dispatch the exported capture to the named profile pipeline.
/// `auto` resolves against the window you are back in (the terminal
/// when run from a shell).
fn run_profile_pipeline(frame: &pixtray_capture::Frame, path: &Path, name: &str) {
    let cfg = pixtray_store::default_root()
        .ok()
        .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
        .map(|(c, _)| c.get());
    let ref_fmt = cfg
        .as_ref()
        .map(|c| pixtray_app::hotkeys::RefFormat::parse(&c.shortcuts.agent_ref))
        .unwrap_or_default();
    let apps = cfg.map(|c| c.profile.auto_agent_apps).unwrap_or_default();
    #[cfg(target_os = "windows")]
    let came_from = pixtray_app::win_focus::user_app().map(|(_, exe)| exe);
    #[cfg(not(target_os = "windows"))]
    let came_from: Option<String> = None;
    let profile = pixtray_app::hotkeys::Profile::parse(name).resolve(came_from.as_deref(), &apps);
    pixtray_app::hotkeys::run_profile(profile, frame, path, ref_fmt);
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
fn run_bundle(action: &str, file: Option<&Path>, name: Option<&str>) -> Result<()> {
    let root = pixtray_store::default_root()?;
    match action {
        "path" => match pixtray_bundle::active(&root) {
            Some(d) => println!("{}", d.display()),
            None => bail!("no active bundle session"),
        },
        "add" => {
            let f = file.context("bundle add needs an image file")?;
            let dir = pixtray_bundle::active(&root).context("no active bundle session")?;
            let img = image::open(f).with_context(|| format!("read {}", f.display()))?;
            let (w, h) = (img.width(), img.height());
            let mut png = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
            let mut b = pixtray_bundle::Bundle::open(&dir).map_err(anyhow::Error::msg)?;
            b.add_item(
                &png,
                pixtray_bundle::Item {
                    kind: "file".into(),
                    w,
                    h,
                    scale: 1.0,
                    captured_ms: pixtray_store::Store::now_ms(),
                    ..Default::default()
                },
            )
            .map_err(anyhow::Error::msg)?;
            println!("{} ({} items)", dir.display(), b.manifest().items.len());
        }
        "new" => {
            if let Some(d) = pixtray_bundle::active(&root) {
                bail!("a bundle session is already active: {}", d.display());
            }
            let id = pixtray_store::Store::new_id();
            let b = pixtray_bundle::Bundle::create(&root, &id, name).map_err(anyhow::Error::msg)?;
            pixtray_bundle::set_active(&root, Some(b.dir())).map_err(anyhow::Error::msg)?;
            println!("{}", b.dir().display());
        }
        "seal" | "done" => {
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
        other => bail!("unknown bundle action {other:?}: new|add|done|path|status"),
    }
    Ok(())
}
