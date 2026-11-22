//! Settings window (U1), egui (ADR-001). Its own process
//! (`pixtray settings`), like the editor, so the tray loop never blocks.
//!
//! Every change is written to `config.toml` immediately; the app re-reads
//! the file on each use, so settings apply without a restart (except the
//! global hotkey registration, flagged in the UI). MCP stays OFF until the
//! user flips it here or in the tray menu.

#[cfg(target_os = "windows")]
pub use imp::run;

/// Off-Windows: no Settings window in the MVP.
#[cfg(not(target_os = "windows"))]
pub fn run(_tab: Option<&str>) -> Result<(), String> {
    Err("Settings window is Windows-only for MVP; edit config.toml".into())
}

#[cfg(target_os = "windows")]
// Slider values are small (GiB, days): float casts are exact enough.
#[allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
mod imp {
    use std::path::PathBuf;
    use std::sync::mpsc::{Receiver, channel};

    use eframe::egui;
    use pixtray_core::{Config, ConfigHandle, ZoneRule};

    use crate::connect;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Tab {
        General,
        Capture,
        Shortcuts,
        Clipboard,
        Bundles,
        Agents,
        Security,
        Video,
        Storage,
        About,
    }

    const TABS: [(Tab, &str, &str); 10] = [
        (Tab::General, "general", "Général"),
        (Tab::Capture, "capture", "Capture"),
        (Tab::Shortcuts, "shortcuts", "Raccourcis"),
        (Tab::Clipboard, "clipboard", "Presse-papiers & agent"),
        (Tab::Bundles, "bundles", "Bundles"),
        (Tab::Agents, "agents", "Agents (MCP)"),
        (Tab::Security, "security", "Sécurité & vie privée"),
        (Tab::Video, "video", "Vidéo / GIF"),
        (Tab::Storage, "storage", "Stockage"),
        (Tab::About, "about", "À propos"),
    ];

    /// Searchable labels per tab (search box, U1).
    const KEYWORDS: [(Tab, &str); 10] = [
        (Tab::General, "démarrage windows langue thème clair sombre"),
        (
            Tab::Capture,
            "curseur délai minuteur format png jpeg webp qualité dossier nommage",
        ),
        (
            Tab::Shortcuts,
            "raccourci impr écran printscreen touche kill switch",
        ),
        (
            Tab::Clipboard,
            "presse-papiers référence chemin markdown wsl uri profil amis agent annoter",
        ),
        (Tab::Bundles, "bundle session dossier"),
        (
            Tab::Agents,
            "mcp agent claude codex cursor gemini grok connecter tester confirmation quota http",
        ),
        (
            Tab::Security,
            "sécurité denylist allowlist masquage ocr mot de passe zones secrets audit journal",
        ),
        (Tab::Video, "vidéo gif enregistrement"),
        (
            Tab::Storage,
            "stockage rétention nettoyage purge jours taille",
        ),
        (Tab::About, "version licence mises à jour"),
    ];

    struct Settings {
        handle: ConfigHandle,
        cfg: Config,
        saved: Config,
        tab: Tab,
        search: String,
        status: String,
        exe: PathBuf,
        root: PathBuf,
        // Editable multi-line buffers.
        deny_proc: String,
        deny_titles: String,
        allow_proc: String,
        patterns: String,
        exceptions: String,
        // Connect-an-agent state.
        plan: Option<connect::WritePlan>,
        test_rx: Option<Receiver<Result<usize, String>>>,
        audit: Vec<pixtray_security::AuditEntry>,
    }

    fn lines(v: &[String]) -> String {
        v.join("\n")
    }

    fn parse_lines(s: &str) -> Vec<String> {
        s.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Open the window; `tab` selects the initial tab by id.
    pub fn run(tab: Option<&str>) -> Result<(), String> {
        let root = pixtray_store::default_root().map_err(|e| e.to_string())?;
        let (handle, _) =
            ConfigHandle::open(root.join("config.toml")).map_err(|e| e.to_string())?;
        let cfg = handle.get();
        let tab = tab
            .and_then(|t| TABS.iter().find(|x| x.1 == t).map(|x| x.0))
            .unwrap_or(Tab::General);
        let app = Settings {
            deny_proc: lines(&cfg.security.deny_processes),
            deny_titles: lines(&cfg.security.deny_titles),
            allow_proc: lines(&cfg.security.allow_processes),
            patterns: lines(&cfg.security.redact.patterns),
            exceptions: lines(&cfg.security.redact.exceptions),
            saved: cfg.clone(),
            cfg,
            handle,
            tab,
            search: String::new(),
            status: String::new(),
            exe: std::env::current_exe().map_err(|e| e.to_string())?,
            audit: pixtray_security::AuditLog::new(&root.join("audit")).recent(100),
            root,
            plan: None,
            test_rx: None,
        };
        let opts = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("PixTray - Settings")
                .with_inner_size([980.0, 680.0])
                .with_min_inner_size([760.0, 480.0]),
            ..Default::default()
        };
        eframe::run_native(
            "PixTray Settings",
            opts,
            Box::new(move |cc| {
                cc.egui_ctx.set_fonts(system_fonts());
                let dark = match app.cfg.general.theme.as_str() {
                    "dark" => true,
                    "light" => false,
                    _ => !crate::win_ui::system_light_theme(),
                };
                cc.egui_ctx.set_visuals(if dark {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                });
                Ok(Box::new(app))
            }),
        )
        .map_err(|e| e.to_string())
    }

    /// Windows system fonts (Segoe UI, Consolas, Segoe UI Symbol). egui's
    /// bundled fonts are OFL/Ubuntu-licensed and kept out of the binary.
    fn system_fonts() -> egui::FontDefinitions {
        let mut defs = egui::FontDefinitions::empty();
        let dir = std::env::var_os("WINDIR")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("Fonts");
        let mut load = |key: &str, file: &str, family: egui::FontFamily| {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                defs.font_data.insert(
                    key.to_string(),
                    std::sync::Arc::new(egui::FontData::from_owned(bytes)),
                );
                defs.families
                    .entry(family)
                    .or_default()
                    .push(key.to_string());
            }
        };
        load("segoe", "segoeui.ttf", egui::FontFamily::Proportional);
        load("symbol", "seguisym.ttf", egui::FontFamily::Proportional);
        load("consolas", "consola.ttf", egui::FontFamily::Monospace);
        load(
            "segoe-mono-fallback",
            "segoeui.ttf",
            egui::FontFamily::Monospace,
        );
        defs
    }

    impl Settings {
        /// Persist when anything changed (applies live).
        fn commit(&mut self) {
            self.cfg.security.deny_processes = parse_lines(&self.deny_proc);
            self.cfg.security.deny_titles = parse_lines(&self.deny_titles);
            self.cfg.security.allow_processes = parse_lines(&self.allow_proc);
            self.cfg.security.redact.patterns = parse_lines(&self.patterns);
            self.cfg.security.redact.exceptions = parse_lines(&self.exceptions);
            if serde_json::to_value(&self.cfg).ok() == serde_json::to_value(&self.saved).ok() {
                return;
            }
            // Validate regexes before saving: a broken deny rule must
            // never silently disable the policy.
            if let Err(e) = pixtray_security::WindowPolicy::from_config(&self.cfg.security) {
                self.status = format!("Règle invalide, non enregistrée : {e}");
                return;
            }
            if let Err(e) = pixtray_security::Redactor::new(&self.cfg.security.redact) {
                self.status = format!("Motif invalide, non enregistré : {e}");
                return;
            }
            if self.cfg.general.start_with_windows != self.saved.general.start_with_windows
                && let Err(e) =
                    crate::win_ui::set_autostart(self.cfg.general.start_with_windows, &self.exe)
            {
                self.status = e;
            }
            match self.handle.save(&self.cfg) {
                Ok(()) => {
                    self.saved = self.cfg.clone();
                    "Enregistré (appliqué immédiatement)".clone_into(&mut self.status);
                }
                Err(e) => self.status = format!("Échec d'enregistrement : {e}"),
            }
        }

        fn visible(&self, tab: Tab, label: &str) -> bool {
            let q = self.search.trim().to_lowercase();
            if q.is_empty() {
                return true;
            }
            let kw = KEYWORDS.iter().find(|k| k.0 == tab).map_or("", |k| k.1);
            label.to_lowercase().contains(&q) || kw.contains(&q)
        }

        fn sidebar(&mut self, ui: &mut egui::Ui) {
            ui.add_space(6.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Rechercher un réglage")
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(6.0);
            for (tab, _, label) in TABS {
                if !self.visible(tab, label) {
                    continue;
                }
                if ui.selectable_label(self.tab == tab, label).clicked() {
                    self.tab = tab;
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                if ui.button("Réinitialiser tout").clicked()
                    && crate::win_ui::confirm(
                        "PixTray",
                        "Remettre tous les réglages par défaut ? (le MCP repasse sur OFF)",
                    )
                {
                    self.cfg = Config::safe_defaults();
                    self.deny_proc.clear();
                    self.deny_titles.clear();
                    self.allow_proc.clear();
                    self.patterns.clear();
                    self.exceptions.clear();
                }
                ui.label(egui::RichText::new(&self.status).small());
            });
        }

        fn general(&mut self, ui: &mut egui::Ui) {
            ui.checkbox(
                &mut self.cfg.general.start_with_windows,
                "Démarrer avec Windows",
            );
            egui::ComboBox::from_label("Langue")
                .selected_text(if self.cfg.general.language == "en" {
                    "English"
                } else {
                    "Français"
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.cfg.general.language, "fr".into(), "Français");
                    ui.selectable_value(&mut self.cfg.general.language, "en".into(), "English");
                });
            ui.label(egui::RichText::new("Traduction anglaise complète : v1 (U4).").weak());
            egui::ComboBox::from_label("Thème")
                .selected_text(match self.cfg.general.theme.as_str() {
                    "light" => "Clair",
                    "dark" => "Sombre",
                    _ => "Selon Windows",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.cfg.general.theme,
                        "system".into(),
                        "Selon Windows",
                    );
                    ui.selectable_value(&mut self.cfg.general.theme, "light".into(), "Clair");
                    ui.selectable_value(&mut self.cfg.general.theme, "dark".into(), "Sombre");
                });
            egui::ComboBox::from_label("Journal (niveau)")
                .selected_text(self.cfg.logging.level.clone())
                .show_ui(ui, |ui| {
                    for l in ["error", "warn", "info", "debug"] {
                        ui.selectable_value(&mut self.cfg.logging.level, l.to_string(), l);
                    }
                });
        }

        fn capture(&mut self, ui: &mut egui::Ui) {
            let c = &mut self.cfg.capture;
            ui.checkbox(&mut c.cursor, "Inclure le curseur");
            ui.add(egui::Slider::new(&mut c.delay_s, 0..=10).text("Minuteur par défaut (s)"));
            egui::ComboBox::from_label("Format")
                .selected_text(c.format.clone())
                .show_ui(ui, |ui| {
                    for f in ["png", "jpeg", "webp"] {
                        ui.selectable_value(&mut c.format, f.to_string(), f);
                    }
                });
            ui.add(egui::Slider::new(&mut c.quality, 1..=100).text("Qualité JPEG/WebP"));
            ui.horizontal(|ui| {
                ui.label("Dossier");
                ui.add(
                    egui::TextEdit::singleline(&mut c.folder)
                        .hint_text("vide = dossier PixTray\\captures"),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Nommage");
                ui.add(
                    egui::TextEdit::singleline(&mut c.name_pattern)
                        .hint_text(pixtray_capture::DEFAULT_NAME_PATTERN),
                );
            });
            ui.label(
                egui::RichText::new("Variables : {date} {time} {app} {title} {w} {h} {id}").weak(),
            );
            ui.label(egui::RichText::new("Gel de l'écran pendant la sélection : v1.").weak());
        }

        fn shortcuts(&mut self, ui: &mut egui::Ui) {
            let s = &mut self.cfg.shortcuts;
            egui::Grid::new("keys").num_columns(2).show(ui, |ui| {
                ui.label("Capture → image dans le presse-papiers");
                ui.text_edit_singleline(&mut s.capture_copy_image);
                ui.end_row();
                ui.label("Capture → fichier + référence (agent)");
                ui.text_edit_singleline(&mut s.capture_copy_path);
                ui.end_row();
                ui.label("Couper l'accès des agents");
                ui.text_edit_singleline(&mut s.agent_kill_switch);
                ui.end_row();
            });
            for k in [
                &s.capture_copy_image,
                &s.capture_copy_path,
                &s.agent_kill_switch,
            ] {
                if !k.is_empty() && crate::hotkeys::parse(k).is_none() {
                    ui.colored_label(egui::Color32::RED, format!("Raccourci invalide : {k}"));
                }
            }
            ui.label(
                egui::RichText::new(
                    "Les raccourcis globaux sont réenregistrés au redémarrage de PixTray.",
                )
                .weak(),
            );
        }

        fn clipboard(&mut self, ui: &mut egui::Ui) {
            egui::ComboBox::from_label("Référence copiée pour l'agent")
                .selected_text(self.cfg.shortcuts.agent_ref.clone())
                .show_ui(ui, |ui| {
                    for (v, l) in [
                        ("path", "Chemin  C:\\...\\capture.png"),
                        ("at", "@chemin"),
                        ("uri", "file:///C:/..."),
                        ("md", "Markdown ![](...)"),
                        ("wsl", "WSL /mnt/c/..."),
                    ] {
                        ui.selectable_value(&mut self.cfg.shortcuts.agent_ref, v.to_string(), l);
                    }
                });
            egui::ComboBox::from_label("Profil après capture (tray)")
                .selected_text(self.cfg.profile.default.clone())
                .show_ui(ui, |ui| {
                    for (v, l) in [
                        ("amis", "Amis : image copiée"),
                        ("agent", "Agent : fichier + référence"),
                        ("annoter", "Annoter : ouvre l'éditeur"),
                    ] {
                        ui.selectable_value(&mut self.cfg.profile.default, v.to_string(), l);
                    }
                });
        }

        fn bundles(&mut self, ui: &mut egui::Ui) {
            let dir = self.root.join("bundles");
            ui.label(format!("Dossier : {}", dir.display()));
            if ui.button("Ouvrir le dossier").clicked() {
                let _ = std::process::Command::new("explorer").arg(&dir).spawn();
            }
            match pixtray_bundle::active(&self.root) {
                Some(d) => ui.label(format!("Session active : {}", d.display())),
                None => ui.label("Aucune session active (tray > Démarrer une session bundle)."),
            };
            ui.label(
                egui::RichText::new("La rétention des bundles suit l'onglet Stockage.").weak(),
            );
        }

        fn agents(&mut self, ui: &mut egui::Ui) {
            let mut on = self.cfg.mcp.enabled;
            if ui
                .checkbox(
                    &mut on,
                    egui::RichText::new("Autoriser les agents IA (MCP)").strong(),
                )
                .changed()
            {
                if on
                    && !crate::win_ui::confirm(
                        "PixTray",
                        "Autoriser les agents IA à voir votre écran ?\n\nIls pourront capturer et lister les fenêtres, jamais cliquer ni taper.",
                    )
                {
                    on = false;
                }
                self.cfg.mcp.enabled = on;
            }
            ui.label(
                egui::RichText::new(
                    "OFF par défaut. Tant que c'est OFF, chaque outil répond MCP_DISABLED.",
                )
                .weak(),
            );
            ui.separator();
            ui.heading("Connecter un agent");
            let clients = connect::clients(&self.exe);
            egui::Grid::new("clients")
                .num_columns(4)
                .striped(true)
                .show(ui, |ui| {
                    for c in &clients {
                        ui.label(c.name);
                        if !c.command.is_empty() && ui.button("Copier la commande").clicked() {
                            match arboard::Clipboard::new()
                                .and_then(|mut cb| cb.set_text(c.command.clone()))
                            {
                                Ok(()) => self.status = format!("Commande {} copiée", c.name),
                                Err(e) => self.status = e.to_string(),
                            }
                        } else if c.command.is_empty() {
                            ui.label("");
                        }
                        if matches!(c.kind, connect::Kind::Command) {
                            ui.label("");
                        } else if ui.button("Écrire la config…").clicked() {
                            match connect::plan(c, &self.exe) {
                                Ok(p) => self.plan = Some(p),
                                Err(e) => self.status = e,
                            }
                        }
                        ui.hyperlink_to("doc", c.doc);
                        ui.end_row();
                    }
                });
            ui.horizontal(|ui| {
                if ui.button("Tester (tools/list)").clicked() && self.test_rx.is_none() {
                    let (tx, rx) = channel();
                    let exe = self.exe.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(connect::test_server(&exe));
                    });
                    self.test_rx = Some(rx);
                    "Test en cours…".clone_into(&mut self.status);
                }
                if let Some(rx) = &self.test_rx
                    && let Ok(r) = rx.try_recv()
                {
                    self.status = match r {
                        Ok(n) => format!("pixtray mcp répond : {n} outils"),
                        Err(e) => format!("Test échoué : {e}"),
                    };
                    self.test_rx = None;
                }
            });
            ui.separator();
            ui.heading("Confirmations");
            let cf = &mut self.cfg.security.confirm;
            ui.checkbox(&mut cf.new_client, "Premier contact d'un nouveau client");
            ui.checkbox(&mut cf.focus, "Mise au premier plan (focus_window)");
            ui.checkbox(&mut cf.full_screen, "Capture de l'écran entier");
            ui.checkbox(
                &mut self.cfg.security.notify_agent_captures,
                "Notification à chaque capture d'un agent",
            );
            if !cf.always.is_empty() {
                ui.label("Autorisations permanentes :");
                let mut remove = None;
                for (i, a) in cf.always.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(a);
                        if ui.small_button("Retirer").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    cf.always.remove(i);
                }
            }
            ui.add(
                egui::Slider::new(&mut self.cfg.security.captures_per_minute, 0..=120)
                    .text("Captures par minute et par client (0 = illimité)"),
            );
            ui.separator();
            ui.label(
                egui::RichText::new("Transport HTTP local (127.0.0.1 + jeton) : v1 (M9).").weak(),
            );
        }

        fn security(&mut self, ui: &mut egui::Ui) {
            let s = &mut self.cfg.security;
            ui.horizontal(|ui| {
                ui.label("Mode");
                ui.radio_value(&mut s.mode, "denylist".into(), "Denylist (tout sauf...)");
                ui.radio_value(&mut s.mode, "allowlist".into(), "Allowlist stricte");
            });
            ui.label(
                egui::RichText::new(
                    "Toujours bloqués : gestionnaires de mots de passe, Sécurité Windows, fenêtres exclues de la capture, PixTray.",
                )
                .weak(),
            );
            if s.mode == "allowlist" && parse_lines(&self.allow_proc).is_empty() {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 120, 0),
                    "Allowlist vide : les agents ne verront aucune fenêtre.",
                );
            }
            ui.columns(3, |cols| {
                cols[0].label("Exe bloqués (un par ligne)");
                cols[0].add(egui::TextEdit::multiline(&mut self.deny_proc).desired_rows(5));
                cols[1].label("Titres bloqués (regex)");
                cols[1].add(egui::TextEdit::multiline(&mut self.deny_titles).desired_rows(5));
                cols[2].label("Exe autorisés (allowlist)");
                cols[2].add(egui::TextEdit::multiline(&mut self.allow_proc).desired_rows(5));
            });
            ui.separator();
            ui.heading("Masquage automatique (copie envoyée à l'agent)");
            let r = &mut self.cfg.security.redact;
            ui.checkbox(&mut r.enabled, "Activé (l'agent ne peut pas le désactiver)");
            ui.checkbox(
                &mut r.ocr,
                "OCR local pour trouver les secrets dans l'image",
            );
            ui.checkbox(
                &mut r.password_fields,
                "Champs mot de passe (UI Automation)",
            );
            ui.checkbox(&mut r.emails, "Adresses e-mail");
            ui.columns(2, |cols| {
                cols[0].label("Motifs en plus (regex)");
                cols[0].add(egui::TextEdit::multiline(&mut self.patterns).desired_rows(3));
                cols[1].label("Exceptions (jamais masquées)");
                cols[1].add(egui::TextEdit::multiline(&mut self.exceptions).desired_rows(3));
            });
            ui.label(
                "Zones toujours masquées (relatives à la fenêtre ; largeur 0 = toute la largeur) :",
            );
            let zones = &mut self.cfg.security.zones;
            let mut remove = None;
            egui::Grid::new("zones").num_columns(6).show(ui, |ui| {
                for (i, z) in zones.iter_mut().enumerate() {
                    ui.add(egui::TextEdit::singleline(&mut z.process).desired_width(140.0));
                    ui.add(egui::DragValue::new(&mut z.x).prefix("x "));
                    ui.add(egui::DragValue::new(&mut z.y).prefix("y "));
                    ui.add(egui::DragValue::new(&mut z.w).prefix("w "));
                    ui.add(egui::DragValue::new(&mut z.h).prefix("h "));
                    if ui.small_button("✕").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
            if let Some(i) = remove {
                zones.remove(i);
            }
            if ui
                .button("Ajouter une zone (ex. barre d'URL de chrome.exe)")
                .clicked()
            {
                zones.push(ZoneRule {
                    process: "chrome.exe".into(),
                    x: 0,
                    y: 40,
                    w: 0,
                    h: 40,
                });
            }
            ui.separator();
            ui.heading("Journal d'audit des agents");
            ui.horizontal(|ui| {
                if ui.button("Rafraîchir").clicked() {
                    self.audit =
                        pixtray_security::AuditLog::new(&self.root.join("audit")).recent(100);
                }
                if ui.button("Ouvrir le dossier (export)").clicked() {
                    let _ = std::process::Command::new("explorer")
                        .arg(self.root.join("audit"))
                        .spawn();
                }
            });
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    egui::Grid::new("audit")
                        .num_columns(5)
                        .striped(true)
                        .show(ui, |ui| {
                            for h in ["Heure", "Client", "Outil", "Cible", "Résultat"] {
                                ui.strong(h);
                            }
                            ui.end_row();
                            for e in &self.audit {
                                let secs = e.ts / 1000;
                                ui.label(format!(
                                    "{:02}:{:02}:{:02}",
                                    (secs / 3600 + 1) % 24,
                                    (secs / 60) % 60,
                                    secs % 60
                                ));
                                ui.label(&e.client);
                                ui.label(&e.tool);
                                ui.label(e.target_resolved.as_deref().unwrap_or(""));
                                ui.label(format!("{} ({} masq.)", e.result, e.redactions_count));
                                ui.end_row();
                            }
                        });
                });
        }

        fn storage(&mut self, ui: &mut egui::Ui) {
            let st = &mut self.cfg.storage;
            ui.add(
                egui::Slider::new(&mut st.retention_days, 0..=365)
                    .text("Garder les captures (jours, 0 = toujours)"),
            );
            let mut gib = (st.retention_max_bytes as f64 / 1_073_741_824.0) as f32;
            if ui
                .add(egui::Slider::new(&mut gib, 0.0..=50.0).text("Taille max (Gio, 0 = illimité)"))
                .changed()
            {
                st.retention_max_bytes = (f64::from(gib) * 1_073_741_824.0) as u64;
            }
            ui.label(format!("Dossier : {}", self.root.display()));
            ui.horizontal(|ui| {
                if ui.button("Ouvrir").clicked() {
                    let _ = std::process::Command::new("explorer")
                        .arg(&self.root)
                        .spawn();
                }
                if ui.button("Nettoyer maintenant").clicked() {
                    let policy = pixtray_store::RetentionPolicy {
                        max_age: (st.retention_days > 0).then(|| {
                            std::time::Duration::from_secs(u64::from(st.retention_days) * 86_400)
                        }),
                        max_total_bytes: (st.retention_max_bytes > 0)
                            .then_some(st.retention_max_bytes),
                    };
                    self.status = match pixtray_store::Store::open(&self.root)
                        .and_then(|s| s.purge(&policy))
                    {
                        Ok(r) => format!(
                            "Nettoyage : {} capture(s), {} Mo libérés",
                            r.deleted_ids.len(),
                            r.freed_bytes / 1_048_576
                        ),
                        Err(e) => format!("Nettoyage impossible : {e}"),
                    };
                }
            });
        }

        fn about(ui: &mut egui::Ui) {
            ui.heading(format!("PixTray {}", env!("CARGO_PKG_VERSION")));
            ui.label("Capture d'écran Windows + serveur MCP local pour agents IA (lecture seule).");
            ui.label("Licence : GPL-3.0-or-later. Licences des dépendances : cargo-deny en CI.");
            ui.label("Aucune télémétrie, aucun appel réseau.");
            ui.label("Mises à jour automatiques : v1 (P3), désactivables.");
            ui.hyperlink_to("Code source", "https://github.com/OhLasFar/pixtray");
        }

        fn plan_dialog(&mut self, ctx: &egui::Context) {
            let Some(plan) = self.plan.clone() else {
                return;
            };
            let mut open = true;
            let mut decided = None;
            egui::Window::new("Écrire la configuration")
                .open(&mut open)
                .default_width(640.0)
                .show(ctx, |ui| {
                    ui.label(format!("Fichier : {}", plan.path.display()));
                    if let Some(b) = &plan.backup {
                        ui.label(format!("Sauvegarde d'abord : {}", b.display()));
                    }
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            ui.monospace(connect::diff(&plan.before, &plan.after));
                        });
                    ui.horizontal(|ui| {
                        if ui.button("Écrire").clicked() {
                            decided = Some(true);
                        }
                        if ui.button("Annuler").clicked() {
                            decided = Some(false);
                        }
                    });
                });
            match decided {
                Some(true) => {
                    self.status = match connect::apply(&plan) {
                        Ok(()) => format!("Configuration écrite : {}", plan.path.display()),
                        Err(e) => format!("Écriture impossible : {e}"),
                    };
                    self.plan = None;
                }
                Some(false) => self.plan = None,
                None if !open => self.plan = None,
                None => {}
            }
        }
    }

    impl eframe::App for Settings {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            egui::Panel::left("tabs")
                .resizable(false)
                .exact_size(210.0)
                .show(ui, |ui| self.sidebar(ui));
            egui::CentralPanel::default().show(ui, |ui| {
                let title = TABS.iter().find(|t| t.0 == self.tab).map_or("", |t| t.2);
                ui.heading(title);
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                    Tab::General => self.general(ui),
                    Tab::Capture => self.capture(ui),
                    Tab::Shortcuts => self.shortcuts(ui),
                    Tab::Clipboard => self.clipboard(ui),
                    Tab::Bundles => self.bundles(ui),
                    Tab::Agents => self.agents(ui),
                    Tab::Security => self.security(ui),
                    Tab::Video => {
                        ui.label("Enregistrement GIF / vidéo : v1 (section 7).");
                    }
                    Tab::Storage => self.storage(ui),
                    Tab::About => Self::about(ui),
                });
            });
            let ctx = ui.ctx().clone();
            self.plan_dialog(&ctx);
            self.commit();
            if self.test_rx.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
    }
}
