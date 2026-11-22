//! Tray icon, menu and Windows notifications (H5).
//!
//! The app lives in the notification area: capture entries, bundle
//! session, history, settings, MCP status, quit. The icon gains a red
//! badge while a capture runs (agent or user). Balloon tips notify of
//! saved captures; clicking one opens the file (full multi-action
//! `WinRT` toasts need an `AUMID`/`COM` registration and land in v1).

#![cfg(target_os = "windows")]
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::Mutex;

use pixtray_core::Error;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

mod ids {
    pub const CAPTURE_REGION: &str = "capture.region";
    pub const CAPTURE_WINDOW: &str = "capture.window";
    pub const CAPTURE_DISPLAY: &str = "capture.display";
    pub const BUNDLE: &str = "bundle.start";
    pub const PROFILE_AMIS: &str = "profile.amis";
    pub const PROFILE_AGENT: &str = "profile.agent";
    pub const PROFILE_ANNOTER: &str = "profile.annoter";
    pub const HISTORY: &str = "history";
    pub const SETTINGS: &str = "settings";
    pub const CONNECT: &str = "connect";
    pub const MCP_STATUS: &str = "mcp.status";
    pub const MCP_TOGGLE: &str = "mcp.toggle";
    pub const QUIT: &str = "quit";
}

/// 32x32 RGBA icon: camera-lens glyph, `badge` adds a red dot
/// (recording/agent capture in progress, S4 indicator).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn make_icon(badge: bool) -> Icon {
    const SZ: usize = 32;
    let mut rgba = vec![0u8; SZ * SZ * 4];
    let put = |rgba: &mut [u8], x: usize, y: usize, c: [u8; 4]| {
        let o = (y * SZ + x) * 4;
        rgba[o..o + 4].copy_from_slice(&c);
    };
    for y in 0..SZ {
        for x in 0..SZ {
            // Rounded-square body.
            let in_body = (4..28).contains(&x)
                && (8..24).contains(&y)
                && !(x < 8 && y < 12)
                && !(x > 23 && y < 12)
                && !(x < 8 && y > 19)
                && !(x > 23 && y > 19);
            if in_body {
                put(&mut rgba, x, y, [30, 130, 220, 255]);
            }
            // Lens ring.
            let (dx, dy) = (x as i32 - 16, y as i32 - 16);
            let r2 = dx * dx + dy * dy;
            if (25..=49).contains(&r2) {
                put(&mut rgba, x, y, [255, 255, 255, 255]);
            }
            if badge && (24..30).contains(&x) && (2..8).contains(&y) {
                put(&mut rgba, x, y, [230, 60, 60, 255]);
            }
        }
    }
    Icon::from_rgba(rgba, SZ as u32, SZ as u32).expect("32x32 rgba icon is valid")
}

/// Everything the tray needs to know about the rest of the app.
pub struct TrayCtx {
    /// MCP enabled flag (from config).
    pub mcp_enabled: bool,
    /// Active post-capture profile name (H2, from config).
    pub initial_profile: String,
    /// Data root for "history" and "settings" actions.
    pub data_root: PathBuf,
}

/// State shared with menu dispatch: the dynamic icon + busy flag.
pub struct Tray {
    icon: TrayIcon,
    mcp_item: MenuItem,
    mcp_toggle: MenuItem,
    shown_busy: Mutex<bool>,
    bundle_item: MenuItem,
    profile_items: [MenuItem; 3],
    profile: Mutex<crate::hotkeys::Profile>,
    busy: Mutex<bool>,
    idle_icon: Icon,
    busy_icon: Icon,
}

impl Tray {
    /// Build icon + full menu.
    pub fn new(ctx: &TrayCtx) -> Result<Self, Error> {
        let menu = Menu::new();
        let region = MenuItem::with_id(ids::CAPTURE_REGION, "Capturer une région", true, None);
        let window = MenuItem::with_id(ids::CAPTURE_WINDOW, "Capturer une fenêtre", true, None);
        let display = MenuItem::with_id(ids::CAPTURE_DISPLAY, "Capturer l'écran", true, None);
        let bundle = MenuItem::with_id(ids::BUNDLE, "Démarrer une session bundle", true, None);
        let profile_menu = Submenu::new("Profil", true);
        let p_amis = MenuItem::with_id(ids::PROFILE_AMIS, "Amis (image)", true, None);
        let p_agent = MenuItem::with_id(
            ids::PROFILE_AGENT,
            "Agent (fichier + référence)",
            true,
            None,
        );
        let p_annoter = MenuItem::with_id(ids::PROFILE_ANNOTER, "Annoter", true, None);
        let _ = profile_menu.append_items(&[&p_amis, &p_agent, &p_annoter]);
        let history = MenuItem::with_id(ids::HISTORY, "Historique", true, None);
        let settings = MenuItem::with_id(ids::SETTINGS, "Settings", true, None);
        let connect = MenuItem::with_id(ids::CONNECT, "Connecter un agent…", true, None);
        let mcp = MenuItem::with_id(ids::MCP_STATUS, mcp_label(ctx.mcp_enabled, 0), false, None);
        let mcp_toggle =
            MenuItem::with_id(ids::MCP_TOGGLE, toggle_label(ctx.mcp_enabled), true, None);
        let quit = MenuItem::with_id(ids::QUIT, "Quitter", true, None);
        let items: [&dyn tray_icon::menu::IsMenuItem; 14] = [
            &region,
            &window,
            &display,
            &PredefinedMenuItem::separator(),
            &bundle,
            &profile_menu,
            &PredefinedMenuItem::separator(),
            &history,
            &settings,
            &PredefinedMenuItem::separator(),
            &mcp,
            &mcp_toggle,
            &connect,
            &quit,
        ];
        for item in items {
            menu.append(item)
                .map_err(|e| Error::Config(format!("tray menu: {e}")))?;
        }

        let idle_icon = make_icon(false);
        let busy_icon = make_icon(true);
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("PixTray")
            .with_icon(idle_icon.clone())
            .build()
            .map_err(|e| Error::Config(format!("tray icon: {e}")))?;

        Ok(Self {
            icon,
            mcp_item: mcp,
            mcp_toggle,
            shown_busy: Mutex::new(false),
            bundle_item: bundle,
            profile_items: [p_amis, p_agent, p_annoter],
            profile: Mutex::new(crate::hotkeys::Profile::parse(&ctx.initial_profile)),
            busy: Mutex::new(false),
            idle_icon,
            busy_icon,
        })
    }

    /// Show or clear the "capture in progress" badge (S4).
    pub fn set_busy(&self, busy: bool) {
        *self
            .busy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = busy;
        let _ = self.icon.set_icon(Some(if busy {
            self.busy_icon.clone()
        } else {
            self.idle_icon.clone()
        }));
    }

    /// Refresh the MCP status line (enabled + connected clients).
    pub fn set_mcp_status(&self, enabled: bool, clients: usize) {
        self.mcp_item.set_text(mcp_label(enabled, clients));
    }

    /// Menu + tray event pump: call every event-loop tick.
    /// Returns `true` when Quit was requested.
    pub fn pump(&self, quit_flag: &mut bool) {
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            match ev.id().0.as_str() {
                ids::CAPTURE_REGION => self.spawn_capture("region"),
                ids::CAPTURE_WINDOW => self.spawn_capture("window"),
                ids::CAPTURE_DISPLAY => self.spawn_capture("display"),
                ids::BUNDLE => Self::toggle_bundle(),
                ids::PROFILE_AMIS | ids::PROFILE_AGENT | ids::PROFILE_ANNOTER => {
                    self.set_profile(match ev.id().0.as_str() {
                        ids::PROFILE_AGENT => crate::hotkeys::Profile::Agent,
                        ids::PROFILE_ANNOTER => crate::hotkeys::Profile::Annoter,
                        _ => crate::hotkeys::Profile::Amis,
                    });
                }
                ids::HISTORY => {
                    let dir = pixtray_store::default_root().map(|r| r.join("captures"));
                    if let Ok(d) = dir {
                        let _ = std::process::Command::new("explorer").arg(&d).spawn();
                    }
                }
                ids::SETTINGS => open_settings(None),
                ids::CONNECT => open_settings(Some("agents")),
                ids::MCP_TOGGLE => Self::toggle_agents(),
                ids::QUIT => *quit_flag = true,
                _ => {}
            }
        }
        // Reflect the bundle session state in the menu label.
        self.refresh_bundle_label();
        self.refresh_profile_labels();
        self.refresh_agents();

        // Drain icon events (click/enter/move); unused for MVP beyond
        // keeping the channel empty.
        while TrayIconEvent::receiver().try_recv().is_ok() {}
    }

    /// Switch the active post-capture profile (H2).
    fn set_profile(&self, p: crate::hotkeys::Profile) {
        *self.profile.lock().expect("profile lock") = p;
        notify("PixTray", &format!("Profil actif : {}", p.name()));
    }

    fn refresh_profile_labels(&self) {
        let active = *self.profile.lock().expect("profile lock");
        for (item, p) in self.profile_items.iter().zip([
            crate::hotkeys::Profile::Amis,
            crate::hotkeys::Profile::Agent,
            crate::hotkeys::Profile::Annoter,
        ]) {
            let base = match p {
                crate::hotkeys::Profile::Amis => "Amis (image)",
                crate::hotkeys::Profile::Agent => "Agent (fichier + référence)",
                crate::hotkeys::Profile::Annoter => "Annoter",
            };
            item.set_text(if p == active {
                format!("● {base}")
            } else {
                base.to_string()
            });
        }
    }

    /// Toggle the multi-capture bundle session via the CLI path so tray
    /// and CLI share the same `bundles/active` pointer.
    fn toggle_bundle() {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pixtray"));
        let action = if pixtray_bundle::active(&Self::root()).is_some() {
            "seal"
        } else {
            "new"
        };
        std::thread::spawn(move || {
            let out = std::process::Command::new(&exe)
                .args(["bundle", "--action", action])
                .output();
            match out {
                Ok(o) if o.status.success() => {
                    let msg = if action == "new" {
                        "Session bundle démarrée"
                    } else {
                        "Session bundle scellée"
                    };
                    notify("PixTray", msg);
                }
                Ok(o) => notify("PixTray", &String::from_utf8_lossy(&o.stderr)),
                Err(e) => notify("PixTray", &e.to_string()),
            }
        });
    }

    fn root() -> PathBuf {
        pixtray_store::default_root().unwrap_or_default()
    }

    fn refresh_bundle_label(&self) {
        let active = pixtray_bundle::active(&Self::root()).is_some();
        self.bundle_item.set_text(if active {
            "Sceller la session bundle"
        } else {
            "Démarrer une session bundle"
        });
    }

    fn spawn_capture(&self, kind: &'static str) {
        self.set_busy(true);
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pixtray"));
        // Route into the active bundle session when one is running.
        let bundle = pixtray_bundle::active(&Self::root()).is_some();
        let profile = self.profile.lock().expect("profile lock").name();
        // Reuse the CLI path: it does delay/overlay/capture/store/PNG.
        std::thread::spawn(move || {
            let mut args = vec!["capture", "--kind", kind, "--profile", profile];
            if bundle {
                args.push("--bundle");
            }
            let out = std::process::Command::new(exe).args(&args).output();
            match out {
                Ok(o) if o.status.success() => {
                    let path = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    notify("PixTray", &format!("Capture : {path}"));
                }
                Ok(o) => notify(
                    "PixTray",
                    &format!(
                        "Capture échouée : {}",
                        String::from_utf8_lossy(&o.stderr)
                            .lines()
                            .next()
                            .unwrap_or("erreur")
                    ),
                ),
                Err(e) => notify("PixTray", &format!("Capture : {e}")),
            }
        });
    }
}

impl Tray {
    /// S4: enable agents (after a confirmation) or cut their access.
    fn toggle_agents() {
        let Some(h) = crate::agent::hub() else {
            return;
        };
        let on = !h.enabled();
        if on
            && !crate::win_ui::confirm(
                "PixTray",
                "Autoriser les agents IA (MCP) à voir votre écran ?\n\n\
                 Ils pourront capturer et lister les fenêtres, jamais cliquer ni taper. \
                 Les fenêtres de la denylist restent cachées.",
            )
        {
            return;
        }
        match h.set_enabled(on) {
            Ok(()) => notify(
                "PixTray",
                if on {
                    "Agents autorisés (MCP activé)"
                } else {
                    "Accès des agents coupé"
                },
            ),
            Err(e) => notify("PixTray", &format!("Config : {e}")),
        }
    }

    /// S4 indicator: badge while an agent captures (and 1.5 s after),
    /// live MCP status and client count.
    fn refresh_agents(&self) {
        let Some(h) = crate::agent::hub() else {
            return;
        };
        let enabled = h.enabled();
        self.set_mcp_status(enabled, h.client_count());
        self.mcp_toggle.set_text(toggle_label(enabled));
        let last = crate::agent::LAST_AGENT_CAPTURE.load(std::sync::atomic::Ordering::SeqCst);
        let busy = pixtray_store::Store::now_ms() - last < 1500
            || crate::agent::AGENT_BUSY.load(std::sync::atomic::Ordering::SeqCst) > 0;
        let mut shown = self
            .shown_busy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *shown != busy {
            *shown = busy;
            self.set_busy(busy);
        }
    }
}

/// U1: the Settings window runs in its own process.
fn open_settings(tab: Option<&str>) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pixtray"));
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("settings");
    if let Some(t) = tab {
        cmd.args(["--tab", t]);
    }
    if let Err(e) = cmd.spawn() {
        notify("PixTray", &format!("Settings : {e}"));
    }
}

fn toggle_label(enabled: bool) -> &'static str {
    if enabled {
        "Couper l'accès aux agents (Ctrl+Alt+Shift+K)"
    } else {
        "Autoriser les agents (MCP)…"
    }
}

fn mcp_label(enabled: bool, clients: usize) -> String {
    if enabled {
        format!("MCP : ON ({clients} client(s))")
    } else {
        "MCP : OFF".to_string()
    }
}

/// Windows toast via `tauri-winrt-notification` (`AUMID` fallback
/// included). Honors DND/Focus Assist natively. Custom action buttons
/// need an `AUMID`/`COM` registration; v1 adds Ouvrir/Annoter/Supprimer -
/// for MVP the toast text carries the path and clicking opens the app.
pub fn notify(title: &str, text: &str) {
    let res = tauri_winrt_notification::Toast::new("PixTray")
        .title(title)
        .text1(text)
        .show();
    if let Err(e) = res {
        // No `AUMID` / headless run: degrade to a log line.
        tracing::warn!(%title, %text, "toast failed ({e}); logged instead");
    } else {
        tracing::info!(%title, %text, "notification");
    }
}
