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
        "Auto (from the app you came from)",
        "Auto (selon l'app d'où tu viens)",
    ),
    ("Friends (image)", "Amis (image)"),
    ("Agent (file + reference)", "Agent (fichier + référence)"),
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
    ("Reference copied", "Référence copiée"),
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
        "Image copied to the clipboard",
        "Image copiée dans le presse-papiers",
    ),
    ("Reference copied: {}", "Référence copiée : {}"),
    ("Editor: {}", "Éditeur : {}"),
    ("Clipboard: {}", "Presse-papiers : {}"),
    // updates
    ("PixTray is up to date.", "PixTray est à jour."),
    ("PixTray {} is available.", "PixTray {} est disponible."),
    ("Could not check ({}).", "Vérification impossible ({})."),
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
        "{}\n\nYes: allow once\nNo: always allow for this client\nCancel: deny",
        "{}\n\nOui : autoriser une fois\nNon : toujours autoriser pour ce client\nAnnuler : refuser",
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
    (
        "Recording saved, reference copied",
        "Enregistrement sauvé, référence copiée",
    ),
    // bug reports
    ("PixTray: bug report", "PixTray : rapport de bug"),
    (
        "“{}” wants to prepare a PixTray bug report for GitHub: its description, PixTray and Windows versions, its last calls{}. Secrets are masked. PixTray sends nothing; the agent will ask before filing it.",
        "« {} » veut préparer un rapport de bug PixTray pour GitHub : sa description, les versions de PixTray et de Windows, ses derniers appels{}. Les secrets sont masqués. PixTray n'envoie rien ; l'agent te demandera avant de le publier.",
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
