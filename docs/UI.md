# Interface PixTray

La fenêtre PixTray (`pixtray ui`, clic gauche sur l'icône du tray) suit
le système visuel de ZoneLock (Dispattern V2, voir
`ZoneLock/docs/UI.md`) avec un seul changement : l'accent est **rose
électrique**. Tout nouvel écran utilise ces jetons et composants ; si
quelque chose ne rentre pas, compléter ce fichier d'abord.

## Jetons

| Jeton | Valeur | Rôle |
|---|---|---|
| `--dp-bg` | `#09080b` | fenêtre |
| `--dp-void` | `#050407` | fond des miniatures |
| `--dp-card` | `#131016` | cartes, champs |
| `--dp-elevated` | `#1b171f` | survol, menus, toasts |
| `--dp-muted-bg` | `#241e28` | interrupteur éteint |
| `--dp-fg` | `#f1eef2` | texte |
| `--dp-muted` | `#9a8f9e` | aides, libellés |
| `--dp-primary` | `#ff2d95` | accent, sélection, focus |
| `--dp-primary-fg` | `#1f0011` | texte sur l'accent |
| `--dp-accent` | accent 16 % | nav active, sélection |
| `--dp-ice` | `#ffb3da` | infos, liens |
| `--dp-ok` `--dp-warn` `--dp-danger` | `#34d399` `#fbbf24` `#f43f5e` | statuts |

Sombre uniquement. Polices Figtree (texte), Syne (titres), JetBrains
Mono (libellés, chiffres), embarquées en data URI (licences
`crates/pixtray-app/src/web/fonts/OFL.txt`). Fond statique (halo +
grille 48 px), pas d'animation de fond.

## Pages

- **Mes captures** : barre de recherche (nom, app, titre, dossier), tri,
  taille des miniatures (curseur, retenue par machine), puces de
  dossiers (Toutes, Sans dossier, dossiers, + Nouveau dossier), grille
  groupée par jour.
  - Clic = sélectionne, Ctrl = ajoute/retire, Maj = plage, glisser sur
    le vide = rectangle de sélection, Ctrl+A, Échap.
  - Survol d'une miniature : copier l'image, copier la référence agent,
    annoter, supprimer, menu « … » (voir en grand, ouvrir, Explorateur,
    renommer, déplacer, épingler). Clic droit = même menu.
  - Barre de sélection en bas : Copier, Références, Bundle, Déplacer,
    Supprimer.
  - Glisser des miniatures sur une puce de dossier = déplacer.
  - Double-clic / Entrée = visionneuse (flèches, Échap).
  - Raccourcis : Ctrl+C image(s), Ctrl+Maj+C références, F2 renommer,
    E annoter, Suppr supprimer.
- **Bundles** : liste, copier le chemin, ouvrir.
- **Réglages** : Général, Capture, Raccourcis (cases d'enregistrement de
  touches), Profil après capture (Auto / Amis / Agent / Annoter + apps
  « agent »), Agents (MCP), Sécurité, Stockage, À propos. Chaque
  changement s'applique tout de suite (toast « Enregistré ») ; une
  règle refusée est annulée avec un toast rouge.

## PixTray Studio (éditeur)

`pixtray edit <image>` (Annoter, menu du tray, galerie). Même jetons.

- Barre du haut : fichier (point rose = non enregistré), annuler /
  rétablir, zoom (ajusté tant qu'on ne zoome pas soi-même), Copier,
  Référence, **Enregistrer** (primaire), menu « … » (enregistrer sous,
  bundle, envoyer à l'agent, étapes en Markdown).
- Palette d'outils à gauche (raccourci affiché sur chaque bouton),
  barre d'options contextuelle (couleurs, épaisseur, opacité, remplir,
  coins, pointe et courbure, taille / gras / bulle / contour du texte,
  intensité du flou, taille des blocs, couleur du masque).
- Panneau à droite : calques (sélection, monter / descendre,
  supprimer), étapes pour l'agent (commentaires éditables), image
  (rotation, miroir, taille d'export, plein cadre).
- Barre d'état : x, y en pixels de l'image, zone en cours, sélection,
  taille d'export. Ce sont les coordonnées d'`annotate_capture`.
- Tout s'affiche en direct pendant le geste, effets compris.

## Comportement

- Les dossiers sont de vrais dossiers sous `captures/`. Renommer ou
  déplacer change le fichier sur le disque et la base ensemble ; le
  document d'annotation suit l'image. Jamais d'écrasement : `nom (2)`.
- Supprimer passe toujours par une confirmation (pas de corbeille).
- Le jeton HTTP MCP n'est jamais envoyé à la page.
- Une deuxième ouverture (tray, notification) amène la fenêtre déjà
  ouverte sur la bonne page et sélectionne la capture.
