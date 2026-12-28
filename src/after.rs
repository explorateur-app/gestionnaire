//! « Quand c'est fini… » : attendre qu'un programme ait terminé, puis prévenir, mettre le PC
//! en veille ou l'éteindre.
//!
//! Le PC ne s'éteint jamais de force : si un document n'est pas enregistré, Windows attend.

use crate::act::Target;
use crate::watch::{Group, Load, Snap};
use std::path::Path;
use std::sync::Arc;
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Ce que « fini » veut dire.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum When {
    /// Le programme se ferme.
    Closed,
    /// Il est ouvert, mais ne travaille plus.
    Quiet,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Then {
    Tell,
    Sleep,
    Off,
}

pub const WHENS: [(When, &str); 2] = [(When::Closed, "Il se ferme"), (When::Quiet, "Il ne travaille plus")];
pub const THENS: [(Then, &str); 3] = [(Then::Tell, "Préviens-moi"), (Then::Sleep, "Mets le PC en veille"), (Then::Off, "Éteins le PC")];

/// Le programme attendu : tout son groupe, ou un seul processus.
#[derive(Clone, PartialEq, Debug)]
pub enum Subject {
    Whole(Arc<str>),
    One(Target),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Wish {
    pub subject: Subject,
    pub title: String,
    pub path: Option<Arc<Path>>,
    pub when: When,
    pub then: Then,
}

/// Secondes sans travailler avant de dire que c'est fini.
pub const CALM: f64 = 60.0;
/// Absent aussi longtemps, il est fermé. Une mise à jour ferme et rouvre en moins que ça.
const GONE: f64 = 6.0;
/// Secondes pour annuler avant la veille ou l'arrêt.
pub const COUNT: f64 = 60.0;

/// Une attente en cours.
#[derive(Clone, Debug)]
pub struct Vigil {
    pub wish: Wish,
    /// Début, en secondes de l'application.
    pub from: f64,
    /// Il a travaillé au moins une fois : sans ça, il n'a rien à finir.
    pub worked: bool,
    still: Option<f64>,
}

/// Un programme au repos bouge toujours un peu.
fn works(l: &Load) -> bool {
    l.cpu > 0.01 || l.disk > 200e3 || l.gpu > 0.03
}

impl Vigil {
    pub fn new(wish: Wish, now: f64) -> Vigil {
        Vigil { wish, from: now, worked: false, still: None }
    }

    fn load(&self, s: &Snap) -> Option<Load> {
        match &self.wish.subject {
            Subject::Whole(key) => s.groups.iter().find(|g| g.key == *key).map(|g| g.load),
            Subject::One(at) => s.groups.iter().flat_map(|g| &g.members).find(|p| p.at == *at).map(|p| p.load),
        }
    }

    pub fn is_about(&self, g: &Group) -> bool {
        match &self.wish.subject {
            Subject::Whole(key) => g.key == *key,
            Subject::One(at) => g.members.iter().any(|p| p.at == *at),
        }
    }

    /// Une mesure de plus. `true` : c'est fini.
    pub fn look(&mut self, s: &Snap, now: f64) -> bool {
        let load = self.load(s);
        let (idle, need) = match (load, self.wish.when) {
            // Fermé, il ne travaillera plus : c'est fini dans les deux cas.
            (None, _) => (true, GONE),
            (Some(_), When::Closed) => (false, GONE),
            (Some(l), When::Quiet) => {
                let busy = works(&l);
                self.worked |= busy;
                (!busy && self.worked, CALM)
            }
        };
        if !idle {
            self.still = None;
            return false;
        }
        now - *self.still.get_or_insert(now) >= need
    }

    /// Depuis combien de secondes il ne fait plus rien.
    pub fn calm(&self, now: f64) -> f64 {
        self.still.map_or(0.0, |s| now - s)
    }
}

// ---------------------------------------------------------------- le PC

/// Tant qu'on attend, Windows ne s'endort pas tout seul. L'écran, lui, peut s'éteindre.
pub fn stay_awake(on: bool) {
    unsafe {
        SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS });
    }
}

/// Ce PC sait-il se mettre en veille ?
pub fn can_sleep() -> bool {
    unsafe { IsPwrSuspendAllowed() }
}

/// Met en veille ou éteint. Une version de développement ne fait jamais que le dire.
pub fn power(then: Then) -> Result<(), String> {
    if cfg!(any(test, debug_assertions)) {
        println!("ordre au PC (essai, sans effet) : {then:?}");
        return Ok(());
    }
    allow().map_err(|e| e.message())?;
    let done = unsafe {
        match then {
            Then::Tell => return Ok(()),
            Then::Sleep if SetSuspendState(false, false, false) => Ok(()),
            Then::Sleep => Err(windows::core::Error::from_thread()),
            // Comme le menu Démarrer : chaque programme peut encore demander d'enregistrer.
            Then::Off => ExitWindowsEx(EWX_POWEROFF | EWX_HYBRID_SHUTDOWN, SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_MINOR_OTHER | SHTDN_REASON_FLAG_PLANNED),
        }
    };
    done.map_err(|e| e.message())
}

/// Windows réclame cette autorisation, que tout utilisateur possède mais qui dort par défaut.
fn allow() -> windows::core::Result<()> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
        let mut all = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
        all.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        let done = LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut all.Privileges[0].Luid).and_then(|()| AdjustTokenPrivileges(token, false, Some(&all), 0, None, None));
        let _ = CloseHandle(token);
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::Kind;

    fn snap(load: Option<f32>) -> Snap {
        let groups = load.map(|cpu| {
            let load = Load { cpu, ..Default::default() };
            Group { key: "rendu".into(), title: "Rendu".into(), maker: String::new(), about: "", kind: Kind::App, path: None, load, calm: load, members: vec![], windows: vec![], hung: false, vital: false }
        });
        Snap { groups: groups.into_iter().collect(), ..Default::default() }
    }

    fn wait(when: When, all: &[(f64, Option<f32>)]) -> Option<f64> {
        let wish = Wish { subject: Subject::Whole("rendu".into()), title: "Rendu".into(), path: None, when, then: Then::Tell };
        let mut v = Vigil::new(wish, 0.0);
        all.iter().find(|(t, l)| v.look(&snap(*l), *t)).map(|(t, _)| *t)
    }

    /// Une mesure par seconde, de `from` à `to`.
    fn lasts(from: u32, to: u32, load: Option<f32>) -> Vec<(f64, Option<f32>)> {
        (from..to).map(|t| (t as f64, load)).collect()
    }

    #[test]
    fn waits_for_the_program_to_close() {
        // Ne rien faire n'est pas se fermer.
        assert_eq!(wait(When::Closed, &lasts(0, 500, Some(0.0))), None);
        assert_eq!(wait(When::Closed, &[lasts(0, 10, Some(0.5)), lasts(10, 40, None)].concat()), Some(16.0));
        // Une mise à jour le ferme trois secondes puis le rouvre.
        assert_eq!(wait(When::Closed, &[lasts(0, 10, Some(0.5)), lasts(10, 13, None), lasts(13, 40, Some(0.1))].concat()), None);
    }

    #[test]
    fn waits_for_the_work_to_end() {
        // Jamais commencé : rien à finir.
        assert_eq!(wait(When::Quiet, &lasts(0, 500, Some(0.001))), None);
        assert_eq!(wait(When::Quiet, &[lasts(0, 30, Some(0.4)), lasts(30, 200, Some(0.002))].concat()), Some(90.0));
        // Une pause de quarante secondes entre deux étapes n'est pas la fin.
        assert_eq!(wait(When::Quiet, &[lasts(0, 30, Some(0.4)), lasts(30, 70, Some(0.0)), lasts(70, 100, Some(0.4)), lasts(100, 200, Some(0.0))].concat()), Some(160.0));
        // Fermé avant d'avoir fait quoi que ce soit : fini aussi.
        assert_eq!(wait(When::Quiet, &[lasts(0, 5, Some(0.0)), lasts(5, 40, None)].concat()), Some(11.0));
    }

    /// Ne fait rien au PC, mais prouve que l'autorisation s'obtient.
    #[test]
    fn may_ask_windows() {
        allow().unwrap();
        power(Then::Off).unwrap();
    }
}
