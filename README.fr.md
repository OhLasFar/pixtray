<div align="center">

<img src="docs/images/logo.svg" width="88" alt="">

# PixTray

[English](README.md) · **Français**

**Capture d'écran Windows pour humains et agents IA.**
Capture, annote, range, et laisse ton agent (Claude Code, Codex, Cursor...) voir ton écran par MCP.
**Il voit, il ne touche jamais** : aucun clic, aucune frappe.

[![CI](https://github.com/OhLasFar/pixtray/actions/workflows/ci.yml/badge.svg)](https://github.com/OhLasFar/pixtray/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/OhLasFar/pixtray?include_prereleases&label=release&color=ff2d95)](https://github.com/OhLasFar/pixtray/releases)
[![Downloads](https://img.shields.io/github/downloads/OhLasFar/pixtray/total?color=ff2d95)](https://github.com/OhLasFar/pixtray/releases)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)
![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows)
![Linux MCP](https://img.shields.io/badge/Linux-MCP%20sur%20X11-FCC624?logo=linux&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-1.93-000000?logo=rust)
![MCP](https://img.shields.io/badge/MCP-23%20outils-ff2d95)
![Zéro télémétrie](https://img.shields.io/badge/t%C3%A9l%C3%A9m%C3%A9trie-aucune-34d399)

[Télécharger](https://github.com/OhLasFar/pixtray/releases) ·
[Fonctionnalités](#fonctionnalités) ·
[Agents IA](#agents-ia-mcp) ·
[Sécurité](#sécurité-et-vie-privée) ·
[Compiler](#compiler) ·
[Guide (anglais)](docs/guide.md) ·
[Référence MCP (anglais)](docs/reference/mcp-tools.md)

<img src="docs/images/fr/gallery.png" width="860" alt="La galerie Mes captures : miniatures, dossiers, sélection multiple et actions rapides">

</div>

## Pourquoi

Quand on travaille avec un agent IA, on passe son temps à faire une capture,
la retrouver, copier son chemin, l'expliquer. PixTray règle ça :

- **`Impr écran`** : l'image va dans le presse-papiers, pour un humain (Discord, mail, chat).
- **`Ctrl+Impr écran`** : le fichier **et** sa référence (`@C:\...\capture.png`) vont dans le presse-papiers, pour un agent.
- **Profil Auto** : PixTray devine tout seul. Si tu viens d'un terminal ou d'un IDE, il colle la référence ; sinon, l'image.
- **MCP** : ton agent peut lui-même lister les fenêtres, capturer celle qu'il faut, lire tes annotations, et même annoter une capture pour te montrer quelque chose.

## Fonctionnalités

<table>
<tr>
<td width="50%">

### Mes captures
Clic gauche sur l'icône du tray.

- Miniatures groupées par jour, recherche, tri
- Sélection multiple : Ctrl, Maj, rectangle, Ctrl+A
- Actions rapides : copier l'image, copier la référence agent, annoter, supprimer
- **Dossiers** (de vrais dossiers), glisser-déposer, renommer, épingler
- **Bundles** : plusieurs captures, un seul chemin pour l'agent
- Visionneuse plein écran

</td>
<td width="50%">

### PixTray Studio
L'éditeur : palette d'outils, options, **calques**, aperçu en direct
(le flou s'affiche pendant que tu traces), zoom fluide, poignées.
Stylo (pression du stylet), surligneur, formes, flèches courbes, texte
et bulles, **étapes numérotées avec commentaires**, flou / pixelisation /
masque, recadrage, rotation, miroir. Coordonnées `x, y` en direct.

L'enregistrement reste modifiable : rouvre la copie annotée depuis la
galerie, même renommée ou rangée dans un dossier, et chaque forme
revient en calque. Seules les formes sont gardées (un petit
`.pixtray.json` à côté de l'original), jamais une deuxième image.

Clic droit sur l'icône > **Annoter le presse-papiers** : ouvre l'éditeur
sur l'image copiée, un fichier, une référence ou un bundle entier.

</td>
</tr>
</table>

<div align="center">
<img src="docs/images/fr/editor.png" width="860" alt="L'éditeur d'annotation avec des étapes numérotées, un flou et une bulle">
</div>

## Agents IA (MCP)

PixTray embarque un serveur [MCP](https://modelcontextprotocol.io) local.
**Il est désactivé par défaut** : tu l'actives dans la fenêtre PixTray
(interrupteur « Agents IA ») ou depuis le menu du tray.

```powershell
claude mcp add --scope user pixtray -- "C:\chemin\vers\pixtray.exe" mcp
```

La page **Agents** donne la commande prête à copier pour Claude Code, Codex,
Gemini CLI, VS Code et Grok Build, et sait écrire la config de Claude
Desktop, Cursor, Codex, Gemini et Grok (avec sauvegarde et aperçu avant).
Détails par client : [docs/clients](docs/clients/README.md).

| Outil | Ce que fait l'agent |
|---|---|
| `list_displays`, `list_windows` | Voir quels écrans et fenêtres existent |
| `capture` | Capturer un écran, une fenêtre, une zone ou un seul élément d'interface (avec grille de coordonnées en option) |
| `get_ui_elements` | Lister les boutons, champs et panneaux d'une fenêtre (UI Automation) |
| `ocr` | Lire le texte à l'écran avec ses positions, sans image |
| `wait_for_stable`, `diff_captures` | Attendre que l'écran se stabilise ; voir ce qui a changé entre deux captures |
| `start_recording`, `stop_recording`, `extract_frames` | Enregistrer un court GIF / une vidéo (tu confirmes, tu peux l'arrêter) et en lire les images clés |
| `focus_window`, `restore_focus` | Mettre une fenêtre au premier plan, avec ta confirmation |
| `get_latest`, `get_capture` | Lire tes dernières captures |
| `bundle_create`, `bundle_add`, `bundle_finalize`, `bundle_get`, `bundle_list` | Travailler avec des bundles |
| `get_annotations` | Lire tes étapes numérotées (« 1 = ce bouton, 2 = ce message ») |
| `annotate_capture` | **Annoter une capture** dans les mêmes coordonnées que toi |
| `get_watch_latest` | La dernière capture de `pixtray watch` (ton app après chaque rebuild) |
| `report_bug` | Préparer un rapport de bug en anglais pour PixTray ; tu le relis avant qu'il soit publié |

Chaque outil, ses arguments et un exemple : [référence MCP](docs/reference/mcp-tools.md) (en anglais).

<table>
<tr>
<td width="50%"><img src="docs/images/fr/agent-annotated.png" alt="Capture annotée par un agent avec annotate_capture"></td>
<td width="50%">

L'agent a encadré l'erreur, numéroté les étapes, ajouté une bulle et
**flouté l'e-mail**, en un appel `annotate_capture`. Le résultat est un
document normal : tu le rouvres dans l'éditeur et tu le modifies.

Aucun outil ne clique, ne tape ou ne lance quoi que ce soit, et un test
vérifie qu'il n'en existera jamais. Ce que les agents peuvent faire en
plus de regarder : mettre une fenêtre au premier plan (avec ton accord),
dessiner sur la copie PixTray d'une capture, faire des lots et filmer
l'écran (avec ton accord, cadre visible).

</td>
</tr>
</table>

<div align="center">
<img src="docs/images/fr/agents.png" width="860" alt="La page Agents : activer le MCP et connecter Claude Code, Codex, Cursor...">
</div>

## Sécurité et vie privée

- **Les fenêtres sensibles sont cachées aux agents** :
  gestionnaires de mots de passe, Sécurité Windows, fenêtres protégées,
  PixTray lui-même, plus ta propre liste (apps, titres, ou liste blanche
  stricte). La règle vaut pour les captures en direct, tes captures
  enregistrées, les lots et les liens partagés.
- **Masquage automatique** de tout ce qu'un agent reçoit, images comme
  fichiers qu'il peut ouvrir : clés d'API, jetons, cartes bancaires (Luhn),
  IBAN, champs mot de passe, e-mails en option. L'OCR tourne en local
  (OCR de Windows). C'est au mieux : l'OCR peut rater du texte, la vraie
  protection est la liste des fenêtres cachées. Si un contrôle ne peut
  pas tourner, rien n'est partagé.
- Confirmations (nouveau client, mise au premier plan, écran entier),
  quotas par client, **journal d'audit** de chaque appel, et
  `Ctrl+Alt+Shift+K` pour couper les agents d'un coup.
- **Zéro télémétrie.** PixTray lui-même n'envoie rien nulle part. Le seul
  accès réseau est la vérification des mises à jour sur GitHub, une fois
  par jour, désactivable, sans aucune donnée envoyée ; une mise à jour
  n'est installée que si la clé de publication de PixTray l'a signée. Ce
  que tu laisses voir à un agent part là où son appli l'envoie (souvent
  son fournisseur d'IA).

Modèle de menace : [docs/security/threat-model.md](docs/security/threat-model.md) ·
Signaler une faille : [SECURITY.md](SECURITY.md).

## Installer

1. Télécharger `pixtray-setup-v….exe` depuis les
   [releases](https://github.com/OhLasFar/pixtray/releases) et le lancer.
   Pas besoin d'être admin : il s'installe pour ton compte seulement, avec
   en option « Lancer avec Windows » et « Ajouter au PATH » (pour
   `pixtray mcp`). Sans installeur : `pixtray.exe` ou le zip (portable).
2. L'accueil présente les raccourcis, le profil et les agents ; ensuite
   l'icône rose reste dans le tray (sous « ^ » si Windows la cache,
   glisse-la à côté de l'horloge).
3. Clic gauche = tes captures et les réglages. Clic droit = le menu.

Désinstaller depuis Paramètres Windows > Applications. Tes captures et
réglages restent, sauf si tu choisis de les supprimer.

Windows 10 22H2 ou 11, 64 bits. Les mises à jour s'installent ensuite
toutes seules (vérification de la somme SHA-256 avant de remplacer l'exe).
Le binaire n'est pas encore signé : SmartScreen peut demander « Exécuter
quand même ».

### Linux (serveur MCP seulement)

Le tray, la galerie, Studio et l'overlay de capture restent réservés à
Windows. Sur Linux, `pixtray mcp` liste les écrans et les fenêtres X11 et
capture un écran, une région ou une fenêtre en PNG. Il ne clique pas et
ne tape pas.

**Il faut** une session X11 (`DISPLAY` défini) avec un gestionnaire de
fenêtres, ce qu'a tout bureau. PixTray lit la liste des fenêtres pour
cacher celles que tu bloques ; sur un serveur X nu, sans gestionnaire de
fenêtres, il refuse les captures d'écran et le dit. Sur une session
Wayland, seules les fenêtres des applis X11 (XWayland) se capturent :
écran et région y sont refusés, car PixTray ne voit pas les fenêtres
Wayland natives et ne pourrait donc pas les cacher.

**Compiler.** Installe Rust avec [rustup](https://rustup.rs) (le `cargo`
de la distribution est trop ancien ; la bonne version se télécharge
seule), puis les en-têtes (Debian/Ubuntu) : `libxcb1-dev`,
`libxrandr-dev`, `libdbus-1-dev`, `libpipewire-0.3-dev`, `libwayland-dev`,
`libegl-dev`, `libglib2.0-dev`, `libgbm-dev`, `clang`, `pkg-config`.

```sh
cargo build --release -p pixtray-cli
install -m 755 target/release/pixtray ~/.local/bin/   # ou ailleurs dans le PATH
```

**Activer les agents.** Ils sont éteints par défaut. L'OCR et le masquage
des champs mot de passe ne peuvent pas tourner sous Linux : tant qu'ils
restent activés (le défaut), aucune image n'est partagée
(`REDACTION_FAILED`). Les réglages sont dans
`${XDG_DATA_HOME:-~/.local/share}/PixTray/config.toml` (P et T
majuscules). Les clés absentes gardent leur valeur sûre par défaut :

```sh
dir="${XDG_DATA_HOME:-$HOME/.local/share}/PixTray"
mkdir -p "$dir"
cat > "$dir/config.toml" << 'EOF'
version = 1

[mcp]
enabled = true

[security.redact]
ocr = false
password_fields = false
EOF
```

Le fichier est relu à chaud : pas besoin de redémarrer. Quand PixTray
enregistre un réglage (une réponse « toujours », par exemple), il réécrit
tout le fichier avec les valeurs par défaut et sans les commentaires. Si
les agents restent éteints, `pixtray mcp` affiche le chemin du fichier
qu'il lit vraiment.

**Brancher un agent.** `pixtray connect` liste les clients pris en charge
et la commande ou le fichier pour chacun, par exemple
`pixtray connect claude-code`. `pixtray connect --test` vérifie
l'installation. `pixtray mcp` lance l'appli en arrière-plan si elle ne
tourne pas ; elle continue ensuite (arrêt : `pkill -x pixtray`).

**Demande de permission.** Le premier appel d'un nouvel agent te demande
ton accord. Avec `zenity`, une fenêtre propose « pour cette session »,
« toujours » ou « refuser ». Sans lui (ou sans affichage), lance
`pixtray consent` dans un terminal pour voir la question, puis
`pixtray consent allow`, `always` ou `deny`. Sans réponse sous 45
secondes, c'est un refus. La demande montre le programme qui demande (lu
dans `/proc`), pas seulement le nom que l'agent se donne.

`get_ui_elements`, `ocr`, `focus_window`, `restore_focus` et
l'enregistrement répondent `UNSUPPORTED_ON_PLATFORM`, comme la `capture`
d'un élément d'interface. `extract_frames` ne lit que les GIF déjà dans
l'historique. Hors MCP, seule `pixtray capture --kind display --out FICHIER`
marche sous Linux (ta propre capture plein écran, sans règles d'agent).
Les données restent privées à ton compte (dossier en mode 0700). Détail :
[référence MCP](docs/reference/mcp-tools.md#linux).

<div align="center">
<img src="docs/images/fr/profile.png" width="860" alt="Réglages : profil après capture Auto, Amis, Agent ou Annoter">
</div>

## Compiler

```powershell
cargo build --release -p pixtray-cli     # target\release\pixtray.exe
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
```

Rust est fixé par `rust-toolchain.toml`. Une release se publie en poussant
un tag `v*` : GitHub Actions teste, compile et publie l'exe, le zip et
`SHA256SUMS.txt` ([release.yml](.github/workflows/release.yml)).

| Crate | Rôle |
|---|---|
| `pixtray-cli` | Le binaire `pixtray` : tray, `ui`, `edit`, `capture`, `mcp`, `connect`... |
| `pixtray-app` | Tray, fenêtre PixTray (WebView2), éditeur, agents, mises à jour |
| `pixtray-capture` | Captures (Windows Graphics Capture, repli GDI ; X11 via xcap sous Linux) et export |
| `pixtray-annotate` | Modèle d'annotation et rendu (tiny-skia, cosmic-text) |
| `pixtray-mcp` | Serveur MCP ([rmcp](https://github.com/modelcontextprotocol/rust-sdk)), contrat des outils |
| `pixtray-security` | Listes de fenêtres, masquage, OCR, audit, quotas |
| `pixtray-store` | Historique (SQLite + FTS5) et rétention |
| `pixtray-bundle` | Format bundle (`manifest.json`) |
| `pixtray-ipc` | IPC local : tube nommé Windows, ou socket Unix en mode 0600 |
| `pixtray-core` | Config et types partagés |

Architecture : [docs/architecture.md](docs/architecture.md) ·
Interface : [docs/UI.md](docs/UI.md) · Contribuer : [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

[GPL-3.0-or-later](LICENSE). Les dépendances gardent leurs licences ;
`cargo-deny` vérifie qu'aucune n'est incompatible ([deny.toml](deny.toml)).
