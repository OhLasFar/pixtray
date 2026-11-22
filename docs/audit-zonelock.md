# F7 - Audit ZoneLock : briques Windows réutilisables

Date : 2026-11-22. Source auditée : `C:\Users\LasFar\Documents\_Dev\ZoneLock`
(v1.0.7, `windows` 0.62 / windows-rs, exe statique, pas d'injection).

## Licence

ZoneLock est **GPL-3.0-or-later**, `authors = ["OhLasFar"]`, un seul
contributeur dans `git log` (aucune contribution externe). LasFar détient
donc l'intégralité du copyright : il peut relicencier n'importe quel
fichier sous MIT/Apache-2.0 pour PixTray sans casser la GPL de ZoneLock
(la GPL s'applique aux receveurs, pas à l'auteur).

Contrainte si un contributeur externe rejoint ZoneLock un jour : son code
devient GPL-locked. La règle à tenir : **ne porter que du code écrit par
OhLasFar**, et marquer la provenance au portage. Pas de copie des en-têtes
GPL dans le repo PixTray.

## Inventaire des briques

| Brique ZoneLock | Fichier | Taille | Réutilisable pour | Verdict |
|---|---|---|---|---|
| Enum moniteurs + DPI + EDID hw_id + détection interne/virtuel/clones | `monitor.rs` | 19 Ko | C1-C5 (capture par écran, `display_id`, `scale` dans `captures`), stable display identity | **Porter** |
| Math de rectangles purs (testables sans session) | `rect.rs` | 7,8 Ko | partout (région, bounds, OCR boxes) | **Porter** (petit) |
| `DWMWA_EXTENDED_FRAME_BOUNDS` = rect visible sans bordures invisibles ; `SWP_NOSENDCHANGING` | `place.rs` | 10 Ko | C4/C9 (capturer la vraie géométrie d'une fenêtre) | **Porter** (la partie bounds) |
| Inspection fenêtre : rect, classe, exe, pid, `DWMWA_CLOAKED`, iconic, denylist de classes shell | `wininfo.rs` | 4,7 Ko | C4/C9 (capture fenêtre), outil MCP list-windows (M3), allowlist S1 | **Porter** |
| Parser de raccourcis (`"Win+Alt+Z"` -> mods+VK), `vk_from_name`, `mods_held` (polling, combos réservés par l'OS) | `hotkeys.rs` | 10,7 Ko | H1/H2. Spec = `global-hotkey` crate pour les 2 hotkeys ; `mods_held` est le fallback pour combos que l'OS réserve | **Porter** (parse/labels ; pas RegisterHotKey) |
| Overlay click-through multi-écrans (`WS_EX_TRANSPARENT`, layered, un HWND par moniteur) | `dragzones.rs` | 13 Ko | S3 indicateur visible pendant capture agent + C2 sélection de région (dim + rect) | **Porter le pattern** (egui peut aussi le faire, à trancher à C2) |
| Fenêtre GDI "card" `WS_EX_NOACTIVATE` + `MA_NOACTIVATE` (jamais de focus) | `planprompt.rs`, `cheatsheet.rs`, `welcome.rs` | 10-14 Ko | S3 indicateur de capture non-intrusif | **Pattern** (code egui/Win32 à recréer) |
| Manifest PerMonitorV2 + `winresource` + encodeur ICO (BGRA -> .ico) en build.rs | `build.rs`, `logo.rs`, `icon.rs` | 4 Ko | empaquetage exe + icône tray H5 | **Porter** (presque tel quel) |
| Tray icon + menu + fenêtre message cachée, `UiCmd` | `tray.rs` | 12 Ko | H5. Spec suggère crate `tray-icon` ; ce code raw Win32 est le plan B éprouvé | **Référence** (décider à H5) |
| WinEvent hook `WINEVENT_OUTOFCONTEXT` + boucle message dédiée + thread-local ctx | `watcher.rs` | 43 Ko | S-tasks (observer les fenêtres cibles), pattern sans injection déjà prouvé | **Pattern** |
| `segoe(pt,w,dpi)` = `pt*dpi/72` (jamais /96), `GetDpiForWindow`, `WM_DPICHANGED`, `AdjustWindowRectExForDpi` | `uidraw.rs`, notes UI | 6,4 Ko | A* éditeur d'annotation, toute fenêtre custom | **Recettes DPI** (porter les formules, pas le code GDI) |
| Autostart HKCU Run key sans admin | `autostart.rs` | 2,6 Ko | U1/U5 (lancer au login) | **Porter** |
| WebView2 settings panel + `uimodel` | `webui.rs`, `uimodel.rs` | 26+37 Ko | Settings | **Non** - ADR-001 a choisi egui |
| `update.rs` WinHTTP -> api.github.com | `update.rs` | 24,8 Ko | aucun | **Non** - zéro réseau par principe ; le jour où une update check existe, reprendre le pattern (SHA256SUMS, UA générique, opt-in) |
| Log fichier minimal | `log.rs` | 2,5 Ko | - | **Non** - F6 livre tracing-appender |
| Moteur zones/plans/mémoire/resnap/setups/drag-snap/unsnap | `engine.rs`, `plans.rs`, `memory.rs`, `resnap.rs`, `setups.rs`, `unsnap.rs`, `dragzones.rs` (logique), `state.rs`, `zones.rs`, `presets.rs`, `engine.rs` | ~90 Ko | aucun - logique métier ZoneLock | **Non** |

## Décision

**Copier/adapter fichier par fichier dans les crates PixTray concernés,
avec relicensing MIT/Apache par le détenteur (LasFar). Pas de crate
commun `lasfar-win` pour l'instant.**

Pourquoi pas de crate partagé maintenant :
- ~6 modules utiles, dépendances windows-rs 0.62 vs windows-sys 0.61 à
  traduire - le portage est déjà du travail, autant le faire dans le
  style PixTray (unsafe deny + SAFETY, `thiserror`, `#[allow]` scopés).
- Un crate commun crée un 3e artefact à versionner/publier entre deux
  repos privés pour peu de code. À réévaluer si un 3e projet en a besoin.
- Risque licence : tant que tout ce qui est porté vient d'OhLasFar, c'est
  légal ; si un jour ZoneLock prend des contributions externes, les
  fichiers portés devront être audités ligne par ligne.

Marquage au portage : commentaire `// ported from ZoneLock <file>`
(sans en-tête GPL) + entrée dans ce fichier si la liste évolue.

## Recettes non-code à garder en tête (de l'AGENTS.md ZoneLock)

- `Win+Alt+flèches` sont mangés par Windows 11 keyboard snap ; éviter
  Ctrl+Alt+lettre (AltGr AZERTY) ; probe RegisterHotKey dans la session
  interactive uniquement.
- Toujours `SWP_NOACTIVATE` sur tout placement : jamais de vol de focus.
- `WS_CHILD` exclu des fenêtres inspectées (enfants WebView2/Chromium).
- Mesurer `DWMWA_EXTENDED_FRAME_BOUNDS` APRÈS restore d'une fenêtre
  maximisée (~8 px de bordures invisibles sinon).
- `OnceLock<T>` Send+Sync pour les statics de wndproc (un
  AtomicIsize-pointer a déjà crashé ZoneLock sur WM_COMMAND).
- Windows déplace les fenêtres AVANT que les WinEvents n'arrivent :
  les resnaps doivent comparer rect+work+name+dpi, pas juste la rect.
