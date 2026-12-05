//! Tray icon, menu and Windows notifications (H5).
//!
//! The app lives in the notification area. Left click opens the
//! `PixTray` window on the capture gallery (U2); right click shows the
//! menu: capture entries, bundle session, profile, gallery, settings,
//! MCP status, quit. The icon gains a red badge only while a capture
//! runs (agent or user). Capture toasts open the gallery on that capture
//! when clicked.

#![cfg(target_os = "windows")]
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use pixtray_core::Error;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

mod ids {
    pub const CAPTURE_REGION: &str = "capture.region";
    pub const CAPTURE_WINDOW: &str = "capture.window";
    pub const CAPTURE_DISPLAY: &str = "capture.display";
    pub const BUNDLE: &str = "bundle.start";
    pub const PROFILE_AUTO: &str = "profile.auto";
    pub const PROFILE_AMIS: &str = "profile.amis";
    pub const PROFILE_AGENT: &str = "profile.agent";
    pub const PROFILE_ANNOTER: &str = "profile.annoter";
    pub const HISTORY: &str = "history";
    pub const SETTINGS: &str = "settings";
    pub const CONNECT: &str = "connect";
    pub const UPDATE: &str = "update";
    pub const ANNOTATE_CLIPBOARD: &str = "annotate.clipboard";
    pub const MCP_STATUS: &str = "mcp.status";
    pub const MCP_TOGGLE: &str = "mcp.toggle";
    pub const QUIT: &str = "quit";
}

/// Tray-started captures still running (they own the red badge too).
static USER_BUSY: AtomicUsize = AtomicUsize::new(0);
/// Set once a new exe is in place: the pump quits, the new version runs.
static QUIT_FOR_UPDATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Install the update found by the last check, on a worker thread; the
/// tray quits when the new version is started.
pub fn install_update() {
    std::thread::spawn(|| match crate::update::install_now() {
        Ok(v) => {
            notify(
                "PixTray",
                &crate::i18n::tf("Updating to {}: restarting…", &[&v]),
            );
            QUIT_FOR_UPDATE.store(true, Ordering::SeqCst);
        }
        Err(e) => notify("PixTray", &crate::i18n::tf("Update failed: {}", &[&e])),
    });
}

/// Toast for a newly found version, once per version; clicking installs.
pub fn announce_update(state: &crate::update::UpdateState) {
    let Some(rel) = &state.release else {
        return;
    };
    if state.announced == rel.version {
        return;
    }
    let mut s = state.clone();
    s.announced.clone_from(&rel.version);
    if let (Ok(root), Ok(t)) = (
        pixtray_store::default_root(),
        serde_json::to_string_pretty(&s),
    ) {
        let _ = std::fs::write(root.join("update.json"), t);
    }
    let res = tauri_winrt_notification::Toast::new("PixTray")
        .title(&crate::i18n::tf("PixTray {} is available", &[&rel.version]))
        .text1(crate::i18n::t(
            "Click to install it (PixTray restarts by itself).",
        ))
        .on_activated(|_| {
            install_update();
            Ok(())
        })
        .show();
    if let Err(e) = res {
        tracing::warn!("update toast failed: {e}");
    }
}

const PROFILES: [(crate::hotkeys::Profile, &str); 4] = [
    (
        crate::hotkeys::Profile::Auto,
        "Auto (from the app you came from)",
    ),
    (crate::hotkeys::Profile::Amis, "Friends (image)"),
    (crate::hotkeys::Profile::Agent, "Agent (file + reference)"),
    (crate::hotkeys::Profile::Annoter, "Annotate"),
];

/// The `PixTray` logo (`logo.rs`); `badge` turns its centre pixel red while
/// a capture runs (agent or user, S4 indicator).
fn make_icon(badge: bool) -> Icon {
    // 32 px: Windows scales it for the notification area at any DPI.
    Icon::from_rgba(crate::logo::rgba(32, badge), 32, 32).expect("32x32 rgba icon is valid")
}

/// Everything the tray needs to know about the rest of the app.
pub struct TrayCtx {
    /// MCP enabled flag (from config).
    pub mcp_enabled: bool,
    /// Active post-capture profile name (H2, from config).
    pub initial_profile: String,
    /// Data root for "history" and "settings" actions.
    pub data_root: PathBuf,
    /// Auto profile: executables that want a file reference.
    pub agent_apps: Vec<String>,
}

/// State shared with menu dispatch: the dynamic icon + busy flag.
pub struct Tray {
    icon: TrayIcon,
    mcp_item: MenuItem,
    mcp_toggle: MenuItem,
    shown_busy: Mutex<bool>,
    bundle_item: MenuItem,
    profile_items: [MenuItem; 4],
    profile: Mutex<crate::hotkeys::Profile>,
    /// Executable of the last real app window in front (Auto profile).
    last_app: Mutex<Option<String>>,
    agent_apps: Vec<String>,
    busy: Mutex<bool>,
    idle_icon: Icon,
    busy_icon: Icon,
}

impl Tray {
    /// Build icon + full menu.
    #[allow(clippy::too_many_lines)]
    pub fn new(ctx: &TrayCtx) -> Result<Self, Error> {
        let menu = Menu::new();
        let region = MenuItem::with_id(
            ids::CAPTURE_REGION,
            crate::i18n::t("Capture a region"),
            true,
            None,
        );
        let window = MenuItem::with_id(
            ids::CAPTURE_WINDOW,
            crate::i18n::t("Capture a window"),
            true,
            None,
        );
        let display = MenuItem::with_id(
            ids::CAPTURE_DISPLAY,
            crate::i18n::t("Capture the screen"),
            true,
            None,
        );
        let bundle = MenuItem::with_id(
            ids::BUNDLE,
            crate::i18n::t("Start a bundle session"),
            true,
            None,
        );
        let profile_menu = Submenu::new(crate::i18n::t("Profile"), true);
        let item =
            |i: usize, id: &str| MenuItem::with_id(id, crate::i18n::t(PROFILES[i].1), true, None);
        let p_auto = item(0, ids::PROFILE_AUTO);
        let p_amis = item(1, ids::PROFILE_AMIS);
        let p_agent = item(2, ids::PROFILE_AGENT);
        let p_annoter = item(3, ids::PROFILE_ANNOTER);
        let _ = profile_menu.append_items(&[&p_auto, &p_amis, &p_agent, &p_annoter]);
        let history = MenuItem::with_id(ids::HISTORY, crate::i18n::t("My captures"), true, None);
        let settings = MenuItem::with_id(ids::SETTINGS, crate::i18n::t("Settings"), true, None);
        let connect = MenuItem::with_id(
            ids::CONNECT,
            crate::i18n::t("Connect an agent…"),
            true,
            None,
        );
        let mcp = MenuItem::with_id(ids::MCP_STATUS, mcp_label(ctx.mcp_enabled, 0), false, None);
        let mcp_toggle =
            MenuItem::with_id(ids::MCP_TOGGLE, toggle_label(ctx.mcp_enabled), true, None);
        let annotate = MenuItem::with_id(
            ids::ANNOTATE_CLIPBOARD,
            crate::i18n::t("Annotate the clipboard"),
            true,
            None,
        );
        let update =
            MenuItem::with_id(ids::UPDATE, crate::i18n::t("Check for updates"), true, None);
        let quit = MenuItem::with_id(ids::QUIT, crate::i18n::t("Quit"), true, None);
        let items: [&dyn tray_icon::menu::IsMenuItem; 17] = [
            &region,
            &window,
            &display,
            &annotate,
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
            &PredefinedMenuItem::separator(),
            &update,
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
            .with_menu_on_left_click(false)
            .with_tooltip(crate::i18n::t(
                "PixTray: click = my captures, right click = menu",
            ))
            .with_icon(idle_icon.clone())
            .build()
            .map_err(|e| Error::Config(format!("tray icon: {e}")))?;

        Ok(Self {
            icon,
            mcp_item: mcp,
            mcp_toggle,
            shown_busy: Mutex::new(false),
            bundle_item: bundle,
            profile_items: [p_auto, p_amis, p_agent, p_annoter],
            profile: Mutex::new(crate::hotkeys::Profile::parse(&ctx.initial_profile)),
            last_app: Mutex::new(None),
            agent_apps: ctx.agent_apps.clone(),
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
                ids::PROFILE_AUTO
                | ids::PROFILE_AMIS
                | ids::PROFILE_AGENT
                | ids::PROFILE_ANNOTER => {
                    self.set_profile(match ev.id().0.as_str() {
                        ids::PROFILE_AUTO => crate::hotkeys::Profile::Auto,
                        ids::PROFILE_AGENT => crate::hotkeys::Profile::Agent,
                        ids::PROFILE_ANNOTER => crate::hotkeys::Profile::Annoter,
                        _ => crate::hotkeys::Profile::Amis,
                    });
                }
                ids::HISTORY => open_ui("captures", None),
                ids::SETTINGS => open_ui("general", None),
                ids::CONNECT => open_ui("agents", None),
                ids::ANNOTATE_CLIPBOARD => {
                    std::thread::spawn(|| {
                        if let Err(e) = crate::clip_annotate::annotate_clipboard() {
                            notify("PixTray", &e);
                        }
                    });
                }
                ids::UPDATE => {
                    std::thread::spawn(|| {
                        let s = crate::update::check_now();
                        if s.release.is_some() {
                            announce_update(&crate::update::UpdateState {
                                announced: String::new(),
                                ..s
                            });
                        } else {
                            notify("PixTray", &s.message);
                        }
                    });
                }
                ids::MCP_TOGGLE => Self::toggle_agents(),
                ids::QUIT => *quit_flag = true,
                _ => {}
            }
        }
        // Reflect the bundle session state in the menu label.
        self.refresh_bundle_label();
        self.refresh_profile_labels();
        self.refresh_agents();

        if QUIT_FOR_UPDATE.load(Ordering::SeqCst) {
            *quit_flag = true;
        }
        // Left click (released) opens the gallery; the menu is on the
        // right button only.
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: tray_icon::MouseButton::Left,
                button_state: tray_icon::MouseButtonState::Up,
                ..
            } = ev
            {
                open_ui("captures", None);
            }
        }

        // Auto profile: remember the last real app in front (the taskbar
        // takes the foreground while the menu is open).
        if let Some((_, exe)) = crate::win_focus::user_app() {
            *self
                .last_app
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(exe);
        }
    }

    /// Switch the active post-capture profile (H2).
    fn set_profile(&self, p: crate::hotkeys::Profile) {
        *self
            .profile
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = p;
        notify(
            "PixTray",
            &crate::i18n::tf("Active profile: {}", &[&p.name()]),
        );
    }

    fn refresh_profile_labels(&self) {
        let active = *self
            .profile
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (item, (p, base)) in self.profile_items.iter().zip(PROFILES) {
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
            let out = crate::child(&exe)
                .args(["bundle", "--action", action])
                .output();
            match out {
                Ok(o) if o.status.success() => {
                    let msg = if action == "new" {
                        crate::i18n::t("Bundle session started")
                    } else {
                        crate::i18n::t("Bundle session sealed")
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
            crate::i18n::t("Seal the bundle session")
        } else {
            crate::i18n::t("Start a bundle session")
        });
    }

    fn spawn_capture(&self, kind: &'static str) {
        // Route into the active bundle session when one is running.
        let bundle = pixtray_bundle::active(&Self::root()).is_some();
        let came_from = self
            .last_app
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let profile = self
            .profile
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .resolve(came_from.as_deref(), &self.agent_apps);
        cli_capture(kind, profile, bundle);
    }
}

/// Run one capture in a `pixtray capture` child process (the overlay
/// needs its own window loop; this process already runs the tray's),
/// then show a clickable toast. Used by the tray menu and the global
/// shortcuts. A cancelled overlay (Esc) shows nothing.
pub fn cli_capture(kind: &'static str, profile: crate::hotkeys::Profile, bundle: bool) {
    USER_BUSY.fetch_add(1, Ordering::SeqCst);
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pixtray"));
    std::thread::spawn(move || {
        let mut args = vec!["capture", "--kind", kind, "--profile", profile.name()];
        if bundle {
            args.push("--bundle");
        }
        let out = crate::child(&exe)
            .args(&args)
            .env("PIXTRAY_NO_TOAST", "1")
            .output();
        USER_BUSY.fetch_sub(1, Ordering::SeqCst);
        match out {
            Ok(o) if o.status.success() => {
                let printed = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if printed.is_empty() {
                    return; // cancelled
                }
                // C10: picker / ruler results are text already copied.
                if let Some(info) = printed.strip_prefix("info: ") {
                    notify("PixTray", &crate::i18n::tf("Copied: {}", &[&info]));
                    return;
                }
                let recording = std::path::Path::new(&printed).extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("gif") || e.eq_ignore_ascii_case("mp4")
                });
                let what = match profile {
                    _ if recording && profile == crate::hotkeys::Profile::Agent => {
                        crate::i18n::t("Recording saved, reference copied")
                    }
                    _ if recording => crate::i18n::t("Recording saved, file copied"),
                    crate::hotkeys::Profile::Agent => crate::i18n::t("Reference copied"),
                    crate::hotkeys::Profile::Annoter => {
                        crate::i18n::t("Capture opened in the editor")
                    }
                    _ => crate::i18n::t("Image copied"),
                };
                // C8: a capture that may not show the screen says so.
                let stderr = String::from_utf8_lossy(&o.stderr);
                let check = stderr
                    .lines()
                    .find_map(|l| l.trim().strip_prefix("pixtray-check: "));
                let what = match check {
                    Some("protected") => {
                        crate::i18n::t("Heads up: protected content came out black in this capture")
                    }
                    Some(_) => crate::i18n::t("Heads up: this capture is one flat colour"),
                    None => what,
                };
                notify_capture(
                    &format!("{what} (profil {})", profile.name()),
                    Some(&PathBuf::from(printed)),
                );
            }
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                if let Some(line) = err.lines().find(|l| !l.trim().is_empty()) {
                    tracing::warn!("capture failed: {err}");
                    notify("PixTray", &crate::i18n::tf("Capture: {}", &[&line]));
                }
            }
            Err(e) => notify("PixTray", &crate::i18n::tf("Capture: {}", &[&e])),
        }
    });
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
                crate::i18n::t(
                    "Allow AI agents (MCP) to see your screen?\n\nThey can capture and list windows, never click or type. Windows on the denylist stay hidden.",
                ),
            )
        {
            return;
        }
        match h.set_enabled(on) {
            Ok(()) => notify(
                "PixTray",
                if on {
                    crate::i18n::t("Agents allowed (MCP on)")
                } else {
                    crate::i18n::t("Agent access cut")
                },
            ),
            Err(e) => notify("PixTray", &crate::i18n::tf("Config: {}", &[&e])),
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
            || crate::agent::AGENT_BUSY.load(Ordering::SeqCst) > 0
            || USER_BUSY.load(Ordering::SeqCst) > 0;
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

/// U1/U2: the `PixTray` window (gallery + settings) runs in its own
/// process; a second launch only brings the open one to `page`.
pub fn open_ui(page: &str, select: Option<&Path>) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pixtray"));
    let mut cmd = crate::child(&exe);
    cmd.args(["ui", "--page", page]);
    if let Some(p) = select {
        cmd.arg("--select").arg(p);
    }
    if let Err(e) = cmd.spawn() {
        notify("PixTray", &crate::i18n::tf("PixTray window: {}", &[&e]));
    }
}

/// Toast for a finished capture; clicking it opens the gallery on it.
pub fn notify_capture(text: &str, path: Option<&Path>) {
    let target = path.map(Path::to_path_buf);
    let res = tauri_winrt_notification::Toast::new("PixTray")
        .title("PixTray")
        .text1(text)
        .text2(crate::i18n::t("Click to find it in your captures"))
        .on_activated(move |_| {
            open_ui("captures", target.as_deref());
            Ok(())
        })
        .show();
    if let Err(e) = res {
        tracing::warn!(%text, "toast failed ({e}); logged instead");
    } else {
        tracing::info!(%text, "capture notification");
    }
}

fn toggle_label(enabled: bool) -> &'static str {
    if enabled {
        crate::i18n::t("Cut agent access (Ctrl+Alt+Shift+K)")
    } else {
        crate::i18n::t("Allow AI agents (MCP)…")
    }
}

fn mcp_label(enabled: bool, clients: usize) -> String {
    if enabled {
        crate::i18n::tf("MCP: ON ({} client(s))", &[&clients])
    } else {
        crate::i18n::t("MCP: OFF").to_string()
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
