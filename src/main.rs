#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gestionnaire::app::{self, App};
use gestionnaire::settings::Settings;
use gestionnaire::setup::{self, Setup};
use gestionnaire::wake::Waker;
use gestionnaire::window::{self, Look, Turn};
use gestionnaire::{act, admin, log, recorder, replace};
use std::time::Duration;
use windows::Win32::System::Threading::{GetCurrentProcess, HIGH_PRIORITY_CLASS, SetPriorityClass};
use windows::core::{Result, w};

fn main() {
    std::panic::set_hook(Box::new(|info| log(&format!("erreur interne : {info}"))));
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let done = match args.first().map(String::as_str) {
        // Relancé par lui-même avec les droits d'administrateur : une seule tâche, sans fenêtre.
        Some("--admin") => std::process::exit(!admin::serve(&args[1..]) as i32),
        // Relancé avec les droits ordinaires par un administrateur : ouvrir quelque chose.
        Some("--ouvrir") => {
            let text = args.get(1).and_then(|h| admin::unhex(h)).unwrap_or_default();
            std::process::exit(if text.is_empty() { 1 } else { act::open_here(&text, false) as i32 })
        }
        // Lancé par Windows à la place du sien : si la fenêtre ne s'ouvre pas, il reprend la main.
        Some("--remplace") => {
            let done = open_app();
            if done.is_err() && replace::open_original().is_ok() {
                return;
            }
            done
        }
        // Rouvert en administrateur : il prend la suite de la fenêtre ordinaire.
        Some("--releve") => {
            window::close_all(Duration::from_secs(5));
            open_app()
        }
        // Lancé avec Windows, si l'utilisateur l'a demandé : la boîte noire, sans fenêtre.
        Some("--veilleur") => recorder::serve(),
        Some("--installer") => open_setup(false),
        Some("--desinstaller") => open_setup(true),
        _ if setup::is_wanted() => open_setup(false),
        _ => open_app(),
    };
    if let Err(e) = done {
        log(&format!("fenêtre : {e}"));
        std::process::exit(1);
    }
}

fn open_app() -> Result<()> {
    // Sur un PC à genoux, c'est lui qui doit répondre en premier.
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
    }
    let turn = Turn::take();
    if window::call_other() {
        return Ok(());
    }
    let settings = Settings::load();
    let look = Look { class: window::main_class(), title: w!("Gestionnaire"), size: app::SIZE, least: Some(app::LEAST), place: settings.window, maximized: settings.maximized };
    let wake = Waker::default();
    let app = App::new(settings, wake.clone(), window::is_still());
    window::run(Box::new(app), &wake, look, Some(turn))
}

fn open_setup(removing: bool) -> Result<()> {
    let title = if removing { w!("Désinstaller Gestionnaire") } else { w!("Installer Gestionnaire") };
    let look = Look { class: w!("GestionnaireInstallation"), title, size: setup::SIZE, least: None, place: None, maximized: false };
    let wake = Waker::default();
    let page = Setup::new(removing, wake.clone(), window::is_still());
    window::run(Box::new(page), &wake, look, None)
}
