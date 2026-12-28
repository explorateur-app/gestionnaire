//! Gestionnaire de tâches. `app` est indépendant de la fenêtre : il se pilote et se dessine
//! aussi en mémoire, ce qui permet de l'essayer sans rien afficher.

pub mod act;
pub mod admin;
pub mod after;
pub mod app;
pub mod base;
pub mod format;
pub mod integration;
pub mod journal;
pub mod known;
pub mod paint;
pub mod probe;
pub mod recorder;
pub mod replace;
pub mod services;
pub mod settings;
pub mod setup;
pub mod shell;
pub mod startup;
pub mod system;
pub mod theme;
pub mod gfx;
pub mod ui;
pub mod window;
pub mod wake;
pub mod watch;

/// Note un problème dans `erreurs.txt`, à côté des réglages.
pub fn log(text: &str) {
    use std::io::Write;
    let dir = settings::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("erreurs.txt")) {
        let _ = writeln!(f, "{} {text}", format::stamp(format::now()));
    }
}
