//! Local diagnostics: rolling log files and a local crash handler (F6).
//!
//! Zero telemetry: nothing here ever leaves the machine. Log lines must
//! never contain capture pixels or OCR text - only ids, paths, counts and
//! error strings (acceptance criterion checked in S5).

use std::io::Write;
use std::path::Path;
use std::time::SystemTime;

/// Keeps the non-blocking log writer alive; dropping it flushes and stops
/// the writer thread. Bind it for the process lifetime (`let _guard`).
pub struct LogGuard(pub tracing_appender::non_blocking::WorkerGuard);

/// Initialise `tracing` to daily-rotating files `<dir>/pixtray.<date>.log`.
///
/// `level` accepts `error|warn|info|debug|trace` or a full
/// `tracing_subscriber` filter directive; an invalid value falls back to
/// `info`. `RUST_LOG` wins when set, so developers can override without
/// touching the config. Safe to call once: a second call is a no-op rather
/// than a panic (e.g. helper spawned inside a process that already logs).
pub fn init(dir: &Path, level: &str) -> std::io::Result<LogGuard> {
    std::fs::create_dir_all(dir)?;
    let file_appender = tracing_appender::rolling::daily(dir, "pixtray.log");
    let (writer, guard) = tracing_appender::non_blocking(file_appender);
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .or_else(|_| tracing_subscriber::EnvFilter::try_new(level))
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_env_filter(filter)
        .with_ansi(false)
        .try_init()
        .ok();
    Ok(LogGuard(guard))
}

/// Install a panic hook that writes `<crash_dir>/crash-<epoch_ms>.txt`
/// (panic message, location, backtrace) then chains to the previous hook.
/// Local-only "crash handler": no upload, no minidump dependency.
/// A real minidump can be added later if field reports demand it.
pub fn install_crash_handler(crash_dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(crash_dir)?;
    let dir = crash_dir.to_path_buf();
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = dir.join(format!("crash-{ms}.txt"));
        if let Ok(mut f) = std::fs::File::create(&path) {
            let payload = info
                .payload()
                .downcast_ref::<&str>()
                .copied()
                .unwrap_or_else(|| {
                    info.payload()
                        .downcast_ref::<String>()
                        .map_or("<unknown>", String::as_str)
                });
            let _ = writeln!(f, "pixtray panic: {payload}");
            if let Some(loc) = info.location() {
                let _ = writeln!(
                    f,
                    "location: {}:{}:{}",
                    loc.file(),
                    loc.line(),
                    loc.column()
                );
            }
            let _ = writeln!(
                f,
                "backtrace:\n{}",
                std::backtrace::Backtrace::force_capture()
            );
        }
        prev_hook(info);
    }));
    Ok(())
}

/// Open a directory in the OS file browser - backs the "Ouvrir les logs"
/// button in Settings/tray (H5/U5).
pub fn open_in_file_browser(dir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(dir);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(dir);
        c
    };
    #[cfg(all(target_family = "unix", not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(dir);
        c
    };
    cmd.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_handler_writes_a_report() {
        let dir = tempfile::tempdir().expect("tmp");
        let crash_dir = dir.path().join("crashes");
        install_crash_handler(&crash_dir).expect("install");
        let _ = std::panic::catch_unwind(|| std::panic::panic_any("test-crash-report"));
        let entries: Vec<_> = std::fs::read_dir(&crash_dir).expect("list").collect();
        assert_eq!(entries.len(), 1, "one crash report written");
        let content =
            std::fs::read_to_string(entries[0].as_ref().expect("entry").path()).expect("read");
        assert!(content.contains("test-crash-report"));
        assert!(content.contains("backtrace:"));
    }
}
