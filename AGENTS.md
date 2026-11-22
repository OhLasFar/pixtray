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
  `rusqlite` bundled + FTS5. GUI : **egui/eframe** (ADR-001).
- Pas de gifski dans le binaire (AGPL), pas de ffmpeg embarqué.
- **MCP désactivé par défaut.** Stdio + HTTP local optionnel 127.0.0.1
  avec token. Le MCP voit l'écran, met au premier plan, **ne clique
  jamais, ne tape jamais**.
- Sécurité MVP : allowlist fenêtres, indicateur visible pendant capture,
  confirmation pour focus, journal d'audit, masquage auto zones sensibles,
  **zéro réseau par défaut**.
- Bundle = dossier + `manifest.json`, un seul chemin/ressource MCP.
- Deux raccourcis globaux distincts : (a) capture → image dans le
  presse-papiers, (b) capture → chemin/bundle pour l'agent.
- `stdout` réservé au protocole MCP ; diagnostics sur `stderr`/`tracing`.
- Pas de `unwrap()` hors tests ; clippy pedantic zéro warning ;
  `unsafe_code = deny` (îlots OS opt-in `#[allow(unsafe_code)]` + SAFETY).
- Aucun secret dans le repo ni dans les commits.
- Pas d'em dash dans le code ni la copie.

## État du projet

- Repo : https://github.com/OhLasFar/pixtray (privé, public à la v1).
- Livré : F1 (PR#1), F3 (PR#2), F2 (PR#3), F4 (PR#4), F5 (PR#5) -
  PRs empilées, jamais mergées par l'agent.
- IPC : pipe `\\.\pipe\pixtray-<SID>` (DACL user-only), framing
  length-prefix 8 MiB, JSON-RPC v1, streaming progress.
- Store : `pixtray-store`, `%LOCALAPPDATA%\PixTray\`, SQLite + FTS5,
  rétention/purge, doc `docs/storage.md`.
- Phase 0 restante : F6 (config/logs/erreurs), F7 (audit ZoneLock).
- MVP ensuite : captures C*, annotations A*, hotkeys/tray H* (icône tray
  = H5), bundles B*, MCP M*, sécurité S*, puis U1/U5/P4/E3/L4.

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
