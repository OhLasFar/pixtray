# Connecter un agent à PixTray

PixTray expose un serveur MCP **stdio** : le client lance `pixtray.exe mcp`.
Le plus simple : tray > **Connecter un agent…** (Settings > Agents), qui
copie la commande, écrit la config (sauvegarde + diff affichés avant) et
teste la connexion (`tools/list`). En ligne de commande :

```powershell
pixtray connect                 # toutes les commandes
pixtray connect codex --write   # écrit ~/.codex/config.toml (avec sauvegarde)
pixtray connect --test          # lance pixtray mcp et liste les outils
```

Puis **activez les agents** (tray > Autoriser les agents, ou Settings >
Agents). Tant que c'est OFF, chaque outil répond `MCP_DISABLED` ; pas besoin
de redémarrer le client après activation.

| Client | Fiche | Méthode |
|---|---|---|
| Claude Code | [claude-code.md](claude-code.md) | commande |
| Claude Desktop | [claude-desktop.md](claude-desktop.md) | fichier JSON |
| Codex CLI | [codex.md](codex.md) | commande ou TOML |
| Cursor | [cursor.md](cursor.md) | fichier JSON |
| Gemini CLI | [gemini.md](gemini.md) | commande ou JSON |
| VS Code | [vscode.md](vscode.md) | commande |
| Grok Build | [grok-build.md](grok-build.md) | commande ou TOML |

Formats vérifiés dans la doc officielle de chaque client le 22/11/2026.
Si un client change de format, suivez le lien « doc » de sa fiche.

## Scénarios de test manuel (M12)

1. « Capture la fenêtre de VS Code » → `list_windows` puis `capture` (window).
2. « Lis mon dernier bundle » → `bundle_list` / `bundle_get` (un seul appel).
3. « Mets Chrome au premier plan puis capture-le » → confirmation PixTray,
   `focus_window`, `capture`, `restore_focus`.
4. Une fenêtre KeePass ouverte n'apparaît jamais (ni liste ni capture).
