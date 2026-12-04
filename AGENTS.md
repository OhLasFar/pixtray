# PixTray - règles d'agent (permanentes)

App desktop de capture d'écran en Rust avec serveur MCP pour agents IA.
Windows d'abord, macOS/Linux ensuite. Ce fichier est la mémoire du
workflow : le relire en début de session et après chaque compaction.

## Source de vérité

Le projet Asana « PixTray (capture d'écran Rust + MCP agents) » :
https://app.asana.com/1/1217507734109571/project/1220772180102784

- Chaque tâche Asana contient objectif, crates, cas limites, critères
  d'acceptation, tests, dépendances. **La tâche Asana gagne sur toute
  supposition.** Relire la description avant d'implémenter, pas de mémoire.
- Périmètre strict : **MVP uniquement**. Pas de v1/v2 tant que le MVP
  n'est pas fini et validé.
- Ordre de travail = ordre de dépendances d'Asana. Ne jamais commencer
  une tâche dont les dépendances ne sont pas livrées.

## Cycle par tâche (toujours, dans l'ordre)

1. **Relire** la description Asana de la tâche + les commentaires récents.
2. **Asana : déplacer la tâche en « En cours »** avant de coder.
3. **Branche** `task/<id>-<slug>` basée sur la pointe de la tâche
   précédente (PRs empilées) ou sur `main` si les précédentes sont
   mergées.
4. Implémenter + tests. `cargo fmt --all`,
   `cargo clippy --workspace --all-targets` (pedantic, zéro warning),
   `cargo test --workspace`. E2E Windows quand c'est testable.
5. **Commit au nom de LasFar** :
   `git -c user.name="LasFar" -c user.email="104170187+OhLasFar@users.noreply.github.com" commit`
   Jamais au nom de Devin.
6. **Push + PR** : base = branche précédente (stacked), titre `<id>: <nom>`,
   body = lien tâche Asana + critères + test plan.
7. Surveiller la CI jusqu'au vert. Si rouge : corriger, commit, push.
8. **Asana : commenter le résultat** (ce qui est livré + lien PR),
   **compléter la tâche**, la déplacer en **« Review »**.
9. **NE JAMAIS MERGER** : LasFar relit et merge. Passer à la tâche suivante.
10. **Rapport** : tâches finies + liens PR, bloqués + pourquoi, décisions,
    prochaine tâche. Puis boucler à l'étape 1 sans attendre.

## Si Asana est déconnecté

`invalid_client` / échec MCP : suivre le skill `asana-mcp` (refresh token
manuel dans le store OAuth Devin). Ne pas réécrire
`%APPDATA%\devin\mcp_config.json`. Ne jamais afficher un token.
Si la connexion reste morte : continuer à coder (git est la vérité
technique), rattraper les updates Asana à la reconnexion, le signaler
dans le rapport.

Skills Asana à lire par tout agent (Devin, Claude Code, Cursor, Grok) :

- `C:\Users\LasFar\Documents\_Dev\_DispatternProjects\skills\asana\SKILL.md`
  - workflow (colonnes, commentaires, completion).
- `C:\Users\LasFar\Documents\_Dev\_DispatternProjects\_DispatternProjects\DispatternV2\.devin\skills\asana-mcp\SKILL.md`
  - réparation de la connexion MCP (`invalid_client`, refresh manuel).
- Claude Code : configurer le serveur `asana` en portée utilisateur avec
  le même client OAuth que Devin (commande documentée dans le skill
  `asana`), puis `/mcp` → asana → Authenticate.

## Règles techniques non négociables

- Stack : `rmcp` (SDK MCP), `xcap` + `windows-capture` (WGC), `tiny-skia`,
  `global-hotkey`, `arboard`, `gif`, Media Foundation (vidéo), OCR Windows,
  `rusqlite` bundled + FTS5. GUI : fenêtre PixTray (galerie + réglages)
  en **WebView2** (`pixtray ui`, `web/app.html`, style ZoneLock en rose
  électrique, `docs/UI.md`, amendement ADR-001), hôte commun
  `webhost.rs` ; éditeur = PixTray Studio en WebView2 (`studio.rs`,
  export toujours par `pixtray-annotate`) ; replis sans WebView2 :
  egui/eframe 0.35 (réglages), éditeur winit + tiny-skia ; overlay de
  sélection en winit + tiny-skia (+ softbuffer).
- Pas de gifski dans le binaire (AGPL), pas de ffmpeg embarqué.
- **MCP désactivé par défaut.** Stdio + HTTP local optionnel 127.0.0.1
  avec token. Le MCP voit l'écran, met au premier plan, **ne clique
  jamais, ne tape jamais**.
- Sécurité MVP : allowlist fenêtres, indicateur visible pendant capture,
  confirmation pour focus, journal d'audit, masquage auto zones sensibles,
  **zéro réseau par défaut** sauf la vérification des mises à jour
  GitHub (`update.rs` : api.github.com / github.com seulement, une fois
  par jour, désactivable, aucune donnée utilisateur, SHA-256 vérifié).
- Bundle = dossier + `manifest.json`, un seul chemin/ressource MCP.
- Deux raccourcis globaux distincts : (a) capture → image dans le
  presse-papiers, (b) capture → chemin/bundle pour l'agent.
- `stdout` réservé au protocole MCP ; diagnostics sur `stderr`/`tracing`.
- Pas de `unwrap()` hors tests ; clippy pedantic zéro warning ;
  `unsafe_code = deny` (îlots OS opt-in `#[allow(unsafe_code)]` + SAFETY).
- Aucun secret dans le repo ni dans les commits.
- Pas d'em dash dans le code ni la copie.

## État du projet

- Repo : https://github.com/OhLasFar/pixtray (**public** depuis le
  2026-12-04, une seule branche `main`, historique réécrit sans em dash
  ni e-mail perso). Ancien dépôt avec les PRs #1-#24 :
  `OhLasFar/pixtray-archive` (privé, ne pas y pousser).
- Releases : tag `vX.Y.Z[-beta.N]` = version de `Cargo.toml` ;
  `.github/workflows/release.yml` teste, compile et publie `pixtray.exe`,
  le zip et `SHA256SUMS.txt` (lus par la mise à jour auto).
- `main` contient F1-F7, C1-C5, C9, H1-H5, B1, B2 (PR #19).
- PRs empilées : #20 annotation A1-A10 (sauf A8 v1) → #21 sécurité S1-S5
  → #22 MCP M1-M4, M7, M12 + S4 runtime → #23 M11 connecter un agent,
  U1 Settings (egui 0.35), U5 perf, P4 QA.
- Commits au nom de LasFar (`104170187+OhLasFar@users.noreply.github.com`).
- MCP : `pixtray mcp` (rmcp 3.11), outils dans `pixtray-mcp/src/tools.rs`,
  exécution + politique dans `pixtray-app/src/agent.rs`.
- U2 (PR suivante) : clic gauche tray = galerie « Mes captures »
  (miniatures, sélection multiple, dossiers, renommer, bundle), profil
  Auto (app d'où l'on vient), toasts cliquables, coordonnées x,y dans
  l'éditeur, outil MCP `annotate_capture` (14 outils).
- Restant MVP : E3 (nom, marques, domaines : décision LasFar), validation
  manuelle (stylet, clients réels, DPI, pare-feu), puis v1 (C6, M5, M6, M9...).

## Vérifications rapides

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
cargo test --workspace
gh pr checks <N>
```

E2E : `pixtray.exe` (app+store) ; `pixtray mcp` sert MCP en stdio (outils
→ `MCP_DISABLED` tant que `mcp.enabled = false`) ; instance isolée pour les
tests : `PIXTRAY_DATA_DIR=<dossier absolu>` + `PIXTRAY_INSTANCE=<alnum>`
(voir `crates/pixtray-cli/tests/mcp_e2e.rs`).
