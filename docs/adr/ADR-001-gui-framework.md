# ADR-001 : Framework GUI - natif (egui) plutôt que Tauri 2

- Statut : proposé (à valider par LasFar)
- Date : 2026-11-21
- Tâche Asana : F3 · Spike GUI - Tauri 2 vs natif (egui / iced / Slint / GPUI)

## Contexte

PixTray a trois surfaces UI : l'overlay de sélection de région (natif dans
tous les cas, exigence F3), l'éditeur d'annotation (calques vectoriels,
stylet, 144 Hz, pixels d'écran potentiellement sensibles), et le panneau
Settings. L'app vit dans le tray en permanence : la RAM au repos compte.
Cible : Windows 10 22H2+ / 11, dont des LTSC potentiellement sans WebView2.

Deux prototypes jetables sous `spikes/` : `tauri-spike` (Tauri 2.12,
Settings en WebView2) et `native-spike` (eframe/egui 0.37). L'overlay est
le même code natif partagé (`overlay-common` : winit + layered window +
tiny-skia), donc la latence raccourci→overlay est mesurée une fois sur le
chemin réel.

## Mesures (box LasFar, Win11, 2 écrans 1920×1080, WebView2 v157)

| Métrique | natif (egui 0.37) | Tauri 2.12 |
|---|---|---|
| Binaire release | 15,4 Mo | 9,3 Mo |
| RAM au repos (6 s) | ~192 Mo | ~341 Mo (incl. process WebView2) |
| `APP_READY` (main → première frame) | ~486 ms | ~266 ms |
| FPS de rafraîchissement UI | ~173 | ~240 |
| Latence raccourci → overlay visible (médiane, 5 runs) | ~33 ms | ~32 ms (même code) |
| Dépendance runtime | aucune | WebView2 (absent sur certains Win10 LTSC) |

Cible F3 « < 150 ms » pour l'overlay : ~33 ms, largement atteinte dans les
deux cas puisque le code est partagé. La fluide à 144 Hz est atteinte dans
les deux cas aussi (173 / 240 FPS sur écran 240 Hz).

## Décision

**Stack natif : egui 0.37 (eframe) + winit + wgpu pour le rendu temps réel,
tiny-skia pour le composite logiciel de l'éditeur.**

Raisons décisives :

1. **Les pixels capturés ne traversent jamais un moteur Chromium.** En mode
   Tauri, chaque capture (contenu d'écran potentiellement sensible) devrait
   passer dans le renderer WebView2 pour l'annotation. En natif, les buffers
   restent dans notre process : cohérent avec le modèle de menace (S1) et le
   masquage automatique (S3).
2. **Zéro dépendance runtime.** Pas de WebView2 à déployer ni de mode
   bootstrapper ; l'app marche sur Win10 LTSC et en environnement cloisonné.
3. **RAM résidente inférieure** (~150 Mo de moins) pour un process tray
   permanent.
4. **Une seule stack** pour overlay, éditeur et settings : le canvas de
   l'éditeur accède directement aux buffers de capture, sans sérialisation
   IPC vers un WebView.

Contreparties acceptées :

- egui : theming, i18n et accessibilité moins riches que le web ; API en
  évolution rapide (0.37 a renommé `App::update` → `ui` et refondu les
  panels, constaté pendant le spike). On épinglera les versions.
- egui 0.37 exige rustc ≥ 1.95 : monter `rust-toolchain.toml` à 1.100.0 et
  la MSRV workspace à 1.95 lorsque `pixtray-app` adopte egui (la CI suit
  `rust-toolchain.toml`).
- Binaire plus lourd (+6 Mo) - acceptable.

Tauri reste le plan B documenté : si un point dur bloque egui (cf. E2 :
« si le spike GUI prend plus d'une semaine, on prend Tauri »), Settings et
historique se portent en WebView sans toucher à l'overlay ni au core.

## Alternatives écartées

- **iced 0.14** : multi-fenêtre et cas d'usage overlay moins éprouvés ;
  boucle Elm superflue pour un éditeur canvas.
- **Slint 1.19** : licence (GPL-3.0 / royalty-free / commerciale)
  incompatible avec notre `cargo-deny` et la distribution MIT/Apache ;
  DSL hors Rust.
- **GPUI 0.2** : support Windows jeune, écosystème mince ; choix risqué
  pour un side project solo (Cap l'a fait avec une équipe dédiée).

## Conséquences

- `pixtray-app` : shell eframe (tray via `tray-icon`, multi-fenêtre pour
  l'éditeur et Settings).
- L'overlay reprendra le code éprouvé dans `spikes/overlay-common`
  (une fenêtre layered par écran, `UpdateLayeredWindow`, entrée
  Per-Monitor-V2).
- Saisie stylet : pression via les événements winit ; à valider sur
  hardware (cas limite F3, non testé faute de stylet).
- `spikes/` reste dans le repo à titre documentaire ; aucun de ces crates
  ne sera publié ni empaqueté.

## Amendement 2026-11-26 : fenêtre PixTray en WebView2 (U2)

Demande de LasFar : une interface comme ZoneLock (même système visuel,
en rose électrique) et un historique en vraie galerie (miniatures,
sélection multiple, dossiers, renommage). La fenêtre « PixTray »
(captures + réglages) passe donc en page WebView2 compilée dans l'exe
(`crates/pixtray-app/src/web/app.html`, `webui.rs`), comme ZoneLock.

- Ce qui ne change pas : l'overlay et l'éditeur restent natifs
  (winit + tiny-skia), le tray aussi. Le binaire n'embarque aucun
  navigateur : il utilise le runtime WebView2 de Windows.
- Coût RAM : la fenêtre tourne dans son propre process (`pixtray ui`),
  WebView2 n'existe que tant qu'elle est ouverte. Le tray au repos ne
  paie rien.
- Zéro réseau : page chargée par `NavigateToString`, toute navigation
  annulée, CSP `default-src 'none'`, images servies par deux mappings
  de dossiers locaux (`thumbs.pixtray`, `captures.pixtray`), réseau de
  fond du navigateur coupé (`--disable-background-networking`...).
- Sans runtime WebView2 (certains LTSC) : les réglages egui de cet ADR
  restent le repli, la galerie ouvre l'Explorateur.

## Amendement 2026-12-04 : éditeur en WebView2 (PixTray Studio)

Retour de LasFar : l'éditeur natif n'était pas assez fluide ni assez
complet (le flou n'apparaissait qu'au relâchement, barre de boutons
texte). L'éditeur devient une page WebView2 (`studio.rs`,
`web/studio.html`) : canvas accéléré, aperçu en direct de tous les
objets y compris flou / pixelisation / masque, palette d'outils,
barre d'options, calques, étapes, poignées, zoom et déplacement fluides,
pression du stylet (Pointer Events). Le document reste le même
`.pixtray.json` ; **l'export passe toujours par `pixtray-annotate`**
(Rust), donc l'image enregistrée est celle que voient les agents.
L'éditeur winit + tiny-skia reste le repli sans WebView2.
