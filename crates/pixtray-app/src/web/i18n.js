// PixTray pages: French source strings, English table. The host sends the
// resolved language (`en` or `fr`); in English every text node and the
// title / placeholder / aria-label attributes the page shows are
// translated as they appear (a MutationObserver), so page code keeps
// writing plain strings. Markup strings go through I18N.html().
(() => {
'use strict';
const EN = {
  'Projecteur': 'Spotlight', 'Loupe': 'Magnifier', 'Assombrir': 'Darken',
  'Planche': 'Contact sheet',
  // text search (U3)
  'Recherche dans le texte': 'Search in the text',
  'PixTray lit le texte de tes captures sur ce PC (OCR de Windows, rien n’est envoyé) pour que la recherche de Mes captures le trouve. Les secrets sont masqués avant d’être enregistrés.': 'PixTray reads the text of your captures on this PC (Windows OCR, nothing is sent) so the My captures search finds it. Secrets are masked before it is stored.',
  'Lire le texte des captures': 'Read the text of captures',
  'En arrière-plan, quelques captures à la fois.': 'In the background, a few captures at a time.',
  // MCP over HTTP (M9)
  'Accès HTTP (URL)': 'HTTP access (URL)',
  'Pour les clients qui veulent une URL, ou un agent dans WSL ou un conteneur. Seulement sur 127.0.0.1, avec un jeton secret. OFF par défaut.': 'For clients that want a URL, or an agent in WSL or a container. 127.0.0.1 only, with a secret token. OFF by default.',
  'Nouveau jeton': 'New token', 'Liens de bundles': 'Bundle links', 'Un agent en SSH ou sur une autre machine peut recevoir un lien signé vers un bundle (images masquées, valable 1 h au plus).': 'An agent over SSH or on another machine can get a signed link to a bundle (masked images, valid 1 h at most).', 'Révoquer tous les liens': 'Revoke all links', 'Révoquer tous les liens ?': 'Revoke all links?', 'Chaque lien de bundle déjà donné à un agent cessera de fonctionner tout de suite.': 'Every bundle link already given to an agent stops working right away.', 'Révoquer': 'Revoke', 'Créer un nouveau jeton ?': 'Create a new token?',
  'Les clients configurés avec l’ancien jeton seront refusés jusqu’à ce que tu leur donnes le nouveau.': 'Clients set up with the old token are refused until you give them the new one.',
  'en écoute': 'listening', 'arrêté': 'stopped', 'Serveur HTTP': 'HTTP server', 'Désactivé.': 'Off.', 'Port': 'Port',
  'Sur 127.0.0.1 uniquement. Change-le si un autre programme l’utilise.': 'On 127.0.0.1 only. Change it if another program uses it.',
  // welcome (U2)
  'Bienvenue dans PixTray': 'Welcome to PixTray', 'Bienvenue': 'Welcome',
  'PixTray vit dans le tray, près de l’horloge. Un seul raccourci suffit :': 'PixTray lives in the tray, next to the clock. One shortcut is all you need:',
  'Capturer': 'Capture',
  'La zone grise apparaît : choisis Capture, GIF ou Vidéo, puis Zone, Fenêtre ou Écran. Image + fichier + chemin partent dans le presse-papiers : colle dans un chat pour l’image, dans un terminal pour le chemin.': 'The screen dims: pick Screenshot, GIF or Video, then Region, Window or Screen. Image + file + path go to the clipboard: paste into a chat for the image, into a terminal for the path.',
  'Windows garde Impr. écran pour l’Outil Capture': 'Windows keeps Print Screen for the Snipping Tool',
  'Rends-la à PixTray (réglage Windows, réversible).': 'Give it to PixTray (a Windows setting, reversible).',
  'Reprendre Impr. écran': 'Take back Print Screen',
  'Clic gauche sur l’icône = tes captures. Clic droit = menu. Raccourcis modifiables dans Réglages > Raccourcis.': 'Left click on the icon = your captures. Right click = menu. Shortcuts can be changed in Settings > Shortcuts.',
  'Après une capture, PixTray copie :': 'After a capture, PixTray copies:',
  'Presse-papiers (recommandé)': 'Clipboard (recommended)',
  'Changeable à tout moment : clic droit sur l’icône > Profil.': 'Change it any time: right click on the icon > Profile.',
  'Que copier après une capture ?': 'What to copy after a capture?',
  'Agents IA': 'AI agents',
  'Désactivé par défaut : rien n’est visible tant que tu n’actives pas.': 'Off by default: nothing is visible until you turn it on.',
  'Fenêtres sensibles cachées (gestionnaires de mots de passe…), secrets masqués.': 'Sensitive windows hidden (password managers…), secrets masked.',
  'Confirmation avant de mettre une fenêtre au premier plan, journal de tout ce qu’ils ont vu.': 'Confirmation before bringing a window to the front, a log of everything they saw.',
  'Agents autorisés': 'Agents allowed', 'Agents désactivés': 'Agents off',
  'Connecte maintenant ton client.': 'Now connect your client.',
  'Tu pourras les activer plus tard dans Agents (MCP).': 'You can turn them on later in Agents (MCP).',
  'Autoriser les agents': 'Allow agents',
  'Passer': 'Skip', 'Précédent': 'Back', 'Suivant': 'Next', 'Terminer': 'Done',
  'Les raccourcis, le profil et les agents en trois écrans.': 'Shortcuts, profile and agents in three screens.',
  'Revoir l’accueil': 'Show the welcome again',
  // navigation, page heads
  'Bibliothèque': 'Library', 'Mes captures': 'My captures', 'Bundles': 'Bundles', 'Réglages': 'Settings',
  'Général': 'General', 'Capture': 'Capture', 'Raccourcis': 'Shortcuts', 'Profil après capture': 'After-capture profile',
  'Agents (MCP)': 'Agents (MCP)', 'Agents': 'Agents', 'Agents IA (MCP)': 'AI agents (MCP)', 'Sécurité': 'Security',
  'Sécurité et vie privée': 'Security and privacy', 'Stockage': 'Storage', 'À propos': 'About',
  'Clic pour sélectionner, Ctrl/Maj pour en prendre plusieurs, glisse sur un dossier pour ranger. Double-clic pour voir en grand.': 'Click to select, Ctrl/Shift to pick several, drag onto a folder to file them. Double-click to view large.',
  'Un bundle = un dossier + manifest.json : un seul chemin pour donner plusieurs captures à un agent.': 'A bundle = a folder + manifest.json: one path to hand several captures to an agent.',
  'Démarrage, langue et journal.': 'Startup, language and log.', 'Format, minuteur, curseur et nommage des fichiers.': 'Format, timer, cursor and file naming.',
  'Un raccourci de capture, un coupe-circuit pour les agents.': 'One capture shortcut, one kill switch for the agents.',
  'Ce qui arrive après une capture lancée depuis le tray.': 'What happens after a capture started from the tray.',
  'Les agents voient l’écran et peuvent mettre une fenêtre au premier plan. Jamais de clic, jamais de frappe.': 'Agents see the screen and can bring a window to the front. Never a click, never a keystroke.',
  'Ce que les agents ne voient jamais, et la trace de tout ce qu’ils ont vu.': 'What agents never see, and a record of everything they saw.',
  'Combien de temps garder les captures.': 'How long to keep captures.',
  'Clic droit sur l’icône du tray = menu': 'Right click on the tray icon = menu',
  // add-ons
  'Applications': 'Apps', 'Extensions': 'Add-ons',
  'Des compagnons de PixTray, installés directement depuis leurs releases GitHub.': 'PixTray companions, installed straight from their GitHub releases.',
  'Le compagnon qui donne des mains à tes agents : PixTray leur montre l’écran, PixPilot peut cliquer, taper et scroller, y compris dans une fenêtre en arrière-plan. Uniquement pendant une session que tu armes toi-même, avec arrêt d’urgence ; les surfaces sensibles restent refusées.': 'The companion that gives your agents hands: PixTray shows them the screen, PixPilot can click, type and scroll, including in a background window. Only during a session you arm yourself, with an emergency stop; sensitive surfaces stay refused.',
  'Comment ça marche': 'How it works',
  '« Installer » télécharge l’installateur officiel depuis GitHub, vérifie son empreinte SHA-256 avec le SHA256SUMS.txt de la release, puis le lance. Même règle que les mises à jour de PixTray : api.github.com et github.com uniquement, rien sur toi n’est envoyé.': '"Install" downloads the official installer from GitHub, checks its SHA-256 fingerprint against the release\u2019s SHA256SUMS.txt, then runs it. Same rule as PixTray updates: api.github.com and github.com only, nothing about you is sent.',
  'non installé': 'not installed', 'installé': 'installed', 'installée': 'installed', 'Installé': 'Installed',
  'Pas encore installé': 'Not installed yet', 'PixTray (tray) ne répond pas.': 'PixTray (tray) is not answering.',
  'Mettre à jour': 'Update', 'Réinstaller': 'Reinstall', 'Installer': 'Install', 'État': 'Status', 'Vérifier': 'Check',
  'Contrôle agent': 'Agent control', 'armé': 'armed', 'En cours': 'Running', 'en cours': 'running',
  'Activer': 'Enable', 'Désactiver': 'Disable', 'Démarrer': 'Start', 'Quitter': 'Quit', 'Désinstaller': 'Uninstall',
  'PixPilot peut cliquer, taper et scroller, y compris en arrière-plan. Arrêt d’urgence : Ctrl+Alt+F10.': 'PixPilot can click, type and scroll, including in the background. Emergency stop: Ctrl+Alt+F10.',
  'Démarre PixPilot d’abord : l’arrêt d’urgence Ctrl+Alt+F10 doit être enregistré pour armer.': 'Start PixPilot first: the Ctrl+Alt+F10 emergency stop must be registered before arming.',
  'Le résident PixPilot vit dans le tray, près de l’horloge.': 'The PixPilot resident lives in the tray, next to the clock.',
  'Aucun résident : PixPilot ne tourne pas.': 'No resident: PixPilot is not running.',
  'Démarrer avec Windows': 'Start with Windows', 'Lance PixPilot à la connexion.': 'Launches PixPilot at sign-in.',
  'Config MCP': 'MCP config', 'À coller dans la config de ton client MCP.': 'Paste into your MCP client config.',
  'Retire PixPilot de ce PC ; son désinstallateur demande confirmation.': 'Removes PixPilot from this PC; its uninstaller asks for confirmation.',
  'Autoriser les agents IA': 'Allow AI agents', 'Autoriser les agents IA ?': 'Allow AI agents?', 'Autoriser': 'Allow',
  // common
  'Annuler': 'Cancel', 'Supprimer': 'Delete', 'Renommer': 'Rename', 'Créer': 'Create', 'Copier': 'Copy', 'Ajouter': 'Add',
  'Ouvrir': 'Open', 'Retirer': 'Remove', 'Aucun': 'None', 'Aucun.': 'None.', 'Nom': 'Name', 'Enregistré': 'Saved',
  'Écrire': 'Write', 'Tester': 'Test', 'Test en cours…': 'Testing…', 'Par défaut': 'Default', 'Plus': 'More',
  'Appuie sur la combinaison…': 'Press the combination…', 'Appuie sur la combinaison… (Échap = annuler)': 'Press the combination… (Esc = cancel)',
  'Ajoute Ctrl, Alt, Shift ou Win : une touche seule serait prise dans toutes les apps.': 'Add Ctrl, Alt, Shift or Win: a single key would be taken in every app.',
  // gallery
  'à l’instant': 'just now', 'Aujourd’hui': 'Today', 'Hier': 'Yesterday',
  'Supprimer cette capture ?': 'Delete this capture?', 'Nouveau nom': 'New name', 'Nouveau dossier': 'New folder',
  'Nom du dossier': 'Folder name', 'Nom (facultatif, ex. bug-login)': 'Name (optional, e.g. bug-login)', 'Créer le bundle': 'Create the bundle',
  'Les images sont copiées dans un dossier avec un manifest.json. Son chemin est copié : colle-le à ton agent.': 'The images are copied into a folder with a manifest.json. Its path is copied: paste it to your agent.',
  'Déplacer vers': 'Move to', 'Sans dossier': 'No folder', 'Nouveau dossier…': 'New folder…', 'Copier l’image': 'Copy the image',
  'Copier la référence agent': 'Copy the agent reference', 'Annoter': 'Annotate', 'Créer un bundle pour l’agent': 'Create a bundle for the agent',
  'Voir en grand': 'View large', 'Entrée': 'Enter', 'Ouvrir avec Windows': 'Open with Windows', 'Afficher dans l’Explorateur': 'Show in Explorer',
  'Déplacer vers…': 'Move to…', 'Ne plus épingler': 'Unpin', 'Épingler (jamais nettoyée)': 'Pin (never cleaned up)', 'Suppr': 'Del',
  'Renommer le dossier': 'Rename the folder', 'Tout sélectionner': 'Select all', 'Supprimer le dossier': 'Delete the folder',
  '1 sélectionnée': '1 selected', 'Références': 'References', 'Référence': 'Reference', 'Bundle': 'Bundle', 'Déplacer': 'Move',
  'Tout désélectionner (Échap)': 'Deselect all (Esc)', 'aperçu…': 'preview…', 'Sélectionner': 'Select', 'Plus d’actions': 'More actions',
  'épinglée': 'pinned', 'annotée': 'annotated', 'agent': 'agent',
  'Rechercher (nom, app, titre, dossier, texte)': 'Search (name, app, title, folder, text)',
  'Plus récentes': 'Newest', 'Plus anciennes': 'Oldest', 'Taille': 'Size', 'Toutes': 'All', 'Rien ici': 'Nothing here',
  'Pas encore de capture': 'No capture yet', 'Change de dossier ou de recherche, ou glisse des captures ici depuis « Toutes ».': 'Pick another folder or search, or drag captures here from “All”.',
  'sélectionner le jour': 'select the day', 'Fermer (Échap)': 'Close (Esc)', 'Copier la référence': 'Copy the reference', 'Explorateur': 'Explorer',
  // bundles
  'Tes bundles': 'Your bundles', 'Sélectionne plusieurs captures puis « Bundle » pour en créer un.': 'Select several captures, then “Bundle” to create one.',
  'Ouvrir le dossier': 'Open the folder', 'Images': 'Images', 'Créé': 'Created', 'Aucun bundle pour l’instant.': 'No bundle yet.',
  'Copier le chemin': 'Copy the path', 'en cours': 'open',
  // general
  'Démarrage': 'Startup', 'Démarrer avec Windows': 'Start with Windows', 'PixTray se lance à l’ouverture de session, discrètement dans le tray.': 'PixTray starts when you sign in, quietly in the tray.',
  'Langue et journal': 'Language and log', 'Langue': 'Language', 'Suit Windows par défaut. Le menu du tray change au prochain démarrage.': 'Follows Windows by default. The tray menu changes at the next start.',
  'Selon Windows': 'Same as Windows', 'Thème': 'Theme', 'Cette fenêtre et l’éditeur. Selon Windows suit le mode des applications.': 'This window and the editor. Same as Windows follows the app mode.',
  // accessibility (U4)
  'Espace utilisé': 'Space used', 'Images PNG': 'PNG images', 'Images JPEG': 'JPEG images', 'Images WebP': 'WebP images', 'Vidéos MP4': 'MP4 videos', 'Autres': 'Other',
  'Enregistrer le micro': 'Record the microphone',
  'Enregistrements (GIF et vidéo)': 'Recordings (GIF and video)', 'Valent pour les enregistrements lancés depuis la barre de capture et par les agents.': 'Apply to recordings started from the capture bar and by agents.',
  'Images par seconde (GIF)': 'Frames per second (GIF)', 'Plus haut = plus fluide, fichier plus lourd.': 'Higher = smoother, bigger file.', 'Largeur maximale (GIF)': 'Maximum width (GIF)', 'Les GIF plus larges sont réduits.': 'Wider GIFs are scaled down.',
  'Images par seconde (vidéo)': 'Frames per second (video)', 'Qualité vidéo': 'Video quality', 'Standard convient au texte à l’écran.': 'Standard suits on-screen text.', 'Légère': 'Light', 'Standard': 'Standard', 'Haute': 'High',
  'Micro': 'Microphone', 'Aucun (pas de son)': 'None (no sound)', 'Micro par défaut': 'Default microphone', 'Micro débranché': 'Microphone unplugged', 'Micro (vidéo)': 'Microphone (video)', 'Le son du micro est ajouté aux vidéos MP4. Un agent doit le demander et tu confirmes à part.': 'The microphone sound is added to MP4 videos. An agent must ask for it and you confirm separately.',
  'Affichage': 'View', 'Grille': 'Grid', 'Liste': 'List',
  'Taille des vignettes': 'Thumbnail size', 'Trier': 'Sort', 'Sélection': 'Selection', 'Précédente': 'Previous', 'Suivante': 'Next',
  'Clic droit ou Maj+F10 : actions du dossier': 'Right click or Shift+F10: folder actions', 'Ctrl+Maj+C': 'Ctrl+Shift+C', 'Ctrl+Maj+S': 'Ctrl+Shift+S', 'Ctrl+Maj+M': 'Ctrl+Shift+M',
  'Sombre': 'Dark', 'Clair': 'Light', 'Niveau du journal': 'Log level', 'Fichiers dans le dossier logs, jamais envoyés.': 'Files in the logs folder, never sent.',
  'Erreurs': 'Errors', 'Avertissements': 'Warnings', 'Normal': 'Normal', 'Détaillé': 'Detailed',
  // capture
  'Image': 'Image', 'Format': 'Format', 'PNG = net et sans perte. JPEG/WebP = plus léger.': 'PNG = sharp and lossless. JPEG/WebP = lighter.',
  'Qualité JPEG / WebP': 'JPEG / WebP quality', 'Minuteur par défaut': 'Default timer', 'Délai avant la capture (menu du tray).': 'Delay before the capture (tray menu).',
  'Inclure le curseur': 'Include the cursor', 'Fichiers': 'Files', 'Dossier': 'Folder',
  'Vide = dossier PixTray (captures). Un autre dossier sort de la galerie.': 'Empty = PixTray folder (captures). Another folder leaves the gallery.',
  'dossier PixTray\\captures': 'PixTray folder\\captures', 'Nommage': 'Naming',
  // shortcuts
  'Raccourcis globaux': 'Global shortcuts', 'Clique une case puis appuie sur la combinaison. Pris en compte au prochain démarrage de PixTray.': 'Click a box, then press the combination. Applied the next time PixTray starts.',
  'Image + fichier + chemin : l’app où tu colles choisit le format.': 'Image + file + path: the app you paste into picks the format.',
  'Couper l’accès des agents': 'Cut agent access', 'Coupe le MCP tout de suite, où que tu sois.': 'Turns MCP off right away, wherever you are.',
  'Impr. écran ouvre l’Outil Capture': 'Print Screen opens the Snipping Tool',
  'Windows garde la touche pour sa propre capture : ton raccourci PixTray ne répondra pas. Rends-la à PixTray (réglage Windows, réversible).': 'Windows keeps the key for its own capture: your PixTray shortcut will not answer. Give it to PixTray (a Windows setting, reversible).',
  'Win+Maj+S reste à Windows': 'Win+Shift+S stays with Windows',
  'Ce combo appartient à l’Outil Capture : aucune application ne peut s’en emparer. Pour garder le réflexe, remappe-le vers ton raccourci PixTray avec PowerToys Keyboard Manager ou AutoHotkey.': 'That combo belongs to the Snipping Tool: no application can take it over. To keep the reflex, remap it to your PixTray shortcut with PowerToys Keyboard Manager or AutoHotkey.',
  'Guide de remappage': 'Remap guide',
  'Dans « Mes captures »': 'In “My captures”',
  // profile
  'Profil par défaut': 'Default profile', 'Choisi aussi dans le menu du tray (clic droit > Profil).': 'Also set from the tray menu (right click > Profile).',
  'Presse-papiers': 'Clipboard',
  'Image + fichier + chemin en une fois : colle dans un chat pour l’image, dans un terminal pour le chemin.': 'Image + file + path in one go: paste into a chat for the image, into a terminal for the path.',
  'Ouvre l’éditeur : dessine, floute, numérote, puis envoie.': 'Opens the editor: draw, blur, number, then send.',
  'Référence copiée pour l’agent': 'Reference copied for the agent', 'Chemin Windows': 'Windows path',
  '@chemin (Claude Code, Cursor)': '@path (Claude Code, Cursor)', 'Plusieurs captures = une référence par ligne.': 'Several captures = one reference per line.',
  // agents
  'Accès des agents': 'Agent access', 'OFF par défaut. Tant que c’est OFF, chaque outil répond MCP_DISABLED.': 'OFF by default. While it is OFF, every tool answers MCP_DISABLED.',
  'Autoriser les agents IA (MCP)': 'Allow AI agents (MCP)', 'Voir l’écran, lister les fenêtres, focus. Jamais de clic ni de frappe.': 'See the screen, list windows, focus. Never a click or a keystroke.',
  'Notifier chaque capture d’agent': 'Notify every agent capture', 'Une notification Windows à chaque image prise par un agent.': 'A Windows notification for every image an agent takes.',
  'Connecter un agent': 'Connect an agent', 'Copie la commande dans ton terminal, ou laisse PixTray écrire la config (sauvegarde + aperçu avant).': 'Copy the command into your terminal, or let PixTray write the config (backup + preview first).',
  'Copier la commande': 'Copy the command', 'Copier la commande HTTP': 'Copy the HTTP command', 'Écrire la config…': 'Write the config…', 'doc': 'docs',
  'Confirmations et limites': 'Confirmations and limits', 'Nouveau client': 'New client', 'Demander la première fois qu’un agent se connecte.': 'Ask the first time an agent connects.',
  'Mise au premier plan': 'Bring to front', 'Demander avant qu’un agent change de fenêtre.': 'Ask before an agent switches windows.',
  'Écran entier': 'Whole screen', 'Demander avant une capture de tout l’écran.': 'Ask before a capture of the whole screen.',
  'Captures par minute et par client': 'Captures per minute and per client', '0 = illimité.': '0 = unlimited.',
  'Ignorer toutes les demandes d’autorisation de l’agent': 'Bypass all agent permission prompts',
  'Chaque demande est approuvée automatiquement.': 'Every prompt is approved automatically.',
  'attention': 'warning',
  'L’agent agit sans demander ; le journal, le masquage et les listes de blocage s’appliquent toujours.': 'The agent acts without asking; logging, masking and the deny lists still apply.',
  'Autorisations permanentes': 'Permanent permissions', 'Données avec « Toujours » dans une confirmation. Retire une ligne pour que PixTray redemande, ou oublie un agent entier.': 'Given with “Always” in a confirmation. Remove a line so PixTray asks again, or forget a whole agent.',
  'Voir l’écran (premier contact)': 'See the screen (first contact)', 'Filmer l’écran': 'Record the screen', 'Préparer un rapport de bug': 'Prepare a bug report', 'Capturer l’écran entier': 'Capture the whole screen', 'Mettre au premier plan': 'Bring to the front', 'Oublier cet agent': 'Forget this agent',
  'Données avec « Toujours » dans une confirmation.': 'Given with “Always” in a confirmation.', 'Aucune pour l’instant.': 'None yet.',
  // security
  'Fenêtres que les agents voient': 'Windows agents can see',
  'Toujours cachés : gestionnaires de mots de passe, Sécurité Windows, fenêtres protégées, PixTray.': 'Always hidden: password managers, Windows Security, protected windows, PixTray.',
  'Tout sauf la liste': 'Everything but the list', 'Les agents voient tout, sauf les apps et titres bloqués ci-dessous.': 'Agents see everything except the apps and titles blocked below.',
  'Seulement la liste': 'Only the list', 'Les agents ne voient que les apps autorisées.': 'Agents only see the allowed apps.', 'liste vide': 'empty list',
  'Les agents ne verront aucune fenêtre.': 'Agents will not see any window.', 'Apps bloquées': 'Blocked apps', 'Nom du programme, ex. KeePassXC.exe': 'Program name, e.g. KeePassXC.exe',
  'Aucune app en plus des blocages intégrés.': 'No app beyond the built-in blocks.', 'Titres bloqués': 'Blocked titles', 'Expression régulière sur le titre de la fenêtre.': 'Regular expression on the window title.',
  'Aucun titre bloqué.': 'No blocked title.', 'Apps autorisées (mode liste)': 'Allowed apps (list mode)', 'Utilisé seulement en mode « Seulement la liste ».': 'Used only in “Only the list” mode.',
  'Aucune app autorisée.': 'No allowed app.', 'Masquage automatique': 'Automatic redaction', 'Appliqué à la copie envoyée à l’agent. L’agent ne peut pas le désactiver.': 'Applied to the copy sent to the agent. The agent cannot turn it off.',
  'Masquer les secrets': 'Hide secrets', 'Clés d’API, jetons, cartes, IBAN…': 'API keys, tokens, cards, IBANs…', 'Lire l’image (OCR local)': 'Read the image (local OCR)',
  'Trouve les secrets écrits dans l’image. Rien ne sort du PC.': 'Finds secrets written in the image. Nothing leaves the PC.', 'Champs mot de passe': 'Password fields',
  'Masque les champs mot de passe des fenêtres.': 'Masks password fields in windows.', 'Adresses e-mail': 'Email addresses', 'Motifs en plus': 'Extra patterns',
  'Expressions régulières masquées en plus des règles intégrées.': 'Regular expressions masked on top of the built-in rules.', 'Exceptions': 'Exceptions', 'Textes jamais masqués.': 'Text never masked.',
  'App': 'App', 'largeur': 'width', 'hauteur': 'height', 'Aucune zone. Exemple : la barre d’adresse de chrome.exe.': 'No zone. Example: the address bar of chrome.exe.',
  'Zones toujours masquées': 'Always-masked zones', 'Relatives à la fenêtre, en pixels. Largeur 0 = toute la largeur.': 'Relative to the window, in pixels. Width 0 = the full width.',
  'Journal des agents': 'Agent log', 'Chaque appel d’agent : heure, client, outil, cible, résultat. Jamais les images.': 'Every agent call: time, client, tool, target, result. Never the images.',
  'Rafraîchir': 'Refresh', 'Heure': 'Time', 'Client': 'Client', 'Outil': 'Tool', 'Cible': 'Target', 'Résultat': 'Result', 'Aucun appel d’agent enregistré.': 'No agent call recorded.',
  // storage, about, updates
  'Nettoyage automatique': 'Automatic cleanup', 'Les captures épinglées ne sont jamais supprimées.': 'Pinned captures are never deleted.', 'Garder les captures': 'Keep captures',
  '0 = toujours.': '0 = forever.', 'jours': 'days', 'Taille maximale': 'Maximum size', '0 = illimité. Les plus anciennes partent d’abord.': '0 = unlimited. The oldest go first.',
  'Gio': 'GiB', 'Nettoyer maintenant': 'Clean up now', 'Applique les règles ci-dessus tout de suite.': 'Applies the rules above right away.', 'Nettoyer': 'Clean up',
  'Nettoyer maintenant ?': 'Clean up now?', 'Les captures hors règles (non épinglées) sont supprimées du disque.': 'Captures outside the rules (not pinned) are deleted from the disk.',
  'Dossier PixTray': 'PixTray folder', 'Réinitialiser': 'Reset', 'Remet tous les réglages par défaut. Le MCP repasse sur OFF. Tes captures ne bougent pas.': 'Puts every setting back to default. MCP goes back to OFF. Your captures stay.',
  'Tout réinitialiser ?': 'Reset everything?', 'Code source': 'Source code', 'Mises à jour': 'Updates',
  'PixTray regarde une fois par jour sur GitHub s’il existe une nouvelle version. C’est son seul accès réseau ; rien sur toi n’est envoyé.': 'PixTray checks GitHub once a day for a new version. It is its only network access; nothing about you is sent.',
  'Vérifier maintenant': 'Check now', 'Vérification…': 'Checking…', 'à jour': 'up to date', 'erreur': 'error', 'Installer et redémarrer': 'Install and restart',
  'Pas encore vérifié.': 'Not checked yet.', 'Vérifier automatiquement': 'Check automatically', 'Une fois par jour, en arrière-plan.': 'Once a day, in the background.',
  // studio
  'Sélection': 'Select', 'Stylo': 'Pen', 'Surligneur': 'Highlighter', 'Gomme': 'Eraser', 'Rectangle': 'Rectangle', 'Ellipse': 'Ellipse', 'Ligne': 'Line',
  'Flèche': 'Arrow', 'Texte': 'Text', 'Étape numérotée': 'Numbered step', 'Flou': 'Blur', 'Pixeliser': 'Pixelate', 'Masquer': 'Redact', 'Recadrer': 'Crop',
  'Autre couleur': 'Other colour', 'Épaisseur': 'Width', 'Opacité': 'Opacity', 'Remplir': 'Fill', 'Coins': 'Corners', 'Pointe pleine': 'Solid head', 'Forme de la pointe': 'Arrow head',
  'Pointe ouverte': 'Open head', 'Courbure': 'Curve', 'Gras': 'Bold', 'Bulle': 'Bubble', 'Contour': 'Outline', 'Intensité': 'Strength',
  'Taille des blocs': 'Block size', 'Couleur du masque': 'Mask colour', 'Clique ou glisse sur un objet pour l’effacer': 'Click or drag over an object to erase it',
  'Glisse pour recadrer · Entrée ou relâcher = appliquer · « Plein cadre » pour annuler': 'Drag to crop · Enter or release = apply · “Full frame” to undo',
  'Glisser = déplacer · poignées = redimensionner (Maj = proportions) · Ctrl+D dupliquer · flèches = 1 px': 'Drag = move · handles = resize (Shift = keep ratio) · Ctrl+D duplicate · arrows = 1 px',
  'Trait': 'Stroke', 'Surlignage': 'Highlight', 'Pixelisation': 'Pixelation', 'Masque': 'Mask', 'Étape': 'Step',
  'Rien encore. Choisis un outil à gauche et dessine sur l’image.': 'Nothing yet. Pick a tool on the left and draw on the image.',
  'Monter': 'Move up', 'Descendre': 'Move down', 'Étapes pour l’agent': 'Steps for the agent', 'Commentaire (ex. « clique ici »)': 'Comment (e.g. “click here”)',
  'Enregistrer sous…': 'Save as…', 'Ajouter au bundle': 'Add to the bundle', 'Envoyer à l’agent (bundle + chemin)': 'Send to the agent (bundle + path)',
  'Ctrl+Entrée': 'Ctrl+Enter', 'Copier les étapes (Markdown)': 'Copy the steps (Markdown)', 'Enregistrer': 'Save', 'Calques': 'Layers',
  'Taille d\'export 100 %': 'Export size 100 %', '75 %': '75 %', 'Plein cadre': 'Full frame', 'Annuler (Ctrl+Z)': 'Undo (Ctrl+Z)', 'Rétablir (Ctrl+Y)': 'Redo (Ctrl+Y)',
  'Zoom arrière (Ctrl+-)': 'Zoom out (Ctrl+-)', 'Ajuster à la fenêtre (Ctrl+0)': 'Fit to window (Ctrl+0)', 'Zoom avant (Ctrl++)': 'Zoom in (Ctrl++)',
  'Taille réelle (Ctrl+1)': 'Actual size (Ctrl+1)', 'Copier l\'image (Ctrl+C)': 'Copy the image (Ctrl+C)',
  'Enregistrer et copier la référence agent (Ctrl+Maj+C)': 'Save and copy the agent reference (Ctrl+Shift+C)', 'Enregistrer (Ctrl+S)': 'Save (Ctrl+S)',
  'Pivoter à gauche': 'Rotate left', 'Pivoter à droite': 'Rotate right', 'Miroir horizontal': 'Mirror horizontally', 'Miroir vertical': 'Mirror vertically',
  'Taille à l\'export': 'Export size', 'Annuler le recadrage': 'Undo the crop',
};
const RX = [
  [/^Oublier cet agent : (.+)$/, 'Forget this agent: $1'],
  [/^il y a (\d+) min$/, '$1 min ago'], [/^(\d+) sélectionnées$/, '$1 selected'],
  [/^Supprimer (\d+) captures \?$/, 'Delete $1 captures?'], [/^Supprimer (\d+) captures$/, 'Delete $1 captures'],
  [/^Nouveau dossier avec (\d+) capture\(s\)$/, 'New folder with $1 capture(s)'], [/^Bundle de (\d+) capture\(s\)$/, 'Bundle of $1 capture(s)'],
  [/^Copier (\d+) images$/, 'Copy $1 images'], [/^Copier (\d+) références$/, 'Copy $1 references'],
  [/^Supprimer le dossier (.+) \?$/, 'Delete the folder $1?'], [/^Écrire la config de (.+)$/, 'Write the config of $1'],
  [/^Copier la commande pour (.+)$/, 'Copy the command for $1'], [/^Documentation de (.+)$/, 'Documentation for $1'],
  [/^Appuie sur (.+) : image \+ fichier \+ chemin vont dans le presse-papiers\.$/, 'Press $1: image + file + path go to the clipboard.'],
  [/^Dernière vérification : (.+)$/, 'Last check: $1'], [/^v(.+) disponible$/, 'v$1 available'], [/^v(.+) installée$/, 'v$1 installed'], [/^(\d+) masq\.$/, '$1 masked'],
  [/^Image illisible : (.+)$/, 'Unreadable image: $1'], [/^Étape (\d+)(.*)$/, 'Step $1$2'],
  [/^Prochaine étape : (\d+) · clic = badge, glisser = badge \+ cadre, double-clic = commentaire$/, 'Next step: $1 · click = badge, drag = badge + box, double-click = comment'],
  [/^Étape (\d+) : ce que l'agent doit savoir \(Entrée = valider\)$/, 'Step $1: what the agent should know (Enter = confirm)'],
  [/^(\d+) %$/, '$1 %'], [/^Texte « (.*) »$/, 'Text “$1”'],
];
const HTML_EN = {
  'Les agents IA (Claude Code, Codex, Cursor…) peuvent <b>voir</b> ton écran avec PixTray. Ils ne cliquent <b>jamais</b> et ne tapent <b>jamais</b>.': 'AI agents (Claude Code, Codex, Cursor…) can <b>see</b> your screen through PixTray. They <b>never</b> click and <b>never</b> type.',
  'Ils pourront <b>capturer l’écran et lister les fenêtres</b>, et mettre une fenêtre au premier plan (avec ta confirmation). <b>Jamais cliquer ni taper.</b> Les fenêtres de la denylist restent cachées et les secrets sont masqués.':
    'They can <b>capture the screen and list windows</b>, and bring a window to the front (with your confirmation). <b>Never click or type.</b> Windows on the denylist stay hidden and secrets are masked.',
  'Le fichier est supprimé du disque, avec son document d’annotation. <b>Pas de corbeille.</b>': 'The file is deleted from the disk, with its annotation document. <b>No recycle bin.</b>',
  'Tous les réglages reviennent par défaut, <b>le MCP repasse sur OFF</b>. Les captures restent.': 'Every setting goes back to default, <b>MCP goes back to OFF</b>. Captures stay.',
  '<span class="kbd">Ctrl+A</span> tout · <span class="kbd">Ctrl+C</span> copier · <span class="kbd">Ctrl+Maj+C</span> références · <span class="kbd">F2</span> renommer · <span class="kbd">E</span> annoter · <span class="kbd">Entrée</span> voir · <span class="kbd">Suppr</span> supprimer · <span class="kbd">Échap</span> désélectionner':
    '<span class="kbd">Ctrl+A</span> all · <span class="kbd">Ctrl+C</span> copy · <span class="kbd">Ctrl+Shift+C</span> references · <span class="kbd">F2</span> rename · <span class="kbd">E</span> annotate · <span class="kbd">Enter</span> view · <span class="kbd">Del</span> delete · <span class="kbd">Esc</span> deselect',
  '<p>Capture d’écran Windows et serveur MCP local pour agents IA : ils voient, ils ne touchent jamais.</p><p>Aucune télémétrie. Tes captures restent sur ce PC ; le seul accès réseau va sur GitHub (mises à jour et extensions, désactivable ci-dessous).</p><p>Licence GPL-3.0-or-later. Polices Figtree, Syne et JetBrains Mono sous SIL OFL 1.1.</p>':
    '<p>Windows screenshots and a local MCP server for AI agents: they see, they never touch.</p><p>No telemetry. Your captures stay on this PC; the only network access goes to GitHub (updates and add-ons, can be turned off below).</p><p>License GPL-3.0-or-later. Figtree, Syne and JetBrains Mono fonts under SIL OFL 1.1.</p>',
};
const HTML_RX = [
  [/^Le dossier et <b>ses (\d+) capture\(s\)<\/b> sont supprimés du disque\.$/, 'The folder and <b>its $1 capture(s)</b> are deleted from the disk.'],
  [/^<b>(\d+)<\/b> capture\(s\), <b>(.+?)<\/b> · <b>(\d+)<\/b> dossier\(s\) · <b>(\d+)<\/b> bundle\(s\)$/, '<b>$1</b> capture(s), <b>$2</b> · <b>$3</b> folder(s) · <b>$4</b> bundle(s)'],
  [/^Fichier : <b>(.+?)<\/b>(?:<br>Sauvegarde d’abord : (.+))?$/, (m, a, b) => `File: <b>${a}</b>` + (b ? `<br>Backup first: ${b}` : '')],
  [/^zone <b>(.+?)<\/b> · <b>(.+?)<\/b>$/, 'area <b>$1</b> · <b>$2</b>'], [/^sélection <b>(.+?)<\/b> · <b>(.+?)<\/b>$/, 'selection <b>$1</b> · <b>$2</b>'],
  [/^<b>(\d+)<\/b> objets sélectionnés$/, '<b>$1</b> objects selected'], [/^image <b>(.+?)<\/b> → export <b>(.+?)<\/b>$/, 'image <b>$1</b> → export <b>$2</b>'],
];
let lang = 'fr';
function tr(s) {
  if (lang !== 'en' || !s) return s;
  const k = s.trim();
  if (!k) return s;
  if (Object.prototype.hasOwnProperty.call(EN, k)) return s.replace(k, EN[k]);
  for (const [re, rep] of RX) if (re.test(k)) return s.replace(k, k.replace(re, rep));
  return s;
}
function html(h) {
  if (lang !== 'en' || !h) return h;
  if (Object.prototype.hasOwnProperty.call(HTML_EN, h)) return HTML_EN[h];
  for (const [re, rep] of HTML_RX) if (re.test(h)) return h.replace(re, rep);
  return h;
}
const ATTRS = ['title', 'placeholder', 'aria-label'];
function walk(node) {
  if (lang !== 'en') return;
  if (node.nodeType === 3) {
    const t = tr(node.nodeValue);
    if (t !== node.nodeValue) node.nodeValue = t;
    return;
  }
  if (node.nodeType !== 1 || node.closest?.('textarea,[contenteditable]') && node.tagName !== 'TEXTAREA') return;
  for (const a of ATTRS) {
    if (node.hasAttribute(a)) {
      const v = node.getAttribute(a), t = tr(v);
      if (t !== v) node.setAttribute(a, t);
    }
  }
  if (node.tagName === 'TEXTAREA' || node.tagName === 'INPUT' || node.tagName === 'SCRIPT' || node.tagName === 'STYLE') return;
  for (const c of node.childNodes) walk(c);
}
const obs = new MutationObserver(list => {
  for (const m of list) {
    if (m.type === 'childList') m.addedNodes.forEach(walk);
    else if (m.type === 'attributes') walk(m.target);
    else if (m.type === 'characterData') walk(m.target);
  }
});
window.I18N = {
  get lang() { return lang; },
  locale() { return lang === 'en' ? 'en-US' : 'fr-FR'; },
  html,
  tr,
  set(l) {
    lang = l === 'en' ? 'en' : 'fr';
    document.documentElement.lang = lang;
    if (lang === 'en') {
      walk(document.body);
      obs.observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ATTRS });
    } else obs.disconnect();
  },
};
})();
