//! Relève les ralentissements : processeur, mémoire ou disque à fond, fenêtre qui ne répond plus.
//!
//! La fenêtre le fait tant qu'elle est ouverte. En option, un veilleur sans fenêtre, lancé avec
//! Windows (`--veilleur`), le fait tout le temps. Un seul des deux à la fois.
//!
//! Il écrit aussi, toutes les dix secondes, ce qui tourne. Ce petit fichier est effacé quand le PC
//! s'éteint normalement : s'il est encore là au démarrage suivant, le PC s'est arrêté d'un coup.

use crate::base::Bases;
use crate::format::{SECOND, now};
use crate::integration::Spot;
use crate::journal::{self, Cause, Fact};
use crate::probe::Probe;
use crate::settings::data_dir;
use crate::startup;
use crate::wake::{WM_WAKE, Waker};
use crate::watch::{Group, Kind, Snap, Watch};
use crate::window::quiet;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

/// Secondes entre deux mesures du veilleur.
const PACE: f64 = 4.0;
/// Entre deux notes de ce qui tourne.
const NOTE: i64 = 10 * SECOND;
/// Au-delà, le PC dormait : ce qui précède est clos.
const NAP: i64 = 60 * SECOND;

/// Un ralentissement en cours.
struct Spell {
    from: i64,
    /// Dernière mesure au-dessus du seuil.
    to: i64,
    /// Durée mesurée au-dessus du seuil, pour les moyennes.
    time: f64,
    /// Total de chaque programme, pondéré par la durée.
    who: HashMap<String, (f64, Option<PathBuf>)>,
}

#[derive(Default)]
pub struct Recorder {
    spells: HashMap<(Cause, String), Spell>,
    seen: i64,
    noted: i64,
    note: Option<std::fs::File>,
    slot: u64,
}

/// Durée à partir de laquelle on en parle, en secondes.
fn least(what: Cause) -> i64 {
    match what {
        Cause::Cpu => 8,
        Cause::Memory | Cause::Disk => 15,
        _ => 4,
    }
}

impl Recorder {
    /// Reprend la suite : note un arrêt brutal s'il y en a eu un, et retire les vieux relevés.
    pub fn start() -> Recorder {
        let n = now();
        journal::trim(n);
        let booted = n - unsafe { GetTickCount64() } as i64 * (SECOND / 1000);
        if let Some(last) = std::fs::read(state()).ok().and_then(|t| last_words(&t)) {
            // Sans redémarrage depuis, c'est Gestionnaire qui s'est arrêté, pas le PC.
            if last.at < booted {
                journal::add(&[last]);
            }
        }
        let _ = std::fs::remove_file(state());
        Recorder::default()
    }

    /// Une mesure de plus : rend les ralentissements qui viennent de finir.
    pub fn look(&mut self, s: &Snap, now: i64) -> Vec<Fact> {
        let before = std::mem::replace(&mut self.seen, now);
        let mut out = Vec::new();
        if before == 0 || now - before > NAP || now < before {
            out = self.close(|_| true);
            // La première mesure n'a rien à comparer.
            return out;
        }
        let step = (now - before) as f64 / SECOND as f64;
        let mut high: Vec<((Cause, String), Vec<&Group>)> = Vec::new();
        for (what, on) in [(Cause::Cpu, s.cpu > 0.9), (Cause::Memory, s.memory.ratio() > 0.92), (Cause::Disk, s.disk() > 0.95)] {
            if on {
                high.push(((what, String::new()), s.groups.iter().collect()));
            }
        }
        // Un programme en pause ne répond pas non plus, mais c'est voulu.
        high.extend(s.groups.iter().filter(|g| g.hung && !g.suspended()).map(|g| ((Cause::Hung, g.key.to_string()), vec![g])));
        for (key, groups) in high {
            let what = key.0;
            let spell = self.spells.entry(key).or_insert_with(|| Spell { from: before, to: now, time: 0.0, who: HashMap::new() });
            spell.to = now;
            spell.time += step;
            for g in groups {
                let v = match what {
                    Cause::Cpu => g.load.cpu as f64,
                    Cause::Memory => g.load.memory as f64,
                    Cause::Disk => g.load.disk,
                    _ => 1.0,
                };
                if v > 0.0 {
                    let one = spell.who.entry(g.title.clone()).or_insert_with(|| (0.0, g.path.as_ref().map(|p| p.to_path_buf())));
                    one.0 += v * step;
                }
            }
        }
        // Un creux de quelques secondes ne coupe pas un ralentissement en deux.
        let grace = (4 * SECOND).max((step * 1.5) as i64 * SECOND);
        out.extend(self.close(|spell| now - spell.to > grace));
        out
    }

    fn close(&mut self, done: impl Fn(&Spell) -> bool) -> Vec<Fact> {
        let mut out: Vec<Fact> = Vec::new();
        self.spells.retain(|(what, _), spell| {
            if !done(spell) {
                return true;
            }
            let seconds = (spell.to - spell.from) / SECOND;
            if seconds >= least(*what) {
                out.push(fact(*what, spell, seconds as u32));
            }
            false
        });
        out.sort_by_key(|f| f.at);
        out
    }

    /// Note ce qui tourne, au cas où le PC s'arrêterait dans la seconde.
    fn note(&mut self, s: &Snap, now: i64) {
        if now - self.noted < NOTE && now >= self.noted {
            return;
        }
        self.noted = now;
        if self.note.is_none() {
            use std::os::windows::fs::OpenOptionsExt;
            let _ = std::fs::create_dir_all(data_dir());
            // Écrit pour de bon tout de suite : une coupure n'attend pas.
            self.note = std::fs::OpenOptions::new().create(true).write(true).truncate(true).custom_flags(0x8000_0000).open(state()).ok();
        }
        let Some(f) = &mut self.note else { return };
        // Deux places à tour de rôle : une écriture coupée en deux laisse l'autre intacte.
        self.slot ^= 1;
        let line = words(s, now);
        let _ = f.seek(SeekFrom::Start(self.slot * PLACE as u64)).and_then(|_| f.write_all(&line));
    }

    /// Mesure, écrit ce qui est à écrire, et dit s'il y a du nouveau.
    pub fn record(&mut self, s: &Snap) -> bool {
        let n = now();
        let facts = self.look(s, n);
        journal::add(&facts);
        self.note(s, n);
        !facts.is_empty()
    }

    /// Fin normale : plus rien à dire sur ce qui tournait.
    pub fn finish(&mut self) {
        journal::add(&self.close(|_| true));
        self.note = None;
        let _ = std::fs::remove_file(state());
    }
}

fn fact(what: Cause, spell: &Spell, seconds: u32) -> Fact {
    let mut who: Vec<(&String, f64, &Option<PathBuf>)> = spell.who.iter().map(|(n, (v, p))| (n, v / spell.time.max(0.001), p)).collect();
    who.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    // Seulement ceux qui comptent vraiment.
    let floor = match what {
        Cause::Cpu => 0.05,
        Cause::Memory => 100e6,
        Cause::Disk => 1e6,
        _ => 0.0,
    };
    let most = who.first().map_or(0.0, |w| w.1);
    who.retain(|w| w.1 >= floor && w.1 >= most * 0.2);
    who.truncate(3);
    let path = who.first().and_then(|w| w.2.clone());
    let who = if what == Cause::Hung { who.into_iter().map(|w| (w.0.clone(), 0.0)).collect() } else { who.into_iter().map(|w| (w.0.clone(), w.1)).collect() };
    Fact { at: spell.from, what, seconds, count: 1, who, path, note: String::new() }
}

// ---------------------------------------------------------------- dernier état

fn state() -> PathBuf {
    data_dir().join("dernier-etat.txt")
}

/// Taille d'une note. Les disques écrivent 512 octets d'un seul coup.
const PLACE: usize = 512;

/// Les programmes qu'on se rappellerait avoir ouverts, sur une ligne de taille fixe.
fn words(s: &Snap, now: i64) -> Vec<u8> {
    let share = |g: &Group| (g.calm.cpu + g.calm.gpu) as f64 + g.load.memory as f64 / s.memory.total.max(1) as f64;
    let mut all: Vec<&Group> = s.groups.iter().filter(|g| g.kind != Kind::Windows && (g.kind == Kind::App || share(g) > 0.05)).collect();
    all.sort_by(|a, b| share(b).total_cmp(&share(a)));
    let name = |g: &Group| g.title.replace(|c: char| c.is_control() || c == '|', " ").chars().take(40).collect::<String>();
    let names: Vec<String> = all.into_iter().take(4).map(name).collect();
    let mut line = format!("{now}\t{}\t.", names.join("|")).into_bytes();
    // Quatre noms de quarante lettres tiennent toujours, même accentuées.
    line.truncate(PLACE - 1);
    line.resize(PLACE - 1, b' ');
    line.push(b'\n');
    line
}

fn last_words(notes: &[u8]) -> Option<Fact> {
    let one = |note: &[u8]| {
        let text = String::from_utf8_lossy(note);
        let mut f = text.split('\t');
        let at: i64 = f.next()?.parse().ok()?;
        let who = f.next()?.split('|').filter(|n| !n.is_empty()).map(|n| (n.to_owned(), 0.0)).collect();
        // Le point final dit que la ligne est entière.
        f.next()?.starts_with('.').then_some(Fact { at, what: Cause::Cut, seconds: 0, count: 1, who, path: None, note: String::new() })
    };
    notes.chunks(PLACE).filter_map(one).max_by_key(|f| f.at)
}

// ---------------------------------------------------------------- veilleur

fn class() -> PCWSTR {
    if quiet() { w!("GestionnaireVeilleurEssai") } else { w!("GestionnaireVeilleur") }
}

thread_local! {
    static POST: RefCell<Option<(Watch, Recorder)>> = const { RefCell::new(None) };
}

unsafe extern "system" fn procedure(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let finish = || POST.with(|p| p.try_borrow_mut().ok().and_then(|mut p| p.take()).into_iter().for_each(|(_, mut r)| r.finish()));
    unsafe {
        match m {
            WM_ENDSESSION if wp.0 != 0 => finish(),
            WM_CLOSE => {
                finish();
                let _ = DestroyWindow(h);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, wp, lp),
        }
    }
    LRESULT(0)
}

/// Le veilleur : une fenêtre jamais montrée, qui sert à savoir quand Windows s'éteint.
pub fn serve() -> Result<()> {
    unsafe {
        // Une seule instance : la classe de fenêtre sert aussi à le trouver.
        let turn = CreateMutexW(None, true, class())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
        let module = GetModuleHandleW(None)?;
        let look = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: module.into(), lpszClassName: class(), ..Default::default() };
        if RegisterClassW(&look) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let h = CreateWindowExW(WS_EX_TOOLWINDOW, class(), w!("Boîte noire de Gestionnaire"), WS_POPUP, 0, 0, 0, 0, None, None, Some(module.into()), None)?;
        let wake = Waker::default();
        wake.attach(h);
        POST.set(Some((Watch::start(&wake, PACE, Probe::light), Recorder::start())));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_WAKE {
                wake.take();
                POST.with(|p| {
                    if let Some((watch, recorder)) = p.borrow_mut().as_mut()
                        && let Some((snap, _)) = watch.take()
                    {
                        recorder.record(&snap);
                    }
                });
            }
            DispatchMessageW(&msg);
        }
        let _ = CloseHandle(turn);
    }
    Ok(())
}

pub fn is_awake() -> bool {
    unsafe {
        let Ok(m) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, class()) else { return false };
        let _ = CloseHandle(m);
        true
    }
}

/// Arrête le veilleur et attend qu'il soit parti.
pub fn dismiss(limit: Duration) -> bool {
    let end = Instant::now() + limit;
    unsafe {
        if let Ok(h) = FindWindowW(class(), None) {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    while is_awake() {
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Nom dans la liste des programmes qui se lancent avec Windows.
pub const NAME: &str = "Gestionnaire (boîte noire)";

fn command() -> String {
    let spot = Spot::here();
    let exe = if spot.is_installed() { spot.exe() } else { std::env::current_exe().unwrap_or_default() };
    format!("\"{}\" --veilleur", exe.display())
}

/// Le veilleur se lance-t-il avec Windows ?
pub fn is_wanted(bases: &Bases) -> bool {
    startup::has(bases, NAME)
}

pub fn want(bases: &Bases, on: bool) -> std::io::Result<()> {
    if on { startup::add(bases, NAME, &command()) } else { startup::drop(bases, NAME) }
}

/// Allume ou éteint le veilleur, maintenant et pour les prochains démarrages.
pub fn switch(bases: &Bases, on: bool) -> std::result::Result<(), String> {
    want(bases, on).map_err(|e| format!("Windows a refusé ce réglage : {e}"))?;
    if on {
        wake_up(bases);
    } else if bases.trial.is_none() && !dismiss(Duration::from_secs(5)) {
        return Err("Le veilleur ne s'est pas arrêté. Il ne démarrera plus avec Windows.".into());
    }
    Ok(())
}

/// Lance le veilleur s'il est demandé et absent.
pub fn wake_up(bases: &Bases) {
    // Un essai ne lance rien.
    if bases.trial.is_none() && is_wanted(bases) && !is_awake() {
        if let Err(e) = crate::act::launch(&command(), false) {
            crate::log(&format!("veilleur : {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::Target;
    use crate::probe::Memory;
    use crate::watch::{Load, Proc};

    fn group(title: &str, cpu: f32, memory: u64, hung: bool) -> Group {
        let load = Load { cpu, memory, disk: 0.0, gpu: 0.0 };
        let one = Proc { at: Target { pid: 1, created: 1 }, parent: 0, name: title.into(), role: String::new(), path: None, load, calm: load, threads: 1, handles: 1, suspended: false };
        Group { key: title.into(), title: title.into(), maker: String::new(), about: "", kind: Kind::App, path: None, load, calm: load, members: vec![one], windows: vec![], hung, vital: false }
    }

    fn snap(cpu: f32, hung: bool) -> Snap {
        let memory = Memory { total: 16 << 30, used: 8 << 30, ..Default::default() };
        Snap { cpu, memory, groups: vec![group("Rendu", cpu * 0.8, 1 << 30, false), group("Éditeur", cpu * 0.1, 3 << 30, hung), group("Rien", 0.0, 1 << 20, false)], ..Default::default() }
    }

    /// Joue des mesures d'une seconde : (processeur, bloqué).
    fn play(r: &mut Recorder, from: i64, all: &[(f32, bool)]) -> Vec<Fact> {
        all.iter().enumerate().flat_map(|(i, &(cpu, hung))| r.look(&snap(cpu, hung), from + i as i64 * SECOND)).collect()
    }

    #[test]
    fn notes_real_slowdowns_only() {
        let n = 134_000_000_000_000_000;
        let mut r = Recorder::default();
        // Trois secondes à fond : pas de quoi en parler.
        let short = [&[(0.2, false)][..], &[(1.0, false); 3], &[(0.2, false); 8]].concat();
        assert!(play(&mut r, n, &short).is_empty());
        // Vingt secondes, avec un creux de deux secondes au milieu : un seul ralentissement.
        let long = [&[(0.2, false)][..], &[(1.0, false); 10], &[(0.3, false); 2], &[(1.0, false); 8], &[(0.2, false); 8]].concat();
        let got = play(&mut r, n + 60 * SECOND, &long);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].what, got[0].seconds, got[0].at), (Cause::Cpu, 20, n + 60 * SECOND));
        // Le plus gourmand d'abord ; celui qui ne faisait rien n'est pas cité.
        assert_eq!(got[0].who.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["Rendu"]);
        assert!((got[0].who[0].1 - 0.8).abs() < 0.01);
        assert_eq!(got[0].detail(), "Le plus gourmand : Rendu 80 %.");
    }

    #[test]
    fn notes_frozen_windows_and_naps() {
        let n = 134_000_000_000_000_000;
        let mut r = Recorder::default();
        let got = play(&mut r, n, &[&[(0.1, false); 2][..], &[(0.1, true); 7], &[(0.1, false); 8]].concat());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title(), "Éditeur n'a pas répondu pendant 7 s");
        // Le PC s'endort au milieu : la nuit ne compte pas comme un ralentissement.
        assert!(play(&mut r, n + 100 * SECOND, &[(1.0, false); 11]).is_empty());
        let got = r.look(&snap(1.0, false), n + 30_000 * SECOND);
        assert_eq!((got.len(), got[0].seconds), (1, 10));
    }

    #[test]
    fn remembers_what_was_running() {
        let n = 134_000_000_000_000_000;
        let (a, b) = (words(&snap(0.5, false), n), words(&snap(0.5, false), n + NOTE));
        assert_eq!((a.len(), b.len()), (PLACE, PLACE));
        let last = last_words(&[&b[..], &a].concat()).unwrap();
        assert_eq!((last.at, last.what), (n + NOTE, Cause::Cut));
        assert_eq!(last.who[0].0, "Rendu");
        // La plus récente coupée en deux : l'autre sert.
        let mut torn = b.clone();
        torn[25..].fill(0);
        assert_eq!(last_words(&[&torn[..], &a].concat()).unwrap().at, n);
        assert!(last_words(b"").is_none());
        // Des noms très longs tiennent quand même.
        let mut s = snap(0.5, false);
        s.groups = (0..6).map(|i| group(&"é".repeat(300 + i), 0.5, 1 << 30, false)).collect();
        assert_eq!(last_words(&[a, words(&s, n + NOTE)].concat()).unwrap().who.len(), 4);
    }

    #[test]
    fn starts_with_windows_only_when_asked() {
        let root = std::env::temp_dir().join(format!("gestionnaire-veilleur-{}", std::process::id()));
        let b = Bases::under(&root);
        assert!(!is_wanted(&b));
        want(&b, true).unwrap();
        assert!(is_wanted(&b));
        // Coupé depuis la page Démarrage, puis demandé à nouveau ici.
        startup::set(&b, startup::Source::User, NAME, false).unwrap();
        assert!(!is_wanted(&b));
        want(&b, true).unwrap();
        assert!(is_wanted(&b));
        want(&b, false).unwrap();
        want(&b, false).unwrap();
        assert!(!is_wanted(&b));
        let name = root.file_name().unwrap().to_string_lossy().into_owned();
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(format!(r"Software\Gestionnaire-essai\{name}")).unwrap();
    }
}
