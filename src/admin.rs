//! Le peu qui demande un administrateur. Le programme se relance avec ses droits, fait
//! exactement une chose, note le résultat et se ferme. Il ne reçoit que des ordres connus.

use crate::act::{self, Deed, Fail, Target};
use crate::base::Bases;
use crate::integration::Spot;
use crate::replace::Place;
use crate::services;
use crate::startup::{self, Source};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Fichier de résultat, au nom imprévisible.
fn note() -> PathBuf {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(crate::format::now());
    std::env::temp_dir().join(format!("gestionnaire-{:016x}.txt", h.finish()))
}

/// Un nom écrit en hexadécimal ne peut rien ajouter à une commande.
pub fn hex(text: &str) -> String {
    text.encode_utf16().map(|c| format!("{c:04x}")).collect()
}

pub fn unhex(hex: &str) -> Option<String> {
    let units: Option<Vec<u16>> = hex.as_bytes().chunks(4).map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect();
    String::from_utf16(&units?).ok()
}

/// Donne un ordre en administrateur. `Ok(false)` : l'utilisateur a refusé.
fn ask(what: &str) -> Result<bool, String> {
    // Déjà administrateur, ou en essai : inutile de poser la question.
    let bases = Bases::here();
    if crate::system::is_admin() || bases.trial.is_some() {
        let args: Vec<String> = what.split(' ').map(str::to_owned).collect();
        return obey(&bases, &args[0], &args[1..]).map(|()| true);
    }
    ask_from(&std::env::current_exe().map_err(|e| e.to_string())?, what)
}

/// Pose la question de Windows, puis lit le résultat.
fn ask_from(exe: &Path, what: &str) -> Result<bool, String> {
    let file = note();
    if !crate::shell::elevated(exe, &format!("--admin \"{}\" {what}", file.display()))? {
        return Ok(false);
    }
    let text = std::fs::read_to_string(&file).map_err(|_| "La demande en administrateur n'a pas répondu.".to_owned())?;
    let _ = std::fs::remove_file(&file);
    match text.strip_prefix("erreur ") {
        Some(e) => Err(e.trim().into()),
        None => Ok(true),
    }
}

/// Coupe ou rallume un démarrage commun à tout le PC.
pub fn startup(source: Source, id: &str, on: bool) -> Result<bool, String> {
    ask(&format!("demarrage {} {} {}", source.code(), on as u8, hex(id)))
}

pub fn service(name: &str, order: &str) -> Result<bool, String> {
    ask(&format!("service {order} {}", hex(name)))
}

pub fn replace(on: bool) -> Result<bool, String> {
    ask(&format!("remplacer {}", on as u8))
}

/// Met la version installée à la place de la vieille copie, même quand c'est la vieille qui tourne.
pub fn refresh() -> Result<bool, String> {
    let installed = Spot::here().exe();
    if crate::system::is_admin() || Bases::here().trial.is_some() {
        return Place::here().set(true, &installed).map(|()| true).map_err(|e| e.to_string());
    }
    ask_from(&installed, "remplacer 1")
}

pub fn act(all: &[Target], deed: Deed) -> Result<bool, String> {
    let list: Vec<String> = all.iter().map(|t| format!("{}:{}", t.pid, t.created)).collect();
    ask(&format!("programme {} {}", deed.code(), list.join(",")))
}

/// Côté administrateur : `<fichier de résultat> <ordre> …`.
pub fn serve(args: &[String]) -> bool {
    let [file, order, rest @ ..] = args else { return false };
    let answer = obey(&Bases::here(), order, rest).map_or_else(|e| format!("erreur {e}"), |()| "fait".into());
    write(Path::new(file), &answer).is_ok()
}

/// Le fichier ne doit pas exister : impossible de faire écraser autre chose.
fn write(file: &Path, text: &str) -> std::io::Result<()> {
    OpenOptions::new().write(true).create_new(true).open(file)?.write_all(text.as_bytes())
}

fn target(text: &str) -> Option<Target> {
    let (pid, created) = text.split_once(':')?;
    Some(Target { pid: pid.parse().ok()?, created: created.parse().ok()? })
}

/// Ce qu'on dit à l'utilisateur quand Windows refuse.
pub fn explain(f: Fail) -> String {
    match f {
        Fail::Denied => "Windows protège ce programme : même un administrateur ne peut pas y toucher.".into(),
        Fail::Gone => "Ce programme s'est déjà fermé.".into(),
        Fail::Vital => "Windows s'arrêterait avec lui : je n'y touche pas.".into(),
        Fail::Other(e) => e,
    }
}

fn obey(bases: &Bases, order: &str, rest: &[String]) -> Result<(), String> {
    match (order, rest) {
        ("demarrage", [source, on, name]) => {
            let source = Source::from_code(source).filter(|s| s.admin()).ok_or("Réglage inconnu.")?;
            startup::set(bases, source, &unhex(name).ok_or("Nom illisible.")?, on == "1").map_err(|e| e.to_string())
        }
        ("service", [what, name]) => services::control(&unhex(name).ok_or("Nom illisible.")?, what),
        ("remplacer", [on]) => {
            let me = std::env::current_exe().map_err(|e| e.to_string())?;
            Place::here().set(on == "1", &me).map_err(|e| e.to_string())
        }
        ("programme", [deed, list]) => {
            let deed = Deed::from_code(deed).ok_or("Ordre inconnu.")?;
            let mut last = Ok(());
            for t in list.split(',') {
                match act::act(target(t).ok_or("Programme illisible.")?, deed) {
                    // Parti avec un autre de la liste.
                    Ok(()) | Err(Fail::Gone) => {}
                    Err(e) => last = Err(explain(e)),
                }
            }
            last
        }
        _ => Err("Ordre inconnu.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_orders() {
        let root = std::env::temp_dir().join(format!("gestionnaire-admin-{}", std::process::id()));
        let b = Bases::under(&root);
        std::fs::create_dir_all(&root).unwrap();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(obey(&b, "demarrage", &s(&["moi", "0", "0041"])).is_err());
        assert!(obey(&b, "programme", &s(&["effacer", "12:3"])).is_err());
        assert!(obey(&b, "programme", &s(&["finir", "4:0"])).is_err());
        assert!(obey(&b, "programme", &s(&["finir", "douze"])).is_err());
        assert!(obey(&b, "service", &s(&["effacer", "0041"])).is_err());
        assert!(obey(&b, "effacer", &s(&["C:"])).is_err());
        assert_eq!(unhex(&hex("Été \"x\" & calc")).unwrap(), "Été \"x\" & calc");
        assert_eq!(target("12:345"), Some(Target { pid: 12, created: 345 }));
        let f = root.join("resultat.txt");
        write(&f, "a").unwrap();
        assert!(write(&f, "b").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
