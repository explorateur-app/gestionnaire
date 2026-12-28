//! Ce que sont les programmes qu'on voit tourner, en mots simples.

/// Nom du fichier sans « .exe », nom affiché (vide : celui du programme), explication.
#[rustfmt::skip]
const KNOWN: &[(&str, &str, &str)] = &[
    // Le cœur de Windows.
    ("system", "Système", "Le cœur de Windows : pilotes, disques, réseau."),
    ("registry", "Registre", "Garde en mémoire les réglages de Windows."),
    ("memory compression", "Mémoire compressée", "Tasse la mémoire peu utilisée pour faire de la place."),
    ("memcompression", "Mémoire compressée", "Tasse la mémoire peu utilisée pour faire de la place."),
    ("secure system", "Système sécurisé", "Protège les mots de passe, à l'abri du reste de Windows."),
    ("smss", "Sessions de Windows", "Ouvre et ferme les sessions. Windows s'arrête sans lui."),
    ("csrss", "Client de Windows", "Base des fenêtres et des programmes. Windows s'arrête sans lui."),
    ("wininit", "Démarrage de Windows", "Lance les services au démarrage. Windows s'arrête sans lui."),
    ("winlogon", "Ouverture de session", "Gère la connexion et le verrouillage."),
    ("services", "Chef des services", "Lance et surveille les services. Windows s'arrête sans lui."),
    ("lsass", "Sécurité des comptes", "Vérifie les mots de passe. Windows redémarre sans lui."),
    ("lsaiso", "Sécurité des comptes", "Garde les secrets des comptes dans une zone isolée."),
    ("svchost", "Services de Windows", "Une boîte qui contient des services : réseau, son, mises à jour…"),
    ("dwm", "Affichage des fenêtres", "Dessine toutes les fenêtres à l'écran. Monte quand l'écran bouge beaucoup."),
    ("fontdrvhost", "Polices", "Dessine les caractères, dans une zone protégée."),
    ("explorer", "Explorateur Windows", "Le Bureau, la barre des tâches et les dossiers."),
    ("sihost", "Bureau de Windows", "Menu Démarrer, notifications et fond d'écran."),
    ("taskhostw", "Tâches de Windows", "Fait tourner de petites tâches prévues par Windows."),
    ("ctfmon", "Saisie de texte", "Clavier, émojis et langues."),
    ("textinputhost", "Saisie de texte", "Clavier à l'écran et panneau des émojis."),
    ("conhost", "Fenêtre de commande", "Affiche un programme en ligne de commande."),
    ("openconsole", "Fenêtre de commande", "Affiche un programme en ligne de commande."),
    ("runtimebroker", "Autorisations", "Vérifie ce que les applications du Store ont le droit de faire."),
    ("dllhost", "Hôte de composants", "Fait tourner un morceau de Windows à part : aperçus, miniatures…"),
    ("rundll32", "Hôte de composants", "Lance un morceau de Windows ou d'un pilote."),
    ("backgroundtaskhost", "Tâches de fond", "Fait travailler une application du Store fermée."),
    ("applicationframehost", "Cadre des applications", "Porte la fenêtre des applications du Store."),
    ("shellexperiencehost", "Éléments du Bureau", "Panneaux de la barre des tâches : réseau, heure…"),
    ("shellhost", "Éléments du Bureau", "Panneaux de la barre des tâches : réseau, heure…"),
    ("startmenuexperiencehost", "Menu Démarrer", "Affiche le menu Démarrer."),
    ("searchhost", "Recherche de Windows", "La recherche de la barre des tâches."),
    ("searchindexer", "Index de recherche", "Lit tes fichiers pour les retrouver vite. Travaille quand le PC est calme."),
    ("searchprotocolhost", "Index de recherche", "Lit les fichiers pour l'index de recherche."),
    ("searchfilterhost", "Index de recherche", "Lit les fichiers pour l'index de recherche."),
    ("spoolsv", "Impression", "File d'attente des imprimantes."),
    ("audiodg", "Son de Windows", "Effets et mélange du son."),
    ("wudfhost", "Pilotes", "Fait tourner des pilotes d'appareils à part, par sécurité."),
    ("wmiprvse", "Informations du PC", "Répond aux programmes qui interrogent Windows sur le PC."),
    ("wmiapsrv", "Informations du PC", "Mesures de Windows, à la demande d'un programme."),
    ("unsecapp", "Informations du PC", "Transmet les réponses de Windows à un programme."),
    ("dashost", "Appareils sans fil", "Relie les appareils du réseau et du Bluetooth."),
    ("msmpeng", "Antivirus de Windows", "Vérifie les fichiers ouverts. Monte pendant une analyse ou une installation."),
    ("nissrv", "Antivirus de Windows", "Surveille le réseau pour l'antivirus."),
    ("mpdefendercoreservice", "Antivirus de Windows", "Base de l'antivirus de Windows."),
    ("securityhealthservice", "Sécurité Windows", "Surveille l'état de la protection."),
    ("securityhealthsystray", "Sécurité Windows", "L'icône de protection, près de l'heure."),
    ("smartscreen", "Filtre SmartScreen", "Vérifie les programmes téléchargés avant de les ouvrir."),
    ("sgrmbroker", "Sécurité Windows", "Vérifie que Windows n'a pas été modifié."),
    ("tiworker", "Mises à jour de Windows", "Installe les mises à jour. Prend beaucoup, puis se calme."),
    ("trustedinstaller", "Mises à jour de Windows", "Installe et retire les morceaux de Windows."),
    ("mousocoreworker", "Mises à jour de Windows", "Cherche les mises à jour."),
    ("compattelrunner", "Mesures de Microsoft", "Prépare des informations sur le PC pour Microsoft. Peut être arrêté."),
    ("taskmgr", "Gestionnaire de Windows", "Celui que Windows fournit."),
    ("wslservice", "Linux pour Windows", "Fait tourner Linux dans Windows."),
    ("vmmem", "Machine virtuelle", "Mémoire prise par Linux ou une machine virtuelle."),
    ("vmmemwsl", "Linux pour Windows", "Mémoire prise par Linux."),
    ("vmcompute", "Machines virtuelles", "Gère les machines virtuelles."),
    ("gamebarpresencewriter", "Barre de jeu Xbox", "Signale le jeu en cours à Xbox."),
    ("gameinputsvc", "Manettes de jeu", "Lit les manettes et les volants."),
    ("gamingservices", "Services de jeu Xbox", "Installe et met à jour les jeux Xbox."),
    ("widgets", "Widgets", "Météo et actualités de la barre des tâches. Peut être arrêté."),
    ("widgetservice", "Widgets", "Météo et actualités de la barre des tâches. Peut être arrêté."),
    ("lockapp", "Écran de verrouillage", "En pause tant que le PC est déverrouillé."),
    ("systemsettings", "Paramètres de Windows", "La fenêtre des réglages."),
    ("phoneexperiencehost", "Mobile connecté", "Relie le téléphone au PC. Peut être arrêté."),
    ("useroobebroker", "Accueil de Windows", "Écrans de bienvenue après une mise à jour."),
    // Ce que tout le monde a.
    ("msedgewebview2", "Pages web intégrées", "Affiche des pages web dans une autre application."),
    ("chrome", "", "Le navigateur de Google. Un processus par onglet et par extension."),
    ("msedge", "", "Le navigateur de Microsoft. Un processus par onglet et par extension."),
    ("firefox", "", "Le navigateur de Mozilla. Un processus par groupe d'onglets."),
    ("opera", "", "Un navigateur. Un processus par onglet et par extension."),
    ("brave", "", "Un navigateur. Un processus par onglet et par extension."),
    ("discord", "", "Messages et vocal. Prend moins avec l'accélération matérielle allumée."),
    ("steam", "", "La boutique de jeux de Valve."),
    ("steamwebhelper", "Pages de Steam", "Affiche la boutique et la bibliothèque de Steam."),
    ("epicgameslauncher", "", "La boutique de jeux d'Epic."),
    ("spotify", "", "Musique."),
    ("onedrive", "", "Copie tes fichiers sur internet. Monte quand il en envoie beaucoup."),
    ("teams", "", "Réunions et messages de Microsoft."),
    ("ms-teams", "", "Réunions et messages de Microsoft."),
    ("code", "", "Éditeur de code. Chaque extension ajoute du poids."),
    ("claude", "", "L'assistant d'Anthropic."),
    ("obs64", "", "Enregistre et diffuse l'écran."),
    ("nvcontainer", "Services NVIDIA", "Réglages et superposition de la carte graphique."),
    ("nvdisplay.container", "Services NVIDIA", "Pilote de la carte graphique."),
    ("nvidia overlay", "Superposition NVIDIA", "Captures et statistiques par-dessus les jeux."),
    ("java", "Java", "Fait tourner un programme Java, comme Minecraft."),
    ("javaw", "Java", "Fait tourner un programme Java, comme Minecraft."),
    ("python", "Python", "Fait tourner un script Python."),
    ("pythonw", "Python", "Fait tourner un script Python, sans fenêtre."),
    ("node", "Node.js", "Fait tourner un programme JavaScript."),
    ("powershell", "PowerShell", "Ligne de commande de Windows."),
    ("pwsh", "PowerShell", "Ligne de commande de Windows."),
    ("cmd", "Invite de commandes", "Ligne de commande de Windows."),
    ("windowsterminal", "Terminal", "La fenêtre des lignes de commande."),
];

/// Ceux sans qui Windows s'arrête.
const VITAL: [&str; 12] = ["", "system", "registry", "memory compression", "memcompression", "secure system", "smss", "csrss", "wininit", "winlogon", "services", "lsass"];

/// Programmes qui en font tourner un autre : le script compte plus qu'eux.
const HOSTS: [&str; 8] = ["python", "pythonw", "java", "javaw", "node", "wscript", "cscript", "electron"];

/// « Chrome.EXE » → « chrome ».
pub fn stem(name: &str) -> String {
    let low = name.to_lowercase();
    low.strip_suffix(".exe").map_or(low.clone(), str::to_owned)
}

/// Nom affiché et explication. Le nom est vide si celui du programme convient.
pub fn about(stem: &str) -> Option<(&'static str, &'static str)> {
    KNOWN.iter().find(|k| k.0 == stem).map(|k| (k.1, k.2))
}

pub fn is_vital(stem: &str) -> bool {
    VITAL.contains(&stem)
}

pub fn is_host(stem: &str) -> bool {
    HOSTS.contains(&stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_clean() {
        for (i, k) in KNOWN.iter().enumerate() {
            assert_eq!(k.0, stem(k.0));
            assert!(KNOWN[..i].iter().all(|o| o.0 != k.0), "{} en double", k.0);
            assert!(k.2.ends_with(['.', '…']) && k.2.chars().count() < 86, "{}", k.0);
        }
        assert_eq!(stem("Chrome.EXE"), "chrome");
        assert!(is_vital("csrss") && !is_vital("explorer") && is_vital(""));
    }
}
