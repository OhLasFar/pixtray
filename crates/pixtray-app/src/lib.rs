//! Tray application and GUI shell.
//!
//! The GUI framework is decided by the F3 spike (ADR-001): Tauri 2 or a
//! native stack (egui / iced / Slint). `run` is the entry point used by the
//! `pixtray` binary when invoked without arguments.

use pixtray_core::Result;

/// Run the tray application.
///
/// Currently a placeholder that returns an explicit error until the F3 GUI
/// spike lands; the process model (single instance, named mutex) is task F2.
pub fn run() -> Result<()> {
    tracing::info!("pixtray app requested; GUI shell lands with the F3 spike");
    Err(pixtray_core::Error::Config(
        "GUI shell not implemented yet (pending ADR-001)".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_reports_unimplemented() {
        assert!(run().is_err());
    }
}
