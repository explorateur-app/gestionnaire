//! Boîte noire : ce qui a ralenti, bloqué ou éteint ce PC, et ce qui tournait à ce moment-là.
//!
//! Deux sources. Windows note déjà les plantages, les blocages et les arrêts brutaux : on lit
//! son journal, sans rien y écrire. Les ralentissements, eux, ne sont notés nulle part :
//! `recorder` les relève, et les garde dans un petit fichier à côté des réglages.

use crate::format::{DAY, SECOND, days_ago, plural, size};
use crate::settings::data_dir;
use crate::{known, watch};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::System::EventLog::*;
use windows::core::HSTRING;

/// Jours montrés.
pub const KEPT: i64 = 30;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Cause {
    Cpu,
    Memory,
    Disk,
    /// Une fenêtre ne répondait plus.
    Hung,
    /// Un programme s'est arrêté sur une erreur.
    Crash,
    /// Le PC s'est arrêté sur une erreur de Windows.
    Blue,
    /// Le PC s'est éteint sans prévenir.
    Cut,
}

const CAUSES: [(Cause, &str); 7] =
    [(Cause::Cpu, "processeur"), (Cause::Memory, "memoire"), (Cause::Disk, "disque"), (Cause::Hung, "bloque"), (Cause::Crash, "plante"), (Cause::Blue, "bleu"), (Cause::Cut, "coupure")];

impl Cause {
    pub fn slow(self) -> bool {
        matches!(self, Cause::Cpu | Cause::Memory | Cause::Disk)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Fact {
    /// Date Windows du début.
    pub at: i64,
    pub what: Cause,
    /// 0 : inconnue.
    pub seconds: u32,
    /// Combien de fois, une fois les répétitions du même jour réunies.
    pub count: u32,
    /// Programmes en cause, le premier d'abord. Le chiffre dépend de `what` : part du
    /// processeur, octets de mémoire, octets par seconde.
    pub who: Vec<(String, f64)>,
    /// Programme du premier, pour son icône.
    pub path: Option<PathBuf>,
    /// Fichier en cause, ou code d'erreur.
    pub note: String,
}

impl Fact {
    pub fn title(&self) -> String {
        let who = self.who.first().map_or("Un programme", |w| w.0.as_str());
        let again = |one: &str| match self.count {
            0 | 1 => one.to_owned(),
            n => format!("{one}, {n} fois"),
        };
        let lasting = |one: &str| match (self.count, self.seconds) {
            (0 | 1, 0) => one.to_owned(),
            (0 | 1, s) => format!("{one} pendant {}", span(s)),
            (n, s) => format!("{one} {n} fois, {} en tout", span(s)),
        };
        match self.what {
            Cause::Cpu => lasting("Processeur à fond"),
            Cause::Memory => lasting("Mémoire presque pleine"),
            Cause::Disk => lasting("Disque à fond"),
            Cause::Hung if self.seconds > 0 => lasting(&format!("{who} n'a pas répondu")),
            Cause::Hung => again(&format!("{who} s'est bloqué")),
            Cause::Crash => again(&format!("{who} s'est arrêté sur une erreur")),
            Cause::Blue => "Écran bleu".into(),
            Cause::Cut => "Le PC s'est éteint d'un coup".into(),
        }
    }

    pub fn detail(&self) -> String {
        let around = |lead: String| match self.names() {
            n if n.is_empty() => lead,
            n => format!("{lead} Juste avant : {n}."),
        };
        match self.what {
            Cause::Cpu | Cause::Memory | Cause::Disk => {
                let part = |v: f64| match self.what {
                    Cause::Cpu => format!("{:.0} %", v * 100.0),
                    Cause::Memory => size(v as u64),
                    _ => format!("{}/s", size(v as u64)),
                };
                let all: Vec<String> = self.who.iter().map(|(n, v)| format!("{n} {}", part(*v))).collect();
                if all.is_empty() { "Aucun programme ne dominait.".into() } else { format!("Le plus gourmand : {}.", all.join(", puis ")) }
            }
            Cause::Hung if self.seconds > 0 => "Sa fenêtre ne réagissait plus.".into(),
            Cause::Hung => "Il ne répondait plus : Windows l'a fermé.".into(),
            Cause::Crash if self.note.is_empty() => "Windows n'a pas noté de fichier en cause.".into(),
            Cause::Crash => format!("Fichier en cause : {}.", blame(&self.note)),
            Cause::Blue => {
                let code = u32::from_str_radix(self.note.trim_start_matches("0x"), 16).unwrap_or(0);
                around(format!("Code {}. Piste : {}.", self.note, clue(code)))
            }
            Cause::Cut if self.note == "bouton" => around("Le bouton d'alimentation a été maintenu.".into()),
            Cause::Cut => around("Courant coupé, PC figé ou surchauffe : Windows ne sait pas.".into()),
        }
    }

    fn names(&self) -> String {
        self.who.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(", ")
    }

    // ------------------------------------------------ fichier

    fn line(&self) -> String {
        let clean = |s: &str| s.replace(|c: char| c.is_control() || c == '|' || c == '=', " ");
        let what = CAUSES.iter().find(|w| w.0 == self.what).map_or("", |w| w.1);
        let who: Vec<String> = self.who.iter().map(|(n, v)| format!("{}={v:.4}", clean(n))).collect();
        let path = self.path.as_ref().map_or(String::new(), |p| p.display().to_string());
        format!("{}\t{what}\t{}\t{}\t{}\t{}", self.at, self.seconds, who.join("|"), clean(&self.note), path)
    }

    fn read(line: &str) -> Option<Fact> {
        let mut f = line.split('\t');
        let at = f.next()?.parse().ok()?;
        let what = f.next()?;
        let what = CAUSES.iter().find(|w| w.1 == what)?.0;
        let seconds = f.next()?.parse().ok()?;
        let who = f.next()?.split('|').filter_map(|p| p.split_once('=')).filter_map(|(n, v)| Some((n.to_owned(), v.parse().ok()?))).collect();
        let note = f.next().unwrap_or("").to_owned();
        let path = f.next().filter(|p| !p.is_empty()).map(PathBuf::from);
        Some(Fact { at, what, seconds, count: 1, who, path, note })
    }
}

/// « 48 s », « 3 min », « 1 h 12 ».
pub fn span(seconds: u32) -> String {
    match seconds {
        0..100 => format!("{seconds} s"),
        100..3570 => format!("{} min", (seconds + 30) / 60),
        s => format!("{} h {:02}", s / 3600, s / 60 % 60),
    }
}

/// Fichier en cause, avec ce qu'il est quand on le sait.
fn blame(file: &str) -> String {
    let f = file.to_lowercase();
    let starts = |all: &[&str]| all.iter().any(|a| f.starts_with(a));
    let known = if starts(&["nvwgf2", "nvoglv", "nvlddmkm", "nvd3d", "nvgpucomp", "atidxx", "amdxx", "amdxc", "aticfx", "igd", "igc", "ig9", "ig1", "ig7"]) {
        "le pilote de la carte graphique"
    } else if starts(&["d3d", "dxgi", "vulkan"]) {
        "l'affichage 3D"
    } else if starts(&["ntdll", "kernelbase", "ucrtbase", "kernel32", "msvcp", "vcruntime", "combase"]) {
        "un fichier commun de Windows, l'erreur vient sans doute du programme"
    } else {
        return file.to_owned();
    };
    format!("{file} ({known})")
}

/// Ce que veut dire, le plus souvent, un code d'écran bleu.
fn clue(code: u32) -> &'static str {
    match code {
        0x10E | 0x113 | 0x116 | 0x117 | 0x119 | 0x141 | 0xEA | 0xB4 => "la carte graphique ou son pilote",
        0x1A | 0x12B | 0x4E | 0x50 | 0x2E => "une barrette de mémoire ou un pilote",
        0x24 | 0x7A | 0x7B | 0x77 | 0xED | 0x154 | 0xF4 => "le disque",
        0x124 | 0x101 | 0x9C => "une pièce du PC (processeur, chauffe, alimentation)",
        0x9F | 0x15F => "un pilote qui a mal supporté la veille",
        0x133 => "un pilote ou un disque trop lent à répondre",
        0xEF => "un programme vital de Windows s'est arrêté",
        0x139 | 0xD1 | 0x0A | 0x1E | 0x3B | 0x7E | 0x8E | 0xC2 | 0xC4 | 0xC5 | 0xD5 | 0x1000007E => "un pilote",
        _ => "cherche ce code sur internet",
    }
}

// ---------------------------------------------------------------- relevés de Gestionnaire

pub fn file() -> PathBuf {
    data_dir().join("boite-noire.txt")
}

/// Lignes gardées dans le fichier.
const MOST: usize = 600;

pub fn add(facts: &[Fact]) {
    use std::io::Write;
    if facts.is_empty() {
        return;
    }
    let text: String = facts.iter().map(|f| f.line() + "\n").collect();
    let _ = std::fs::create_dir_all(data_dir());
    let done = std::fs::OpenOptions::new().create(true).append(true).open(file()).and_then(|mut f| f.write_all(text.as_bytes()));
    if let Err(e) = done {
        crate::log(&format!("boîte noire : {e}"));
    }
}

pub fn read(text: &str) -> Vec<Fact> {
    text.lines().filter_map(Fact::read).collect()
}

/// Retire les relevés trop vieux. À ne faire que par celui qui enregistre.
pub fn trim(now: i64) {
    let Ok(text) = std::fs::read_to_string(file()) else { return };
    let old = |l: &&str| Fact::read(l).is_some_and(|f| f.at > days_ago(now, KEPT));
    let kept: Vec<&str> = text.lines().filter(old).collect();
    let kept = &kept[kept.len().saturating_sub(MOST)..];
    if kept.len() < text.lines().count() {
        let temp = data_dir().join(format!("boite-noire.{}.tmp", std::process::id()));
        let body: String = kept.iter().flat_map(|l| [*l, "\n"]).collect();
        if std::fs::write(&temp, body).is_ok() {
            let _ = std::fs::rename(&temp, file());
        }
    }
}

pub fn forget() -> std::io::Result<()> {
    match std::fs::remove_file(file()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------- journal de Windows

/// Ce qu'on garde d'un événement de Windows.
#[derive(Default, Debug)]
struct Event {
    id: u32,
    at: i64,
    data: Vec<(String, String)>,
    binary: String,
}

impl Event {
    /// Par son nom ; les vieux Windows ne donnent que l'ordre.
    fn get(&self, name: &str, place: usize) -> &str {
        self.data.iter().find(|d| d.0 == name).or_else(|| self.data.get(place).filter(|d| d.0.is_empty())).map_or("", |d| d.1.trim())
    }
}

/// Contenu d'une balise, entre `from` et la fin `to`.
fn between<'a>(text: &'a str, from: &str, to: &str) -> Option<&'a str> {
    let rest = &text[text.find(from)? + from.len()..];
    Some(&rest[..rest.find(to)?])
}

fn plain(text: &str) -> String {
    let text = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")].iter().fold(text.to_owned(), |t, (a, b)| t.replace(a, b));
    // Windows glisse des marques invisibles dans ses dates.
    text.replace(['\u{200e}', '\u{200f}'], "")
}

/// « 2026-12-24T16:20:43.9793658Z » en date Windows.
fn instant(text: &str) -> Option<i64> {
    let n: Vec<i64> = text.split(|c: char| !c.is_ascii_digit()).take(6).filter_map(|p| p.parse().ok()).collect();
    let [y, m, d, h, min, s] = n[..] else { return None };
    // Jours depuis 1601, calendrier grégorien.
    let (y2, m2) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y2 * 365 + y2 / 4 - y2 / 100 + y2 / 400 + (m2 * 153 + 2) / 5 + d - 1 - 584_694;
    Some(days * DAY + (h * 3600 + min * 60 + s) * SECOND)
}

fn event(xml: &str) -> Option<Event> {
    let id = xml.find("<EventID").and_then(|i| between(&xml[i..], ">", "</EventID>"))?.parse().ok()?;
    let after = &xml[xml.find("<TimeCreated")?..];
    let quote = after.find(['\'', '"'])?;
    let at = instant(after[quote + 1..].split(['\'', '"']).next()?)?;
    let mut data = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<Data") {
        rest = &rest[i + 5..];
        let Some(end) = rest.find('>') else { break };
        let head = &rest[..end];
        rest = &rest[end + 1..];
        let name = head.split(['\'', '"']).nth(1).unwrap_or("").to_owned();
        let value = if head.ends_with('/') { "" } else { rest.split("</Data>").next().unwrap_or("") };
        data.push((name, plain(value)));
    }
    Some(Event { id, at, data, binary: between(xml, "<Binary>", "</Binary>").unwrap_or("").to_owned() })
}

fn ask(channel: &str, sources: &[&str], ids: &[u32]) -> Vec<Event> {
    let list = |all: Vec<String>| all.join(" or ");
    let query = format!(
        "*[System[Provider[{}] and ({}) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        list(sources.iter().map(|s| format!("@Name='{s}'")).collect()),
        list(ids.iter().map(|i| format!("EventID={i}")).collect()),
        KEPT * 86_400_000
    );
    let mut out = Vec::new();
    unsafe {
        let Ok(found) = EvtQuery(None, &HSTRING::from(channel), &HSTRING::from(query), EvtQueryChannelPath.0 | EvtQueryReverseDirection.0) else { return out };
        let mut buffer = vec![0u16; 8192];
        'all: loop {
            let (mut some, mut n) = ([0isize; 16], 0u32);
            if EvtNext(found, &mut some, 1000, 0, &mut n).is_err() || n == 0 {
                break;
            }
            for h in some.into_iter().take(n as usize).map(EVT_HANDLE) {
                let (mut used, mut count) = (0u32, 0u32);
                let mut render = |b: &mut Vec<u16>, used: &mut u32| EvtRender(None, h, EvtRenderEventXml.0, b.len() as u32 * 2, Some(b.as_mut_ptr().cast()), used, &mut count);
                let mut done = render(&mut buffer, &mut used);
                if done.is_err() && used as usize > buffer.len() * 2 {
                    buffer.resize(used as usize / 2 + 1, 0);
                    done = render(&mut buffer, &mut used);
                }
                if done.is_ok() {
                    let len = (used as usize / 2).min(buffer.len());
                    out.extend(event(String::from_utf16_lossy(&buffer[..len]).trim_end_matches('\0')));
                }
                let _ = EvtClose(h);
            }
            // Un programme qui plante en boucle ne doit pas faire attendre la page.
            if out.len() >= 400 {
                break 'all;
            }
        }
        let _ = EvtClose(found);
    }
    out
}

/// Heure de l'arrêt, rangée en binaire : deux dates, celle du PC puis la même en temps universel.
fn stopped(binary: &str) -> Option<i64> {
    let bytes: Vec<u8> = (32..64).step_by(2).map(|i| u8::from_str_radix(binary.get(i..i + 2)?, 16).ok()).collect::<Option<_>>()?;
    let n = |i: usize| u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]) as i64;
    // Année, mois, jour de la semaine, jour, heure, minute, seconde.
    instant(&format!("{}-{}-{}T{}:{}:{}", n(0), n(1), n(3), n(4), n(5), n(6))).filter(|_| (2000..2200).contains(&n(0)) && (1..=12).contains(&n(1)))
}

/// Nom lisible d'un programme cité par Windows.
fn title(file: &str, path: &str, names: &mut HashMap<String, String>) -> String {
    let key = if path.is_empty() { file } else { path };
    if let Some(n) = names.get(key) {
        return n.clone();
    }
    let known = known::about(&known::stem(file)).map(|k| k.0).filter(|k| !k.is_empty());
    let name = known.map_or_else(|| watch::title_of(file, Some(Path::new(path)).filter(|p| p.is_file())), str::to_owned);
    names.insert(key.to_owned(), name.clone());
    name
}

/// Ce que Windows a noté depuis trente jours.
pub fn from_windows() -> Vec<Fact> {
    let (stops, faults) = std::thread::scope(|s| {
        let a = s.spawn(|| ask("System", &["EventLog", "Microsoft-Windows-Kernel-Power", "Microsoft-Windows-WER-SystemErrorReporting"], &[6008, 41, 1001]));
        let b = s.spawn(|| ask("Application", &["Application Error", "Application Hang"], &[1000, 1002]));
        (a.join().unwrap_or_default(), b.join().unwrap_or_default())
    });
    let mut out = falls(&stops);
    let mut names = HashMap::new();
    for e in &faults {
        let hung = e.id == 1002;
        let (file, path) = if hung { (e.get("AppName", 0), e.get("ExeFileName", 5)) } else { (e.get("AppName", 0), e.get("AppPath", 10)) };
        if file.is_empty() {
            continue;
        }
        out.push(Fact {
            at: e.at,
            what: if hung { Cause::Hung } else { Cause::Crash },
            seconds: 0,
            count: 1,
            who: vec![(title(file, path, &mut names), 0.0)],
            path: Some(PathBuf::from(path)).filter(|p| p.is_absolute()),
            note: if hung { String::new() } else { e.get("ModuleName", 3).to_owned() },
        });
    }
    out
}

/// Réunit les événements qui parlent du même arrêt brutal.
fn falls(all: &[Event]) -> Vec<Fact> {
    // Au redémarrage, Windows écrit deux ou trois notes en quelques minutes.
    let near = |a: i64, b: i64| (a - b).abs() < 600 * SECOND;
    let mut out: Vec<(i64, Fact)> = Vec::new();
    for e in all {
        let i = out.iter().position(|(at, _)| near(*at, e.at)).unwrap_or_else(|| {
            out.push((e.at, Fact { at: e.at, what: Cause::Cut, seconds: 0, count: 1, who: Vec::new(), path: None, note: String::new() }));
            out.len() - 1
        });
        let f = &mut out[i].1;
        match e.id {
            6008 => f.at = stopped(&e.binary).unwrap_or(f.at),
            41 => {
                let code: u32 = e.get("BugcheckCode", 0).parse().unwrap_or(0);
                if code != 0 {
                    (f.what, f.note) = (Cause::Blue, format!("0x{code:X}"));
                } else if f.what == Cause::Cut && !matches!(e.get("PowerButtonTimestamp", 6), "" | "0") {
                    f.note = "bouton".into();
                }
            }
            // « 0x0000010e (0x…, 0x…) »
            _ => {
                if let Some(code) = e.get("param1", 0).split(' ').next().and_then(|c| u32::from_str_radix(c.strip_prefix("0x")?, 16).ok()) {
                    (f.what, f.note) = (Cause::Blue, format!("0x{code:X}"));
                }
            }
        }
    }
    out.into_iter().map(|f| f.1).collect()
}

// ---------------------------------------------------------------- les deux ensemble

/// Réunit les deux sources : le plus récent d'abord, les répétitions d'un jour sur une ligne.
pub fn merge(windows: Vec<Fact>, mut ours: Vec<Fact>, now: i64) -> Vec<Fact> {
    let mut all = windows;
    // Une coupure vue des deux côtés : Windows dit pourquoi, nous disons ce qui tournait.
    ours.retain(|f| {
        if f.what != Cause::Cut {
            return true;
        }
        let same = all.iter_mut().filter(|w| matches!(w.what, Cause::Cut | Cause::Blue)).find(|w| (w.at - f.at).abs() < 600 * SECOND);
        same.map(|w| (w.who, w.path) = (f.who.clone(), f.path.clone())).is_none()
    });
    all.extend(ours);
    all.retain(|f| f.at > days_ago(now, KEPT) && f.at <= now + DAY);
    all.sort_by_key(|f| std::cmp::Reverse(f.at));
    let mut out: Vec<Fact> = Vec::new();
    let mut seen: HashMap<(i64, Cause, String, bool), usize> = HashMap::new();
    for f in all {
        let day = (days_ago(f.at, 0) + DAY / 2) / DAY;
        // Un écran bleu ou une coupure compte à part : l'heure de chacun est utile.
        if matches!(f.what, Cause::Blue | Cause::Cut) {
            out.push(f);
            continue;
        }
        let who = f.who.first().map_or(String::new(), |w| w.0.clone());
        match seen.get(&(day, f.what, who.clone(), f.seconds > 0)) {
            Some(&i) => {
                out[i].count += 1;
                out[i].seconds += f.seconds;
            }
            None => {
                seen.insert((day, f.what, who, f.seconds > 0), out.len());
                out.push(f);
            }
        }
    }
    out
}

/// Tout ce qu'il y a à montrer.
pub fn load() -> Vec<Fact> {
    let ours = read(&std::fs::read_to_string(file()).unwrap_or_default());
    merge(from_windows(), ours, crate::format::now())
}

/// La phrase sous le titre de la page.
pub fn summary(all: &[Fact]) -> String {
    let n = |f: &dyn Fn(Cause) -> bool| all.iter().filter(|x| f(x.what)).map(|x| x.count as usize).sum::<usize>();
    let (cuts, faults, slow) = (n(&|w| matches!(w, Cause::Blue | Cause::Cut)), n(&|w| matches!(w, Cause::Crash | Cause::Hung)), n(&|w| w.slow()));
    let mut parts = Vec::new();
    if cuts > 0 {
        parts.push(plural(cuts, "arrêt brutal du PC", "arrêts brutaux du PC"));
    }
    if faults > 0 {
        parts.push(plural(faults, "programme en erreur", "programmes en erreur"));
    }
    if slow > 0 {
        parts.push(plural(slow, "ralentissement", "ralentissements"));
    }
    match parts.len() {
        0 => "Rien à signaler depuis 30 jours.".into(),
        1 => format!("{} depuis 30 jours.", parts[0]),
        n => format!("{} et {} depuis 30 jours.", parts[..n - 1].join(", "), parts[n - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::now;

    const STOP: &str = r"<Event xmlns='x'><System><Provider Name='EventLog'/><EventID Qualifiers='32768'>6008</EventID><TimeCreated SystemTime='2026-12-24T16:20:43.9793658Z'/></System><EventData><Data>16:43:29</Data><Data></Data><Binary>EA070C000400180010002B001D00BA02EA070C00040018000F002B001D00BA026009</Binary></EventData></Event>";
    const POWER: &str = r"<Event><System><EventID>41</EventID><TimeCreated SystemTime='2026-12-24T16:20:30.1Z'/></System><EventData><Data Name='BugcheckCode'>270</Data><Data Name='PowerButtonTimestamp'>0</Data></EventData></Event>";
    const FAULT: &str = r#"<Event><System><EventID>1000</EventID><TimeCreated SystemTime="2026-12-28T22:43:03Z"/></System><EventData><Data Name="AppName">a&amp;b.exe</Data><Data Name="Vide"/><Data Name="ModuleName">ntdll.dll</Data></EventData></Event>"#;

    fn fact(at: i64, what: Cause, who: &str, seconds: u32) -> Fact {
        Fact { at, what, seconds, count: 1, who: vec![(who.into(), 0.5)], path: None, note: String::new() }
    }

    #[test]
    fn reads_windows_events() {
        // Le 1er janvier 1970, dans le calendrier de Windows.
        assert_eq!(instant("1970-01-01T00:00:00Z"), Some(116_444_736_000_000_000));
        let e = event(FAULT).unwrap();
        assert_eq!((e.id, e.get("AppName", 0), e.get("Vide", 1), e.get("ModuleName", 3)), (1000, "a&b.exe", "", "ntdll.dll"));
        // L'arrêt a eu lieu à 15 h 43 en temps universel, pas au redémarrage.
        let stop = event(STOP).unwrap();
        assert_eq!(stopped(&stop.binary), instant("2026-12-24T15:43:29Z"));
        let all = falls(&[stop, event(POWER).unwrap()]);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].what, all[0].note.as_str(), all[0].at), (Cause::Blue, "0x10E", instant("2026-12-24T15:43:29Z").unwrap()));
        assert!(all[0].detail().contains("carte graphique"));
        assert!(event("<n'importe quoi").is_none() && stopped("EA07").is_none());
    }

    #[test]
    fn keeps_facts_in_a_file() {
        let f = Fact { path: Some(r"C:\demo\jeu.exe".into()), note: "une note".into(), ..fact(133_000_000_000_000_000, Cause::Disk, "Un|jeu=\tbien", 42) };
        let back = read(&f.line());
        assert_eq!(back, [Fact { who: vec![("Un jeu  bien".into(), 0.5)], ..f }]);
        assert!(read("abc\nx\ty\tz\n\n12\tprocesseur").is_empty());
    }

    #[test]
    fn joins_both_sources() {
        let n = days_ago(now(), 0) + 13 * 3600 * SECOND;
        let min = 60 * SECOND;
        let windows = vec![fact(n - 5 * min, Cause::Crash, "Jeu", 0), fact(n - 9 * min, Cause::Crash, "Jeu", 0), Fact { who: vec![], ..fact(n - 60 * min, Cause::Blue, "", 0) }];
        let ours = vec![fact(n - 61 * min, Cause::Cut, "Jeu", 0), fact(n - 2 * min, Cause::Cpu, "Jeu", 20), fact(n - 3 * min, Cause::Cpu, "Jeu", 15), fact(n - 40 * DAY, Cause::Cpu, "Vieux", 9)];
        let all = merge(windows, ours, n);
        let short: Vec<_> = all.iter().map(|f| (f.what, f.count, f.seconds, f.who[0].0.as_str())).collect();
        // Même jour : réunis. L'écran bleu a reçu ce qui tournait ; le trop vieux est parti.
        assert_eq!(short, [(Cause::Cpu, 2, 35, "Jeu"), (Cause::Crash, 2, 0, "Jeu"), (Cause::Blue, 1, 0, "Jeu")]);
        assert_eq!(all[0].title(), "Processeur à fond 2 fois, 35 s en tout");
        assert_eq!(all[1].title(), "Jeu s'est arrêté sur une erreur, 2 fois");
        assert_eq!(summary(&all), "1 arrêt brutal du PC, 2 programmes en erreur et 2 ralentissements depuis 30 jours.");
        assert_eq!(summary(&[]), "Rien à signaler depuis 30 jours.");
    }

    /// Le vrai journal de ce PC : la lecture doit aboutir vite, quel que soit son contenu.
    #[test]
    fn reads_this_computer() {
        let start = std::time::Instant::now();
        let all = from_windows();
        println!("{} notes de Windows en {:.0} ms", all.len(), start.elapsed().as_secs_f64() * 1000.0);
        assert!(all.iter().all(|f| f.at > 0 && !f.title().is_empty() && !f.detail().is_empty()));
    }
}
