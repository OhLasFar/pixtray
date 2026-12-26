//! Interface language (U4): English source strings, French table.
//!
//! Every user-visible Rust string goes through [`t`] (fixed text) or
//! [`tf`] (text with `{}` placeholders filled in order). The language is
//! `general.language` from the config: `system` (default: French when
//! Windows is in French, English otherwise), `en` or `fr`. The web pages
//! carry their own table and get the resolved code from the host.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// Supported languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// English (source).
    En,
    /// French.
    Fr,
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// Resolve a config value (`system`, `en`, `fr`) to a language.
#[must_use]
pub fn resolve(setting: &str) -> Lang {
    match setting {
        "fr" => Lang::Fr,
        "en" => Lang::En,
        _ => system_lang(),
    }
}

/// Windows display language (French or not).
#[must_use]
pub fn system_lang() -> Lang {
    #[cfg(target_os = "windows")]
    {
        // SAFETY: no arguments; returns the user's UI language id.
        #[allow(unsafe_code)]
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        // Primary language id 0x0C = French (any region).
        if id & 0x3ff == 0x0c {
            return Lang::Fr;
        }
    }
    Lang::En
}

/// Set the language for this process (startup, or after a settings change).
pub fn set(setting: &str) {
    LANG.store(
        match resolve(setting) {
            Lang::En => 1,
            Lang::Fr => 2,
        },
        Ordering::Relaxed,
    );
}

/// The current language; read from the config on first use.
#[must_use]
pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Fr,
        _ => {
            let setting = pixtray_store::default_root()
                .ok()
                .and_then(|r| pixtray_core::ConfigHandle::open(r.join("config.toml")).ok())
                .map_or_else(|| "system".to_string(), |(c, _)| c.get().general.language);
            set(&setting);
            lang()
        }
    }
}

/// `en` or `fr` (for the web pages).
#[must_use]
pub fn code() -> &'static str {
    match lang() {
        Lang::En => "en",
        Lang::Fr => "fr",
    }
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| FR.iter().copied().collect())
}

/// Translate a fixed English string.
#[must_use]
pub fn t(en: &'static str) -> &'static str {
    match lang() {
        Lang::En => en,
        Lang::Fr => table().get(en).copied().unwrap_or(en),
    }
}

/// Translate, then fill each `{}` with the next argument.
#[must_use]
pub fn tf(en: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let pattern = t(en);
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut it = args.iter();
    let mut rest = pattern;
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = it.next() {
            out.push_str(&a.to_string());
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

/// English source -> French.
const FR: &[(&str, &str)] = &[
    // tray menu
    ("Capture a region", "Capturer une région"),
    ("Capture a window", "Capturer une fenêtre"),
    ("Capture the screen", "Capturer l'écran"),
    ("Annotate the clipboard", "Annoter le presse-papiers"),
    ("Start a bundle session", "Démarrer une session bundle"),
    ("Seal the bundle session", "Sceller la session bundle"),
    ("Profile", "Profil"),
    (
        "Clipboard (image + file + path)",
        "Presse-papiers (image + fichier + chemin)",
    ),
    ("Annotate", "Annoter"),
    ("My captures", "Mes captures"),
    ("Settings", "Réglages"),
    ("Connect an agent…", "Connecter un agent…"),
    ("Check for updates", "Rechercher une mise à jour"),
    ("Quit", "Quitter"),
    ("Allow AI agents (MCP)…", "Autoriser les agents (MCP)…"),
    (
        "Cut agent access (Ctrl+Alt+Shift+K)",
        "Couper l'accès aux agents (Ctrl+Alt+Shift+K)",
    ),
    ("MCP: ON ({} client(s))", "MCP : ON ({} client(s))"),
    ("MCP: OFF", "MCP : OFF"),
    (
        "PixTray: click = my captures, right click = menu",
        "PixTray : clic = mes captures, clic droit = menu",
    ),
    // tray notifications
    ("Active profile: {}", "Profil actif : {}"),
    ("Bundle session started", "Session bundle démarrée"),
    ("Bundle session sealed", "Session bundle scellée"),
    (
        "Capture opened in the editor",
        "Capture ouverte dans l'éditeur",
    ),
    ("Image copied", "Image copiée"),
    ("Bundle links revoked", "Liens de bundles révoqués"),
    (
        "Heads up: protected content came out black in this capture",
        "Attention : un contenu protégé est sorti en noir dans cette capture",
    ),
    (
        "Heads up: this capture is one flat colour",
        "Attention : cette capture est d’une seule couleur unie",
    ),
    ("{} (profile {})", "{} (profil {})"),
    (
        "Click to find it in your captures",
        "Clique pour la retrouver dans tes captures",
    ),
    ("Capture: {}", "Capture : {}"),
    ("PixTray window: {}", "Fenêtre PixTray : {}"),
    ("Agents allowed (MCP on)", "Agents autorisés (MCP activé)"),
    ("Agent access cut", "Accès des agents coupé"),
    (
        "Could not cut agent access",
        "Impossible de couper l'accès des agents",
    ),
    ("Config: {}", "Config : {}"),
    (
        "Allow AI agents (MCP) to see your screen?\n\nThey can capture and list windows, never click or type. Windows on the denylist stay hidden.",
        "Autoriser les agents IA (MCP) à voir votre écran ?\n\nIls pourront capturer et lister les fenêtres, jamais cliquer ni taper. Les fenêtres de la denylist restent cachées.",
    ),
    (
        "Updating to {}: restarting…",
        "Mise à jour vers {} : redémarrage…",
    ),
    ("Update failed: {}", "Mise à jour échouée : {}"),
    ("PixTray {} is available", "PixTray {} est disponible"),
    (
        "Click to install it (PixTray restarts by itself).",
        "Clique pour l'installer (PixTray redémarre tout seul).",
    ),
    // hotkeys / profiles
    (
        "Image, file and path copied",
        "Image, fichier et chemin copiés",
    ),
    ("Editor: {}", "Éditeur : {}"),
    ("Clipboard: {}", "Presse-papiers : {}"),
    // updates
    ("PixTray is up to date.", "PixTray est à jour."),
    ("PixTray {} is available.", "PixTray {} est disponible."),
    ("Could not check ({}).", "Vérification impossible ({})."),
    // add-ons
    ("unknown add-on", "extension inconnue"),
    ("No release of {} yet.", "Pas encore de release de {}."),
    ("{} {} is available", "{} {} est disponible"),
    (
        "the installer is missing from the release",
        "l’installateur manque dans la release",
    ),
    (
        "Installing {}: its installer is running",
        "Installation de {} : son installateur tourne",
    ),
    ("Install failed: {}", "Installation échouée : {}"),
    (
        "Downloading and installing… the app's installer will open.",
        "Téléchargement et installation… l’installateur de l’app va s’ouvrir.",
    ),
    // add-ons: PixPilot live control
    ("PixPilot is not installed", "PixPilot n'est pas installé"),
    (
        "cannot run PixPilot ({})",
        "impossible de lancer PixPilot ({})",
    ),
    (
        "cannot start PixPilot ({})",
        "impossible de démarrer PixPilot ({})",
    ),
    ("PixPilot refused ({})", "PixPilot a refusé ({})"),
    ("{} ({})", "{} ({})"),
    ("unknown add-on action", "action d'extension inconnue"),
    (
        "the uninstaller is missing",
        "le désinstallateur est introuvable",
    ),
    (
        "cannot start the uninstaller ({})",
        "impossible de lancer le désinstallateur ({})",
    ),
    (
        "The app's uninstaller is running.",
        "Le désinstallateur de l'app tourne.",
    ),
    ("unreadable answer", "réponse illisible"),
    (
        "unsupported on this platform",
        "non pris en charge sur cette plateforme",
    ),
    ("Installing PixTray {}…", "Installation de PixTray {}…"),
    ("nothing to install", "aucune mise à jour à installer"),
    (
        "pixtray.exe is missing from the release",
        "pixtray.exe manque dans la release",
    ),
    (
        "SHA256SUMS.txt is missing from the release",
        "SHA256SUMS.txt manque dans la release",
    ),
    (
        "this release is not signed: update refused",
        "cette version n’est pas signée : mise à jour refusée",
    ),
    (
        "the release signature is not valid: update refused",
        "la signature de cette version n’est pas valide : mise à jour refusée",
    ),
    ("unreadable checksums", "sommes de contrôle illisibles"),
    (
        "no checksum for pixtray.exe",
        "pas de somme de contrôle pour pixtray.exe",
    ),
    (
        "the download does not match its checksum",
        "le téléchargement ne correspond pas à sa somme de contrôle",
    ),
    (
        "cannot replace the exe ({})",
        "impossible de remplacer l'exe ({})",
    ),
    (
        "cannot write the new exe ({})",
        "impossible d'écrire le nouvel exe ({})",
    ),
    (
        "cannot start the new version ({})",
        "impossible de lancer la nouvelle version ({})",
    ),
    ("unreadable GitHub answer", "réponse GitHub illisible"),
    ("network unavailable", "réseau indisponible"),
    ("GitHub unreachable", "GitHub injoignable"),
    ("no connection to GitHub", "pas de connexion à GitHub"),
    ("no answer from GitHub", "pas de réponse de GitHub"),
    ("GitHub answered {}", "GitHub a répondu {}"),
    ("download interrupted", "téléchargement interrompu"),
    ("download too large", "téléchargement trop gros"),
    // gallery
    ("The name is empty.", "Le nom est vide."),
    ("{} characters at most.", "{} caractères au maximum."),
    ("Forbidden character: {}", "Caractère interdit : {}"),
    (
        "The name cannot end with a dot.",
        "Le nom ne peut pas finir par un point.",
    ),
    (
        "{} is a name reserved by Windows.",
        "{} est un nom réservé par Windows.",
    ),
    (
        "This capture no longer exists.",
        "Cette capture n'existe plus.",
    ),
    ("{} already exists.", "{} existe déjà."),
    (
        "The folder {} already exists.",
        "Le dossier {} existe déjà.",
    ),
    (
        "The folder {} no longer exists.",
        "Le dossier {} n'existe plus.",
    ),
    ("No capture selected.", "Aucune capture sélectionnée."),
    // clipboard annotate
    (
        "The clipboard holds no image, image file or bundle.",
        "Le presse-papiers ne contient ni image, ni fichier image, ni bundle.",
    ),
    (
        "unreadable clipboard image",
        "image du presse-papiers illisible",
    ),
    // connect / dialogs
    (
        "no answer from pixtray mcp (15 s)",
        "pas de réponse de pixtray mcp (15 s)",
    ),
    ("unexpected answer: {}", "réponse inattendue : {}"),
    (
        "{}\n\nYes: allow for this session\nNo: always allow for this client\nCancel: deny\n\nNo answer within 45 s counts as a refusal.",
        "{}\n\nOui : autoriser pour cette session\nNon : toujours autoriser pour ce client\nAnnuler : refuser\n\nSans réponse sous 45 s, c’est un refus.",
    ),
    // agents (consent + notifications)
    (
        "“{}” wants to see your screen through PixTray (captures, window list, your captures and bundles). It can neither click nor type.",
        "« {} » veut voir votre écran via PixTray (captures, liste des fenêtres, vos captures et bundles). Il ne peut ni cliquer ni taper.",
    ),
    ("PixTray: screen capture", "PixTray : capture d'écran"),
    (
        "“{}” wants to capture the whole screen ({}).",
        "« {} » veut capturer l'écran entier ({}).",
    ),
    (
        "“{}” wants to bring “{}” ({}) to the front.",
        "« {} » veut mettre « {} » ({}) au premier plan.",
    ),
    ("{} captured {}", "{} a capturé {}"),
    ("{} annotated a capture", "{} a annoté une capture"),
    ("PixTray: new agent", "PixTray : nouvel agent"),
    (
        "PixTray: bring a window to the front",
        "PixTray : premier plan",
    ),
    // capture overlay
    (
        "Drag to select · W window · S screen · Esc cancel",
        "Glisse pour sélectionner · W fenêtre · S écran · Échap annuler",
    ),
    (
        "Click a window · R region · S screen · Esc cancel",
        "Clique une fenêtre · R zone · S écran · Échap annuler",
    ),
    (
        "Click a screen · R region · W window · Esc cancel",
        "Clique un écran · R zone · W fenêtre · Échap annuler",
    ),
    // overlay bar, recording
    ("Screenshot", "Capture"),
    ("Video", "Vidéo"),
    ("Region", "Zone"),
    ("Window", "Fenêtre"),
    ("Screen", "Écran"),
    ("Esc", "Échap"),
    ("Stop", "Stop"),
    ("Saving…", "Enregistrement…"),
    (
        "Recording saved, file copied",
        "Enregistrement sauvé, fichier copié",
    ),
    // bug reports
    ("PixTray: bug report", "PixTray : rapport de bug"),
    (
        "“{}” wants to prepare a PixTray bug report for GitHub: its description, PixTray and system versions, its last calls{}. Secrets are masked. PixTray sends nothing; the agent will ask before filing it.",
        "« {} » veut préparer un rapport de bug PixTray pour GitHub : sa description, les versions de PixTray et du système, ses derniers appels{}. Les secrets sont masqués. PixTray n'envoie rien ; l'agent te demandera avant de le publier.",
    ),
    (
        " and the last 200 log lines",
        " et les 200 dernières lignes du journal",
    ),
    // installer updates (P1)
    (
        "no checksum for the installer",
        "pas de somme de contrôle pour l'installeur",
    ),
    (
        "cannot write the installer ({})",
        "impossible d'écrire l'installeur ({})",
    ),
    (
        "cannot start the installer ({})",
        "impossible de lancer l'installeur ({})",
    ),
    // overlay tools (C10)
    ("Pin", "Épingler"),
    ("Color", "Couleur"),
    ("Ruler", "Règle"),
    (
        "Click to copy the colour · Esc cancel",
        "Clic pour copier la couleur · Échap annuler",
    ),
    (
        "Drag to measure · release copies it · Esc cancel",
        "Glisse pour mesurer · relâcher copie la mesure · Échap annuler",
    ),
    ("Copied: {}", "Copié : {}"),
    // contact sheets (B4)
    ("Contact sheet of {} made", "Planche contact de {} créée"),
    (
        "No image in the selection.",
        "Aucune image dans la sélection.",
    ),
    // MCP over HTTP (M9)
    (
        "Command copied (it contains the token: keep it private)",
        "Commande copiée (elle contient le jeton : garde-la privée)",
    ),
    (
        "Turn HTTP on first: the token is made then",
        "Active d'abord l'accès HTTP : le jeton est créé à ce moment",
    ),
    (
        "New token: update your clients",
        "Nouveau jeton : mets à jour tes clients",
    ),
    // agent recordings (M10)
    ("PixTray: recording", "PixTray : enregistrement"),
    (
        "“{}” wants to record {} for up to {} s. A pink frame shows the area; click Stop or press Esc to end it.",
        "« {} » veut enregistrer {} pendant {} s au plus. Un cadre rose montre la zone ; clique sur Stop ou appuie sur Échap pour arrêter.",
    ),
    // welcome (U2)
    (
        "Print Screen now goes to PixTray. If Windows still opens the Snipping Tool, sign out and back in.",
        "Impr. écran va maintenant à PixTray. Si Windows ouvre encore l'Outil Capture, déconnecte-toi puis reconnecte-toi.",
    ),
    // PixTray window (webui)
    ("Invalid setting: {}", "Réglage invalide : {}"),
    (
        "Invalid rule, not saved: {}",
        "Règle invalide, non enregistrée : {}",
    ),
    (
        "Invalid pattern, not saved: {}",
        "Motif invalide, non enregistré : {}",
    ),
    ("Invalid shortcut: {}", "Raccourci invalide : {}"),
    (
        "{} is set up with a command",
        "{} se configure par commande",
    ),
    (
        "{} is not valid JSON: {}",
        "{} n'est pas du JSON valide : {}",
    ),
    ("{}: a JSON object was expected", "{} : objet JSON attendu"),
    ("{} is not an object", "{} n'est pas un objet"),
    (
        "{} is not valid TOML: {}",
        "{} n'est pas du TOML valide : {}",
    ),
    (
        "mcp_servers is not a table",
        "mcp_servers n'est pas une table",
    ),
    ("backup: {}", "sauvegarde : {}"),
    (
        "cannot start pixtray mcp: {}",
        "lancement de pixtray mcp impossible : {}",
    ),
    (
        "non-MCP output on stdout: {}",
        "sortie non-MCP sur stdout : {}",
    ),
    ("--write: {}", "--write : {}"),
    ("{}  (or --write: {})", "{}  (ou --write : {})"),
    (
        "test: pixtray mcp answers, {} tools",
        "test : pixtray mcp répond, {} outils",
    ),
    ("unknown client {}", "client inconnu {}"),
    ("command: {}", "commande : {}"),
    ("file: {}", "fichier : {}"),
    ("written.", "écrit."),
    (
        "Shortcut {} is used by another app: pick another one in Settings",
        "Le raccourci {} est déjà pris par une autre appli : choisissez-en un autre dans les Réglages",
    ),
    (
        "Capture and kill-switch shortcuts must be different",
        "Les raccourcis capture et coupe-circuit doivent être différents",
    ),
    ("Start with Windows: {}", "Démarrage avec Windows : {}"),
    ("Could not save: {}", "Enregistrement impossible : {}"),
    (
        "Settings reset to defaults (MCP OFF)",
        "Réglages remis par défaut (MCP sur OFF)",
    ),
    (
        "Image copied: paste it anywhere",
        "Image copiée : colle-la où tu veux",
    ),
    ("{} copied (files)", "{} copiées (fichiers)"),
    ("{} for your agent", "{} pour ton agent"),
    ("reference copied", "référence copiée"),
    ("references copied", "références copiées"),
    ("{} deleted", "{} supprimée(s)"),
    ("Renamed", "Renommée"),
    ("{} to {}", "{} vers {}"),
    ("capture moved", "capture déplacée"),
    ("captures moved", "captures déplacées"),
    ("No folder", "Sans dossier"),
    ("Folder {} created", "Dossier {} créé"),
    ("Folder renamed to {}", "Dossier renommé en {}"),
    ("Folder {} deleted ({})", "Dossier {} supprimé ({})"),
    ("Kept by cleanup", "Gardée(s) par le nettoyage"),
    ("No longer pinned", "Plus épinglée(s)"),
    (
        "Bundle of {} created, its path is copied for your agent",
        "Bundle de {} créé, son chemin est copié pour ton agent",
    ),
    ("Bundle path copied", "Chemin du bundle copié"),
    ("Copied", "Copié"),
    ("Unknown client", "Client inconnu"),
    ("Config written: {}", "Configuration écrite : {}"),
    (
        "pixtray mcp answers: {} tools",
        "pixtray mcp répond : {} outils",
    ),
    ("Test failed: {}", "Test échoué : {}"),
    ("Cleanup: {}, {} MB freed", "Nettoyage : {}, {} Mo libérés"),
    ("Cleanup failed: {}", "Nettoyage impossible : {}"),
    ("Deny", "Refuser"),
    ("PixTray: microphone", "PixTray : micro"),
    (
        "“{}” wants to record the sound of your microphone along with the screen ({}, up to {} s).",
        "« {} » veut enregistrer le son de ton micro en même temps que l’écran ({}, jusqu’à {} s).",
    ),
    ("Record with the microphone", "Enregistrer avec le micro"),
    (
        "Always let this agent record the microphone",
        "Toujours laisser cet agent enregistrer le micro",
    ),
    (
        "Undo “Always” in PixTray > Agents > Permanent permissions; Ctrl+Alt+Shift+K turns every agent off. No answer counts as a refusal.",
        "Annule un « Toujours » dans PixTray > Agents > Autorisations permanentes ; Ctrl+Alt+Maj+K coupe tous les agents. Sans réponse, c’est un refus.",
    ),
    (
        "No answer within 45 s counts as a refusal. Undo “Always” in PixTray > Agents > Permanent permissions; Ctrl+Alt+Shift+K turns every agent off.",
        "Sans réponse sous 45 s, c’est un refus. Annule un « Toujours » dans PixTray > Agents > Autorisations permanentes ; Ctrl+Alt+Maj+K coupe tous les agents.",
    ),
    (
        "Let it see the screen for this session",
        "Le laisser voir l’écran pour cette session",
    ),
    (
        "Always trust this agent",
        "Toujours faire confiance à cet agent",
    ),
    ("Program: {}", "Programme : {}"),
    ("Capture the whole screen", "Capturer tout l’écran"),
    (
        "Always let this agent capture the whole screen",
        "Toujours laisser cet agent capturer tout l’écran",
    ),
    (
        "Bring the window to the front",
        "Mettre la fenêtre au premier plan",
    ),
    (
        "Always let this agent bring {} to the front",
        "Toujours laisser cet agent mettre {} au premier plan",
    ),
    ("Prepare the report", "Préparer le rapport"),
    (
        "Always let this agent prepare reports",
        "Toujours laisser cet agent préparer des rapports",
    ),
    ("Record this area", "Filmer cette zone"),
    (
        "Always let this agent record the screen",
        "Toujours laisser cet agent filmer l’écran",
    ),
    (
        " ({} file(s) in use could not be deleted)",
        " ({} fichier(s) en cours d’utilisation n’ont pas pu être supprimés)",
    ),
    (
        "Downloading and installing… PixTray restarts by itself.",
        "Téléchargement et installation… PixTray redémarre tout seul.",
    ),
    (
        "PixTray (tray) does not answer: {}",
        "PixTray (tray) ne répond pas : {}",
    ),
    ("{} opened in the editor", "{} ouverte(s) dans l'éditeur"),
    ("capture", "capture"),
    ("captures", "captures"),
    ("image", "image"),
    ("images", "images"),
    ("empty answer", "réponse vide"),
    // studio
    (
        "Annotations are not saved. Close anyway?",
        "Des annotations ne sont pas enregistrées. Fermer quand même ?",
    ),
    ("Saved: {}", "Enregistré : {}"),
    (
        "Saved, reference copied: {}",
        "Enregistré, référence copiée : {}",
    ),
    ("Cancelled", "Annulé"),
    (
        "Sent to the agent, path copied: {}",
        "Envoyé à l'agent, chemin copié : {}",
    ),
    ("Added to the bundle: {}", "Ajouté au bundle : {}"),
    (
        "No numbered step to copy",
        "Aucune étape numérotée à copier",
    ),
    (
        "{} step(s) copied as Markdown",
        "{} étape(s) copiée(s) en Markdown",
    ),
    ("Unknown action: {}", "action inconnue : {}"),
    ("invalid document: {}", "document invalide : {}"),
    ("too many objects", "trop d'objets"),
    ("cannot write: {}", "écriture impossible : {}"),
    ("image without a folder", "image sans dossier"),
    // no-WebView2 fallbacks: egui settings, winit editor (U4)
    ("General", "Général"),
    ("Shortcuts", "Raccourcis"),
    ("Clipboard & agent", "Presse-papiers & agent"),
    ("Security & privacy", "Sécurité & vie privée"),
    ("Video / GIF", "Vidéo / GIF"),
    ("Storage", "Stockage"),
    ("About", "À propos"),
    ("Capture", "Capture"),
    ("Bundles", "Bundles"),
    ("Agents (MCP)", "Agents (MCP)"),
    (
        "Saved (applied right away)",
        "Enregistré (appliqué immédiatement)",
    ),
    ("Search a setting", "Rechercher un réglage"),
    ("Reset everything", "Réinitialiser tout"),
    (
        "Put every setting back to default? (MCP goes back to OFF)",
        "Remettre tous les réglages par défaut ? (le MCP repasse sur OFF)",
    ),
    ("Start with Windows", "Démarrer avec Windows"),
    ("Language", "Langue"),
    ("Same as Windows", "Selon Windows"),
    ("Theme", "Thème"),
    ("Light", "Clair"),
    ("Dark", "Sombre"),
    ("Log level", "Niveau du journal"),
    ("Include the cursor", "Inclure le curseur"),
    ("Default timer (s)", "Minuteur par défaut (s)"),
    ("Format", "Format"),
    ("JPEG/WebP quality", "Qualité JPEG/WebP"),
    ("Folder", "Dossier"),
    (
        "empty = PixTray folder\\captures",
        "vide = dossier PixTray\\captures",
    ),
    ("Naming", "Nommage"),
    ("Variables: {}", "Variables : {}"),
    (
        "Capture → image + file + path on the clipboard",
        "Capture → image + fichier + chemin dans le presse-papiers",
    ),
    ("Cut agent access", "Couper l'accès des agents"),
    ("Print Screen", "Impr. écran"),
    (
        "Global shortcuts apply a second after they are saved.",
        "Les raccourcis globaux s'appliquent une seconde après l'enregistrement.",
    ),
    (
        "Reference copied for the agent",
        "Référence copiée pour l'agent",
    ),
    ("Path  C:\\...\\capture.png", "Chemin  C:\\...\\capture.png"),
    ("@path", "@chemin"),
    (
        "After-capture profile (tray)",
        "Profil après capture (tray)",
    ),
    (
        "Clipboard: image + file + path",
        "Presse-papiers : image + fichier + chemin",
    ),
    ("Annotate: opens the editor", "Annoter : ouvre l'éditeur"),
    ("Folder: {}", "Dossier : {}"),
    ("Open the folder", "Ouvrir le dossier"),
    ("Active session: {}", "Session active : {}"),
    (
        "No active session (tray > Start a bundle session).",
        "Aucune session active (tray > Démarrer une session bundle).",
    ),
    (
        "Bundles follow the Storage retention.",
        "La rétention des bundles suit l'onglet Stockage.",
    ),
    ("Allow AI agents (MCP)", "Autoriser les agents IA (MCP)"),
    (
        "Allow AI agents to see your screen?\n\nThey can capture and list windows, never click or type.",
        "Autoriser les agents IA à voir votre écran ?\n\nIls pourront capturer et lister les fenêtres, jamais cliquer ni taper.",
    ),
    (
        "OFF by default. While it is OFF, every tool answers MCP_DISABLED.",
        "OFF par défaut. Tant que c'est OFF, chaque outil répond MCP_DISABLED.",
    ),
    ("Connect an agent", "Connecter un agent"),
    ("Copy the command", "Copier la commande"),
    ("{} command copied", "Commande {} copiée"),
    ("Write the config…", "Écrire la config…"),
    ("Test (tools/list)", "Tester (tools/list)"),
    ("Testing…", "Test en cours…"),
    ("Confirmations", "Confirmations"),
    (
        "First contact from a new client",
        "Premier contact d'un nouveau client",
    ),
    (
        "Bring to front (focus_window)",
        "Mise au premier plan (focus_window)",
    ),
    ("Full-screen capture", "Capture de l'écran entier"),
    (
        "Bypass all agent permission prompts",
        "Ignorer toutes les demandes d'autorisation de l'agent",
    ),
    (
        "Agents act without asking; still logged and masked, deny lists still apply.",
        "Les agents agissent sans demander ; journal et masquage toujours actifs, listes de blocage appliquées.",
    ),
    (
        "Notify on every agent capture",
        "Notification à chaque capture d'un agent",
    ),
    ("Permanent permissions:", "Autorisations permanentes :"),
    ("Remove", "Retirer"),
    (
        "Captures per minute and per client (0 = unlimited)",
        "Captures par minute et par client (0 = illimité)",
    ),
    ("Mode", "Mode"),
    ("Denylist (all but...)", "Denylist (tout sauf...)"),
    ("Strict allowlist", "Allowlist stricte"),
    (
        "Always blocked: password managers, Windows Security, windows excluded from capture, PixTray.",
        "Toujours bloqués : gestionnaires de mots de passe, Sécurité Windows, fenêtres exclues de la capture, PixTray.",
    ),
    (
        "Empty allowlist: agents will see no window.",
        "Allowlist vide : les agents ne verront aucune fenêtre.",
    ),
    ("Blocked exe (one per line)", "Exe bloqués (un par ligne)"),
    ("Blocked titles (regex)", "Titres bloqués (regex)"),
    ("Allowed exe (allowlist)", "Exe autorisés (allowlist)"),
    (
        "Automatic masking (copy sent to the agent)",
        "Masquage automatique (copie envoyée à l'agent)",
    ),
    (
        "On (the agent cannot turn it off)",
        "Activé (l'agent ne peut pas le désactiver)",
    ),
    (
        "Local OCR to find secrets in the image",
        "OCR local pour trouver les secrets dans l'image",
    ),
    (
        "Password fields (UI Automation)",
        "Champs mot de passe (UI Automation)",
    ),
    ("Email addresses", "Adresses e-mail"),
    ("Extra patterns (regex)", "Motifs en plus (regex)"),
    ("Exceptions (never masked)", "Exceptions (jamais masquées)"),
    (
        "Areas always masked (relative to the window; width 0 = full width):",
        "Zones toujours masquées (relatives à la fenêtre ; largeur 0 = toute la largeur) :",
    ),
    (
        "Add an area (e.g. the URL bar of chrome.exe)",
        "Ajouter une zone (ex. barre d'URL de chrome.exe)",
    ),
    ("Agent audit log", "Journal d'audit des agents"),
    ("Refresh", "Rafraîchir"),
    ("Open the folder (export)", "Ouvrir le dossier (export)"),
    ("Time", "Heure"),
    ("Client", "Client"),
    ("Tool", "Outil"),
    ("Target", "Cible"),
    ("Result", "Résultat"),
    ("{} ({} masked)", "{} ({} masq.)"),
    (
        "Keep captures (days, 0 = forever)",
        "Garder les captures (jours, 0 = toujours)",
    ),
    (
        "Max size (GiB, 0 = unlimited)",
        "Taille max (Gio, 0 = illimité)",
    ),
    ("Open", "Ouvrir"),
    ("Clean up now", "Nettoyer maintenant"),
    (
        "Cleanup: {} capture(s), {} MB freed",
        "Nettoyage : {} capture(s), {} Mo libérés",
    ),
    (
        "Windows screenshots + a local MCP server for AI agents (read-only).",
        "Capture d'écran Windows + serveur MCP local pour agents IA (lecture seule).",
    ),
    (
        "License: GPL-3.0-or-later. Dependency licenses: cargo-deny in CI.",
        "Licence : GPL-3.0-or-later. Licences des dépendances : cargo-deny en CI.",
    ),
    (
        "No telemetry. The only network access is the update check on GitHub.",
        "Aucune télémétrie. Le seul accès réseau est la vérification des mises à jour sur GitHub.",
    ),
    ("Source code", "Code source"),
    ("Write the configuration", "Écrire la configuration"),
    ("File: {}", "Fichier : {}"),
    ("Backup first: {}", "Sauvegarde d'abord : {}"),
    ("Write", "Écrire"),
    ("Cancel", "Annuler"),
    ("Configuration written: {}", "Configuration écrite : {}"),
    (
        "GIF and video recording: from the bar of the capture overlay.",
        "Enregistrement GIF et vidéo : depuis la barre de la zone de capture.",
    ),
    ("Select", "Sélection"),
    ("Pen", "Stylo"),
    ("Highlighter", "Surligneur"),
    ("Eraser", "Gomme"),
    ("Rectangle", "Rectangle"),
    ("Ellipse", "Ellipse"),
    ("Line", "Ligne"),
    ("Arrow", "Flèche"),
    ("Text", "Texte"),
    ("Blur", "Flou"),
    ("Pixelate", "Pixels"),
    ("Redact", "Masque"),
    ("Step", "Étape"),
    ("Crop", "Recadrer"),
    ("Colour {} ({})", "Couleur {} ({})"),
    ("Custom colour (9)", "Couleur perso (9)"),
    ("Fill", "Remplir"),
    (
        "Fill rectangle / ellipse (F)",
        "Remplissage rect/ellipse (F)",
    ),
    ("Width − ([)", "Épaisseur − ([)"),
    ("Width + (])", "Épaisseur + (])"),
    ("Undo", "Annuler"),
    ("Undo (Ctrl+Z)", "Annuler (Ctrl+Z)"),
    ("Redo", "Rétablir"),
    ("Redo (Ctrl+Y)", "Rétablir (Ctrl+Y)"),
    ("Rotate 90° (Ctrl+R)", "Rotation 90° (Ctrl+R)"),
    ("Mirror", "Miroir"),
    (
        "Mirror horizontally (Ctrl+Shift+R)",
        "Miroir horizontal (Ctrl+Shift+R)",
    ),
    ("Size", "Taille"),
    ("Resize 100/75/50/25 %", "Redimensionner 100/75/50/25 %"),
    ("Copy", "Copier"),
    ("Copy the image (Ctrl+C)", "Copier l'image (Ctrl+C)"),
    ("Path", "Chemin"),
    (
        "Copy the path (Ctrl+Shift+C)",
        "Copier le chemin (Ctrl+Shift+C)",
    ),
    ("Save", "Sauver"),
    (
        "Save next to the capture (Ctrl+S)",
        "Sauver à côté de la capture (Ctrl+S)",
    ),
    ("Save as", "Sauver sous"),
    ("Save as (Ctrl+Shift+S)", "Sauver sous (Ctrl+Shift+S)"),
    ("Bundle", "Bundle"),
    (
        "Add to the active bundle (Ctrl+B)",
        "Ajouter au bundle actif (Ctrl+B)",
    ),
    ("Agent", "Agent"),
    (
        "Send to the agent: bundle + reference (Ctrl+Enter)",
        "Envoyer à l'agent : bundle + référence (Ctrl+Entrée)",
    ),
    ("Auto copy", "Copie auto"),
    ("Copy on every change", "Copier à chaque modification"),
    (" · mirror", " · miroir"),
    ("width", "épaisseur"),
    ("from", "de"),
    (
        " · typing: Enter = new line, Esc / click = done",
        " · saisie : Entrée = nouvelle ligne, Échap / clic = valider",
    ),
    (" · modified", " · modifié"),
    (
        "Rotation applied on export",
        "Rotation appliquée à l'export",
    ),
    ("Mirror applied on export", "Miroir appliqué à l'export"),
    ("Path copied: {}", "Chemin copié : {}"),
    ("Sent to the agent: {}", "Envoyé à l'agent : {}"),
    ("Auto copy on", "Copie auto activée"),
    ("Auto copy off", "Copie auto désactivée"),
    ("Export size: {} %", "Taille d'export : {} %"),
    ("Bundle updated", "Bundle mis à jour"),
    ("Failed: {}", "Échec : {}"),
    ("No step to copy", "Aucune étape à copier"),
    (
        "Some annotations were not exported. Close anyway?",
        "Des annotations n'ont pas été exportées. Fermer quand même ?",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_consistent() {
        let mut seen = std::collections::HashSet::new();
        for (en, fr) in FR {
            assert!(seen.insert(*en), "duplicate key {en:?}");
            assert_eq!(
                en.matches("{}").count(),
                fr.matches("{}").count(),
                "placeholders differ: {en:?}"
            );
            assert!(
                !en.contains('\u{2014}') && !fr.contains('\u{2014}'),
                "em dash in {en:?}"
            );
        }
    }

    /// The string literal starting at `s[0] == '"'`, unescaped, and the
    /// rest after its closing quote.
    fn literal(s: &str, quote: char) -> Option<(String, &str)> {
        let mut out = String::new();
        let mut it = s.char_indices().skip(1);
        while let Some((i, c)) = it.next() {
            match c {
                '\\' => match it.next()?.1 {
                    'n' => out.push('\n'),
                    'u' => {
                        // JS \uXXXX
                        let hex: String = (0..4).filter_map(|_| it.next().map(|x| x.1)).collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    e => out.push(e),
                },
                c if c == quote => return Some((out, &s[i + 1..])),
                c => out.push(c),
            }
        }
        None
    }

    /// U4: every `t("...")` / `tf("...")` in this crate has a French row.
    #[test]
    fn every_rust_string_is_translated() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut missing = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            // Test modules use their own strings.
            let src = src.split("#[cfg(test)]").next().unwrap_or("");
            for (i, _) in src.match_indices('(') {
                let before = &src[..i];
                let name = before
                    .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next()
                    .unwrap_or("");
                if !matches!(name, "t" | "tf" | "tr") {
                    continue;
                }
                let prev = before[..before.len() - name.len()].chars().last();
                if prev.is_some_and(|c| c == '.' || c.is_alphanumeric()) {
                    continue;
                }
                let arg = src[i + 1..].trim_start();
                if !arg.starts_with('"') {
                    continue;
                }
                if let Some((lit, _)) = literal(arg, '"')
                    && !table().contains_key(lit.as_str())
                {
                    missing.push(format!("{}: {lit:?}", path.file_name().unwrap().display()));
                }
            }
        }
        assert!(missing.is_empty(), "not in FR:\n{}", missing.join("\n"));
    }

    /// U4: every French string of the web pages has an English entry
    /// (`web/i18n.js`), apart from the templates its regex rows cover.
    #[test]
    fn every_web_string_is_translated() {
        // Built at run time, matched by the RX / HTML_RX rows of i18n.js.
        const DYNAMIC: &[&str] = &[
            "Copier ${ids.length} références",
            "Le dossier et <b>ses ${f ? f.count : 0} capture(s)</b> sont supprimés du disque.",
            "${n} sélectionnées",
            "Appuie sur ${C.shortcuts.capture || 'Impr écran'} : image + fichier + chemin vont dans le presse-papiers.",
            "Dernière vérification :",
            "Écrire la config de",
            "Copier la commande pour",
            "Documentation de",
            "<br>Sauvegarde d’abord : ${esc(m.backup)}",
            "Étape ${o.n} : ce que l'agent doit savoir (Entrée = valider)",
            "Prochaine étape : ${nextStep()} · clic = badge, glisser = badge + cadre, double-clic = commentaire",
            "Étape ${o.n}",
            "sélection <b>${Math.round(b.x)},${Math.round(b.y)}</b> · <b>${Math.round(b.w)}×${Math.round(b.h)}</b>",
            // Not translated on purpose.
            "Français",
            "«",
            "»",
        ];
        let js = include_str!("web/i18n.js");
        // The regex rows hold lone quotes: keep the two tables only.
        let js = format!(
            "{}{}",
            &js[..js.find("const RX").unwrap_or(js.len())],
            js.find("const HTML_EN")
                .map_or("", |a| &js[a..js.find("const HTML_RX").unwrap_or(js.len())])
        );
        let mut keys = std::collections::HashSet::new();
        let mut rest = js.as_str();
        while let Some(i) = rest.find('\'') {
            match literal(&rest[i..], '\'') {
                Some((lit, after)) => {
                    if after.trim_start().starts_with(':') {
                        keys.insert(lit);
                    }
                    rest = after;
                }
                None => break,
            }
        }
        let french = |s: &str| s.chars().any(|c| "éèêàçùâîôûœ’«»ÉÀ".contains(c));
        let mut missing = Vec::new();
        for (name, page) in [
            ("app.html", include_str!("web/app.html")),
            ("studio.html", include_str!("web/studio.html")),
        ] {
            let body = &page[page.find("</style>").unwrap_or(0)..];
            let mut found = Vec::new();
            let mut rest = body;
            while let Some(i) = rest.find(['\'', '`', '>']) {
                let q = rest[i..].chars().next().unwrap_or('>');
                let close = if q == '>' { '<' } else { q };
                let tail = &rest[i..];
                // Markup text runs up to the next tag; quotes up to the
                // closing quote on the same line.
                let end = tail[1..].find([close, '\n']).map(|e| e + 1);
                match end {
                    Some(e) if tail[e..].starts_with(close) => {
                        let lit = if q == '>' {
                            tail[1..e].to_string()
                        } else {
                            literal(&tail[..=e], q).map_or_else(String::new, |l| l.0)
                        };
                        found.push(lit);
                        rest = &tail[if q == '>' { e } else { e + 1 }..];
                    }
                    _ => rest = &tail[1..],
                }
            }
            for lit in found {
                let k = lit.trim();
                if french(k) && !keys.contains(k) && !DYNAMIC.contains(&k) && !k.contains('{') {
                    missing.push(format!("{name}: {k}"));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "not in web/i18n.js:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn fills_placeholders_in_order() {
        set("en");
        assert_eq!(tf("{} to {}", &[&"a", &3]), "a to 3");
        assert_eq!(t("Quit"), "Quit");
        set("fr");
        assert_eq!(t("Quit"), "Quitter");
        assert_eq!(tf("{} to {}", &[&"a", &3]), "a vers 3");
        assert_eq!(t("not in the table"), "not in the table");
        set("en");
    }
}
