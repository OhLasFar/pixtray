# Stratégie de tests et matrice QA (P4)

## Tests automatiques (CI Windows, à chaque PR)

| Niveau | Où | Contenu |
|---|---|---|
| Unitaires | chaque crate | modèle d'annotation, undo/redo, transformations, politique de fenêtres, 30 secrets + faux positifs, quotas, sandbox de chemins, audit, config |
| Golden | `pixtray-annotate/tests/golden.rs` | rendu formes + effets, scène transformée, aperçu == export, masque sans pixel d'origine |
| OCR adversarial | `pixtray-security/tests/ocr_redaction.rs` | secrets dessinés → OCR local → masque → plus rien de lisible (ignoré si pas de pack OCR) |
| Intégration IPC | `pixtray-ipc/tests/ipc.rs` | DACL, framing, streaming, pairs |
| E2E MCP | `pixtray-cli/tests/mcp_e2e.rs` | vrai `pixtray mcp` en stdio contre une instance isolée ; capture réelle si le runner a un bureau |
| Contrat MCP | `pixtray-mcp/tests/schema_snapshot.rs` | snapshot des schémas d'outils |
| Licences / réseau | cargo-deny | licences autorisées, aucun client HTTP/TLS |

## Matrice manuelle (à remplir à chaque jalon)

Légende : OK, KO (lien issue), - non testé.

| Environnement | Capture région | Fenêtre en arrière-plan | Multi-écrans composite | Éditeur | MCP capture | Denylist |
|---|---|---|---|---|---|---|
| Win11 24H2+, 2×1920×1080 100 % (box LasFar) | OK | OK | OK (3840×2160) | OK (auto) | OK | OK (tests) |
| Win11, DPI 125 % | - | - | - | - | - | - |
| Win11, DPI 150 % | - | - | - | - | - | - |
| Win11, DPI 200 % | - | - | - | - | - | - |
| Win10 22H2 | - | - | - | - | - | - |
| 3 écrans dont 1 portrait et 1 à gauche (coordonnées négatives) | - | - | - | - | - | - |
| Écran HDR | - | - | - | - | - | - |
| GPU NVIDIA / AMD / Intel | -/-/- | | | | | |

Applications : Chrome, VS Code, Explorer, Paramètres, Discord, Steam,
CS2 fenêtré et plein écran exclusif (C8 v1), Netflix (DRM, contenu
protégé attendu noir).

## Checklist de release manuelle

- [ ] Premier lancement : MCP OFF, aucune requête réseau (pare-feu sortant bloqué)
- [ ] Impr. écran → image collée dans Discord ; Ctrl+Impr. écran → fichier collé dans Explorer + chemin collé dans un terminal
- [ ] Profil Annoter : éditeur ouvert, flèche + étape commentée, Ctrl+Entrée → bundle + référence
- [ ] Bundle de 5 captures donné à un agent en un seul collage
- [ ] Agent : Claude Code, Codex, Grok Build, Cursor (scénarios de `docs/clients/README.md`)
- [ ] KeePass ouvert : absent de `list_windows`, noirci dans une capture d'écran entier
- [ ] Kill switch Ctrl+Alt+Shift+K : l'appel suivant répond `MCP_DISABLED`
- [ ] Stylet (pression) et latence du trait à 144 Hz dans l'éditeur
