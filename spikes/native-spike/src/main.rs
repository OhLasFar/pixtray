//! Prototype B for the F3 spike: all-native stack (egui/eframe).
//!
//! Mock of the PixTray settings window plus a real trigger path into the
//! shared native overlay (`overlay-common`): UI button, `Ctrl+Shift+F10`
//! global hotkey, and `--self-test-overlay` for scripted measurement.

use std::time::{Duration, Instant};

fn main() -> eframe::Result<()> {
    let t_start = Instant::now();

    if std::env::args().any(|a| a == "--self-test-overlay") {
        overlay_common::self_test(5, Duration::from_millis(700));
        return Ok(());
    }

    // Ctrl+Shift+F10 -> native overlay, same path the real app will use.
    let _hotkey = overlay_common::register_hotkey(|| {
        let t0 = Instant::now();
        std::thread::spawn(move || {
            let _ = overlay_common::run_overlay(t0, None, "hotkey");
        });
    })
    .map_err(|e| eprintln!("hotkey registration failed: {e}"))
    .ok();

    eframe::run_native(
        "PixTray spike - native (egui)",
        eframe::NativeOptions::default(),
        Box::new(move |_| Ok(Box::new(App::new(t_start)))),
    )
}

struct App {
    t_start: Instant,
    ready_logged: bool,
    section: Section,
    mcp_enabled: bool,
    http_enabled: bool,
    retention_days: u32,
    delay_secs: f32,
    fps_probe: bool,
    probe_frames: u64,
    probe_start: Option<Instant>,
    fps_display: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Capture,
    Annotate,
    Shortcuts,
    Mcp,
    Security,
}

impl App {
    fn new(t_start: Instant) -> Self {
        Self {
            t_start,
            ready_logged: false,
            section: Section::Mcp,
            mcp_enabled: false,
            http_enabled: false,
            retention_days: 30,
            delay_secs: 0.0,
            // FPS probe auto-starts so the bench script can read NATIVE_FPS.
            fps_probe: true,
            probe_frames: 0,
            probe_start: Some(Instant::now()),
            fps_display: 0.0,
        }
    }

    fn spawn_overlay(&self) {
        let t0 = Instant::now();
        std::thread::spawn(move || {
            let _ = overlay_common::run_overlay(t0, None, "button");
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.ready_logged {
            self.ready_logged = true;
            println!("APP_READY native ms={:.1}", self.t_start.elapsed().as_secs_f64() * 1000.0);
        }

        egui::Panel::left("sections").show(ui, |ui| {
            ui.heading("PixTray");
            for (label, s) in [
                ("Capture", Section::Capture),
                ("Annoter", Section::Annotate),
                ("Raccourcis", Section::Shortcuts),
                ("MCP", Section::Mcp),
                ("Sécurité", Section::Security),
            ] {
                ui.selectable_value(&mut self.section, s, label);
            }
        });

        egui::CentralPanel::default().show(ui, |ui| {
            match self.section {
                Section::Capture => {
                    ui.heading("Capture");
                    ui.add(egui::Slider::new(&mut self.delay_secs, 0.0..=10.0).text("délai (s)"));
                    if ui.button("Simuler la capture de région").clicked() {
                        self.spawn_overlay();
                    }
                    ui.label("ou Ctrl+Shift+F10 (hotkey global)");
                }
                Section::Mcp => {
                    ui.heading("MCP");
                    ui.checkbox(&mut self.mcp_enabled, "Activer le serveur MCP (OFF par défaut)");
                    ui.checkbox(&mut self.http_enabled, "HTTP local 127.0.0.1 (OFF par défaut)");
                }
                Section::Security => {
                    ui.heading("Sécurité");
                    ui.add(egui::Slider::new(&mut self.retention_days, 1..=365).text("rétention (jours)"));
                    ui.label("Allowlist / denylist de fenêtres");
                }
                _ => {
                    ui.heading("Section de démo");
                    ui.label("Contenu factice pour comparer le rendu.");
                }
            }

            ui.separator();
            if ui.button("Sonde FPS (3 s, repaint continu)").clicked() {
                self.fps_probe = true;
                self.probe_frames = 0;
                self.probe_start = Some(Instant::now());
            }
            ui.label(format!("FPS mesuré : {:.0}", self.fps_display));
        });

        if self.fps_probe {
            self.probe_frames += 1;
            if let Some(start) = self.probe_start {
                let elapsed = start.elapsed();
                if elapsed >= Duration::from_secs(3) {
                    self.fps_display = self.probe_frames as f64 / elapsed.as_secs_f64();
                    self.fps_probe = false;
                    println!("NATIVE_FPS {:.1}", self.fps_display);
                } else {
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}
