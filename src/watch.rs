//! Surveillance : un fil mesure à intervalle régulier, range les processus par programme
//! et garde dix minutes de passé.

use crate::act::Target;
use crate::known;
use crate::probe::{self, Disk, Gpu, Memory, Net, Probe, Raw, Reading};
use crate::services;
use crate::system::{self, version_info};
use crate::wake::Waker;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// Durée du passé gardé, en secondes.
pub const PAST: f64 = 600.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Kind {
    App,
    Back,
    Windows,
}

/// Ce qu'un programme prend. `cpu` et `gpu` sont des parts de tout le PC.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Load {
    pub cpu: f32,
    pub memory: u64,
    pub disk: f64,
    pub gpu: f32,
}

#[derive(Clone, Debug)]
pub struct Proc {
    pub at: Target,
    pub parent: u32,
    pub name: String,
    /// Ce qu'il fait dans son groupe : « Page web », « Audio Windows »…
    pub role: String,
    pub path: Option<Arc<Path>>,
    pub load: Load,
    /// Même chose, lissé sur quelques secondes, pour classer sans sautiller.
    pub calm: Load,
    pub threads: u32,
    pub handles: u32,
    pub suspended: bool,
}

#[derive(Clone, Debug)]
pub struct Group {
    /// Le même d'une mesure à l'autre.
    pub key: Arc<str>,
    pub title: String,
    pub maker: String,
    pub about: &'static str,
    pub kind: Kind,
    pub path: Option<Arc<Path>>,
    pub load: Load,
    pub calm: Load,
    pub members: Vec<Proc>,
    /// Fenêtres ouvertes, et leur titre.
    pub windows: Vec<(isize, String)>,
    /// Une de ses fenêtres ne répond plus.
    pub hung: bool,
    pub vital: bool,
}

impl Group {
    pub fn suspended(&self) -> bool {
        self.members.iter().all(|p| p.suspended)
    }

    pub fn targets(&self) -> Vec<Target> {
        self.members.iter().map(|p| p.at).collect()
    }
}

#[derive(Clone, Default, Debug)]
pub struct Snap {
    pub groups: Vec<Group>,
    pub cpu: f32,
    /// Lissés sur quelques secondes.
    pub calm_cpu: f32,
    pub calm_disk: f32,
    pub cores: Vec<f32>,
    pub mhz: f32,
    pub memory: Memory,
    pub disks: Vec<Disk>,
    pub nets: Vec<Net>,
    pub gpus: Vec<Gpu>,
    pub processes: usize,
    pub threads: u32,
    pub handles: u32,
}

impl Snap {
    pub fn disk(&self) -> f32 {
        self.disks.iter().fold(0.0, |m, d| m.max(d.busy))
    }

    pub fn gpu(&self) -> f32 {
        self.gpus.iter().fold(0.0, |m, g| m.max(g.busy))
    }

    pub fn net(&self) -> (f64, f64) {
        self.nets.iter().fold((0.0, 0.0), |s, n| (s.0 + n.down, s.1 + n.up))
    }
}

/// Les trois plus gros, pour dire plus tard qui a causé un pic.
pub type Top = [(Arc<str>, f32); 3];

/// Un point du passé.
#[derive(Clone, Debug)]
pub struct Point {
    pub time: f64,
    pub cpu: f32,
    pub memory: f32,
    /// Occupation, lecture, écriture.
    pub disks: Vec<(u32, f32, f64, f64)>,
    /// Réception, envoi.
    pub nets: Vec<(u64, f64, f64)>,
    /// Occupation, mémoire.
    pub gpus: Vec<(u64, f32, f32)>,
    pub by_cpu: Top,
    pub by_memory: Top,
    pub by_disk: Top,
    pub by_gpu: Top,
}

pub enum Order {
    /// Secondes entre deux mesures ; 0 : pause.
    Every(f64),
    Now,
    /// Lire la température de la carte graphique.
    Heat(bool),
}

pub struct Watch {
    orders: Sender<Order>,
    inbox: Arc<Mutex<Option<(Snap, Point)>>>,
}

impl Watch {
    pub fn start(wake: &Waker, every: f64, probe: fn() -> Probe) -> Watch {
        let (orders, rx) = channel();
        let inbox: Arc<Mutex<Option<(Snap, Point)>>> = Arc::default();
        let (out, wake) = (inbox.clone(), wake.clone());
        std::thread::spawn(move || {
            let mut eye = Eye::new(probe());
            let mut every = every;
            // La première mesure n'a rien à comparer : la deuxième suit de près.
            let mut wait = 0.35;
            loop {
                let news = eye.look();
                *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(news);
                wake.wake();
                let end = Instant::now() + Duration::from_secs_f64(wait);
                wait = every;
                let mut paused = every <= 0.0;
                loop {
                    let order = if paused { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { rx.recv_timeout(end.saturating_duration_since(Instant::now())) };
                    match order {
                        Ok(Order::Now) | Err(RecvTimeoutError::Timeout) => break,
                        Ok(Order::Heat(on)) => eye.probe.heat = on,
                        Ok(Order::Every(s)) => {
                            let faster = s > 0.0 && (every <= 0.0 || s < every);
                            (every, wait, paused) = (s, s, s <= 0.0);
                            if faster {
                                break;
                            }
                        }
                        // La fenêtre est fermée.
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            }
        });
        Watch { orders, inbox }
    }

    pub fn tell(&self, order: Order) {
        let _ = self.orders.send(order);
    }

    pub fn take(&self) -> Option<(Snap, Point)> {
        self.inbox.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Ce qu'on sait d'un processus depuis sa naissance.
struct Known {
    created: i64,
    cpu: i64,
    io: u64,
    calm: Load,
    path: Option<Arc<Path>>,
    command: String,
}

/// Regard sur le PC : retient les totaux d'une mesure à l'autre.
pub struct Eye {
    pub probe: Probe,
    known: HashMap<u32, Known>,
    devices: Vec<(String, String)>,
    versions: HashMap<Arc<Path>, (String, String)>,
    services: HashMap<u32, Vec<String>>,
    services_at: Option<Instant>,
    windows_dir: PathBuf,
    start: Instant,
    last: Option<Instant>,
    calm: (f32, f32),
}

struct Windows {
    found: Vec<(u32, isize, String, bool)>,
}

/// Fenêtres qu'on voit dans la barre des tâches, avec leur programme.
fn windows() -> Windows {
    unsafe extern "system" fn see(h: HWND, l: LPARAM) -> BOOL {
        let all = unsafe { &mut *(l.0 as *mut Windows) };
        unsafe {
            if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                return true.into();
            }
            let mut hidden = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut hidden).cast(), 4);
            let (mut text, mut class) = ([0u16; 256], [0u16; 64]);
            let n = GetWindowTextW(h, &mut text) as usize;
            let c = GetClassNameW(h, &mut class) as usize;
            let class = String::from_utf16_lossy(&class[..c]);
            if n == 0 || hidden != 0 || class == "Progman" {
                return true.into();
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            // Les applications du Store vivent dans le cadre d'un autre programme.
            if class == "ApplicationFrameWindow" {
                let mut inside = (pid, 0u32);
                let _ = EnumChildWindows(Some(h), Some(other), LPARAM(&raw mut inside as isize));
                pid = inside.1;
                // Un cadre vide : l'application est fermée ou en pause.
                if pid == 0 {
                    return true.into();
                }
            }
            all.found.push((pid, h.0 as isize, String::from_utf16_lossy(&text[..n]), IsHungAppWindow(h).as_bool()));
        }
        true.into()
    }
    unsafe extern "system" fn other(h: HWND, l: LPARAM) -> BOOL {
        let inside = unsafe { &mut *(l.0 as *mut (u32, u32)) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid != inside.0 {
            inside.1 = pid;
        }
        (pid == inside.0).into()
    }
    let mut all = Windows { found: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(see), LPARAM(&raw mut all as isize));
    }
    all
}

/// Ligne de commande, si Windows accepte de la donner.
fn command_line(pid: u32) -> String {
    let mut out = String::new();
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return out };
        let mut buffer = vec![0u64; 1024];
        for _ in 0..2 {
            let mut need = 0;
            // 60 : ProcessCommandLineInformation.
            let s = NtQueryInformationProcess(h, PROCESSINFOCLASS(60), buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32, &mut need);
            if s.is_ok() {
                let u = &*buffer.as_ptr().cast::<UNICODE_STRING>();
                if !u.Buffer.is_null() {
                    out = String::from_utf16_lossy(std::slice::from_raw_parts(u.Buffer.0, u.Length as usize / 2));
                }
                break;
            }
            buffer.resize(need as usize / 8 + 64, 0);
        }
        let _ = CloseHandle(h);
    }
    out
}

/// Le script qu'un programme comme Python fait tourner : « conso.py ».
fn script(command: &str) -> Option<String> {
    let rest = act_rest(command);
    let mut words = rest.split_whitespace().peekable();
    // Java : le nom du .jar ou de la classe principale.
    while let Some(w) = words.next() {
        let w = w.trim_matches('"');
        if w == "-jar" || w == "-m" {
            return words.next().map(|n| leaf(n.trim_matches('"')));
        }
        if !w.starts_with('-') && !w.is_empty() {
            let name = leaf(w);
            if [".py", ".pyw", ".js", ".mjs", ".cjs", ".jar", ".vbs"].iter().any(|e| name.to_lowercase().ends_with(e)) {
                return Some(name);
            }
        }
    }
    None
}

fn act_rest(command: &str) -> String {
    crate::act::split_command(command).1
}

fn leaf(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_owned()
}

/// Rôle d'un processus de navigateur ou d'application bâtie dessus.
fn role(command: &str) -> &'static str {
    let Some(kind) = command.split("--type=").nth(1).map(|t| t.split([' ', '"']).next().unwrap_or("")) else { return "" };
    match kind {
        "renderer" if command.contains("--extension-process") => "Extension",
        "renderer" => "Page",
        "gpu-process" => "Affichage",
        "utility" if command.contains("network") => "Réseau",
        "utility" if command.contains("audio") => "Son",
        "utility" => "Outil interne",
        "crashpad-handler" => "Rapport de plantage",
        _ => "",
    }
}

fn blend(old: Load, new: Load, k: f32) -> Load {
    let m = |a: f64, b: f64| a + (b - a) * k as f64;
    Load { cpu: m(old.cpu as f64, new.cpu as f64) as f32, memory: new.memory, disk: m(old.disk, new.disk), gpu: m(old.gpu as f64, new.gpu as f64) as f32 }
}

fn add(a: &mut Load, b: &Load) {
    a.cpu += b.cpu;
    a.memory += b.memory;
    a.disk += b.disk;
    a.gpu = (a.gpu + b.gpu).min(1.0);
}

impl Eye {
    pub fn new(probe: Probe) -> Eye {
        Eye {
            probe,
            known: HashMap::new(),
            devices: probe::devices(),
            versions: HashMap::new(),
            services: HashMap::new(),
            services_at: None,
            windows_dir: system::windows(),
            start: Instant::now(),
            last: None,
            calm: (0.0, 0.0),
        }
    }

    fn path(&mut self, pid: u32) -> Option<Arc<Path>> {
        let raw = probe::image(pid)?;
        for fresh in [false, true] {
            // Un disque branché depuis : relire la liste.
            if fresh {
                self.devices = probe::devices();
            }
            if let Some((d, letter)) = self.devices.iter().find(|(d, _)| raw.starts_with(d.as_str()) && raw[d.len()..].starts_with('\\')) {
                return Some(Path::new(&format!("{letter}{}", &raw[d.len()..])).into());
            }
        }
        None
    }

    fn version(&mut self, path: &Arc<Path>) -> (String, String) {
        self.versions.entry(path.clone()).or_insert_with(|| version_info(path)).clone()
    }

    pub fn look(&mut self) -> (Snap, Point) {
        let now = Instant::now();
        let seconds = self.last.map_or(0.0, |l| now.duration_since(l).as_secs_f64());
        self.last = Some(now);
        let raw = self.probe.processes();
        let reading = self.probe.read(seconds);
        if self.services_at.is_none_or(|t| t.elapsed().as_secs() >= 15) {
            self.services = services::by_process();
            self.services_at = Some(now);
        }
        let procs = self.procs(&raw, &reading, seconds);
        let groups = self.group(procs, windows());
        self.finish(raw, reading, groups, seconds)
    }

    /// Ce que chaque processus a pris depuis la mesure précédente.
    fn procs(&mut self, raw: &[Raw], reading: &Reading, seconds: f64) -> Vec<Proc> {
        let cores = reading.cores.len().max(1) as f64;
        let k = if seconds > 0.0 { 1.0 - (-seconds / 2.5).exp() as f32 } else { 1.0 };
        let mut out = Vec::with_capacity(raw.len());
        // Le numéro 0 n'est pas un programme : c'est le repos.
        for r in raw.iter().filter(|r| r.pid != 0) {
            let same = self.known.get(&r.pid).is_some_and(|p| p.created == r.created);
            if !same {
                let path = self.path(r.pid);
                self.known.insert(r.pid, Known { created: r.created, cpu: r.cpu, io: r.io, calm: Load::default(), path, command: command_line(r.pid) });
            }
            let Some(p) = self.known.get_mut(&r.pid) else { continue };
            let span = seconds.max(0.001);
            let load = Load {
                cpu: ((r.cpu - p.cpu).max(0) as f64 / (span * cores * 1e7)).min(1.0) as f32,
                memory: r.memory,
                disk: r.io.saturating_sub(p.io) as f64 / span,
                gpu: reading.gpu_of.get(&r.pid).copied().unwrap_or(0.0),
            };
            p.calm = blend(p.calm, load, k);
            (p.cpu, p.io) = (r.cpu, r.io);
            let named = self.services.get(&r.pid).map(|s| s.join(", "));
            out.push(Proc {
                at: Target { pid: r.pid, created: r.created },
                parent: r.parent,
                name: r.name.clone(),
                role: named.unwrap_or_else(|| role(&p.command).to_owned()),
                path: p.path.clone(),
                load,
                calm: p.calm,
                threads: r.threads,
                handles: r.handles,
                suspended: r.suspended,
            });
        }
        let here: HashSet<u32> = raw.iter().map(|r| r.pid).collect();
        self.known.retain(|pid, _| here.contains(pid));
        out
    }

    /// Un processus travaille-t-il pour celui qui l'a lancé ?
    fn serves(&self, child: &Proc, parent: &Proc) -> bool {
        if parent.at.created > child.at.created {
            // Le vrai parent est mort et son numéro a resservi.
            return false;
        }
        let name = known::stem(&child.name);
        let (Some(c), Some(p)) = (&child.path, &parent.path) else { return false };
        let ours = system::below(p, &self.windows_dir);
        // Aides sans intérêt propre : toujours avec celui qui les a lancées.
        if matches!(name.as_str(), "conhost" | "openconsole" | "msedgewebview2" | "crashpad_handler" | "crashpad-handler") {
            return !ours || name != "msedgewebview2";
        }
        !ours && p.parent().is_some_and(|dir| dir.components().count() > 2 && system::below(c, dir))
    }

    fn group(&mut self, procs: Vec<Proc>, seen: Windows) -> Vec<Group> {
        let place: HashMap<u32, usize> = procs.iter().enumerate().map(|(i, p)| (p.at.pid, i)).collect();
        let boss: Vec<Option<usize>> = procs.iter().map(|p| place.get(&p.parent).copied().filter(|&i| self.serves(p, &procs[i]))).collect();
        let root = |mut i: usize| {
            for _ in 0..32 {
                let Some(up) = boss[i] else { break };
                i = up;
            }
            i
        };
        let keys: Vec<(usize, Arc<str>)> = (0..procs.len())
            .map(|i| {
                let r = root(i);
                let p = &procs[r];
                let name = known::stem(&p.name);
                let base = p.path.as_ref().map_or_else(|| name.clone(), |p| p.to_string_lossy().to_lowercase());
                // Deux scripts Python sont deux programmes différents.
                let tail = if known::is_host(&name) { self.known.get(&p.at.pid).and_then(|k| script(&k.command)).unwrap_or_default() } else { String::new() };
                // Les morceaux d'une même partie de Windows (l'antivirus en a quatre) vont ensemble.
                let part = known::about(&name).map(|a| a.0).filter(|t| !t.is_empty() && base.contains(r"\windows"));
                (r, if let Some(part) = part { format!("windows:{part}").into() } else if tail.is_empty() { base.into() } else { format!("{base}|{tail}").into() })
            })
            .collect();
        let mut groups: Vec<Group> = Vec::new();
        let mut at: HashMap<Arc<str>, usize> = HashMap::new();
        let mut group_of: HashMap<u32, usize> = HashMap::new();
        for (i, p) in procs.iter().enumerate() {
            let (r, key) = &keys[i];
            let g = *at.entry(key.clone()).or_insert_with(|| {
                groups.push(self.describe(&procs[*r], key));
                groups.len() - 1
            });
            group_of.insert(p.at.pid, g);
            add(&mut groups[g].load, &p.load);
            add(&mut groups[g].calm, &p.calm);
            // « Sécurité des comptes » contient un processus vital et un autre qui ne l'est pas.
            groups[g].vital |= known::is_vital(&known::stem(&p.name)) && groups[g].kind == Kind::Windows;
            groups[g].members.push(p.clone());
        }
        for (pid, h, title, hung) in seen.found {
            let Some(g) = group_of.get(&pid).map(|&g| &mut groups[g]) else { continue };
            g.hung |= hung;
            g.kind = Kind::App;
            if let Some(m) = g.members.iter_mut().find(|m| m.at.pid == pid && m.role.is_empty()) {
                m.role = title.clone();
            }
            g.windows.push((h, title));
        }
        for g in &mut groups {
            // Celui qui a lancé les autres d'abord, puis les plus gros.
            let first = g.members.iter().map(|m| m.at.created).min().unwrap_or(0);
            g.members.sort_by_key(|m| (m.at.created != first, std::cmp::Reverse(m.load.memory)));
            // Une application du Store sans nom écrit : celui de sa fenêtre.
            if g.title.is_empty() {
                g.title = g.windows.first().map_or_else(|| pretty(&g.members[0].name), |w| w.1.clone());
            }
        }
        groups
    }

    /// Nom, éditeur et genre d'un programme, d'après son premier processus.
    fn describe(&mut self, p: &Proc, key: &Arc<str>) -> Group {
        let stem = known::stem(&p.name);
        let (name, maker) = p.path.clone().map(|path| self.version(&path)).unwrap_or_default();
        let (title, about) = known::about(&stem).unwrap_or(("", ""));
        let script = key.split_once('|').map(|(_, s)| s);
        let ours = p.path.as_ref().is_none_or(|path| system::below(path, &self.windows_dir) && (maker.is_empty() || maker.contains("Microsoft"))) || (maker.contains("Microsoft") && !title.is_empty() && p.path.as_ref().is_some_and(|p| p.to_string_lossy().contains(r"\Windows")));
        let store = p.path.as_ref().is_some_and(|p| p.to_string_lossy().contains("WindowsApps"));
        let title = match script {
            Some(s) => format!("{s} ({title})"),
            None if !title.is_empty() => title.to_owned(),
            // Beaucoup d'applications du Store n'écrivent que le nom de leur moteur.
            None if name.is_empty() || name.chars().count() > 60 || (store && name.contains("Windows")) => if store { String::new() } else { pretty(&p.name) },
            None => tidy(&name),
        };
        Group {
            key: key.clone(),
            title,
            maker,
            about,
            kind: if ours { Kind::Windows } else { Kind::Back },
            path: p.path.clone(),
            load: Load::default(),
            calm: Load::default(),
            members: Vec::new(),
            windows: Vec::new(),
            hung: false,
            vital: ours && known::is_vital(&stem),
        }
    }

    fn finish(&mut self, raw: Vec<Raw>, r: Reading, groups: Vec<Group>, seconds: f64) -> (Snap, Point) {
        let k = 1.0 - (-seconds / 2.5).exp() as f32;
        let disk = r.disks.iter().fold(0.0f32, |m, d| m.max(d.busy));
        self.calm.0 += (r.cpu - self.calm.0) * k;
        self.calm.1 += (disk - self.calm.1) * k;
        let point = Point {
            time: self.start.elapsed().as_secs_f64(),
            cpu: r.cpu,
            memory: r.memory.ratio(),
            disks: r.disks.iter().map(|d| (d.index, d.busy, d.read, d.written)).collect(),
            nets: r.nets.iter().map(|n| (n.id, n.down, n.up)).collect(),
            gpus: r.gpus.iter().map(|g| (g.id, g.busy, g.used as f32 / g.total.max(1) as f32)).collect(),
            by_cpu: top(&groups, |g| g.load.cpu),
            by_memory: top(&groups, |g| g.load.memory as f32),
            by_disk: top(&groups, |g| g.load.disk as f32),
            by_gpu: top(&groups, |g| g.load.gpu),
        };
        let snap = Snap {
            groups,
            cpu: r.cpu,
            calm_cpu: self.calm.0,
            calm_disk: self.calm.1,
            cores: r.cores,
            mhz: r.mhz,
            memory: r.memory,
            disks: r.disks,
            nets: r.nets,
            gpus: r.gpus,
            processes: raw.len().saturating_sub(1),
            threads: raw.iter().filter(|r| r.pid != 0).map(|r| r.threads).sum(),
            handles: raw.iter().map(|r| r.handles).sum(),
        };
        (snap, point)
    }
}

/// Nom écrit par l'éditeur, sans marques ni restes de code.
fn tidy(name: &str) -> String {
    let name = name.replace("&apos;", "'").replace("&amp;", "&");
    let name = ["(R)", "(TM)", "®", "™"].iter().fold(name, |n, m| n.replace(m, ""));
    pretty(name.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches(" Module"))
}

/// « mon_outil.exe » → « mon_outil ».
fn pretty(name: &str) -> String {
    let n = name.len();
    let cut = if n > 4 && name.is_char_boundary(n - 4) && name[n - 4..].eq_ignore_ascii_case(".exe") { n - 4 } else { n };
    name[..cut].to_owned()
}

/// Nom d'un programme qui ne tourne plus : celui de son éditeur, ou celui de son fichier.
pub fn title_of(file: &str, path: Option<&Path>) -> String {
    let name = path.map(|p| version_info(p).0).unwrap_or_default();
    // « Jeu-Win64-Shipping.exe » : la fin ne dit que la façon dont il a été construit.
    let bare = |s: &str| s.trim_end_matches("-Win64-Shipping").trim_end_matches("-Shipping").to_owned();
    // « Microsoft.Media.Player », un nom de paquet du Store.
    let bare = |s: &str| if s.starts_with("Microsoft.") { bare(s)[10..].replace('.', " ") } else { bare(s) };
    if name.is_empty() || name.chars().count() > 60 || name.contains("BootstrapPackagedGame") { bare(&pretty(file)) } else { bare(&tidy(&name)) }
}

fn top(groups: &[Group], f: impl Fn(&Group) -> f32) -> Top {
    let mut best: [(usize, f32); 3] = [(usize::MAX, 0.0); 3];
    for (i, g) in groups.iter().enumerate() {
        let mut one = (i, f(g));
        for b in &mut best {
            if one.1 > b.1 {
                std::mem::swap(b, &mut one);
            }
        }
    }
    best.map(|(i, v)| (groups.get(i).map_or_else(|| "".into(), |g| g.title.as_str().into()), v))
}

/// Le passé, du plus ancien au plus récent.
#[derive(Default)]
pub struct Past {
    pub points: VecDeque<Point>,
}

impl Past {
    pub fn push(&mut self, p: Point) {
        while self.points.front().is_some_and(|f| f.time < p.time - PAST - 5.0) {
            self.points.pop_front();
        }
        self.points.push_back(p);
    }

    pub fn now(&self) -> f64 {
        self.points.back().map_or(0.0, |p| p.time)
    }

    /// Le point le plus proche de cet instant.
    pub fn at(&self, time: f64) -> Option<&Point> {
        let i = self.points.partition_point(|p| p.time < time);
        let near = [i.checked_sub(1), Some(i)].into_iter().flatten().filter_map(|i| self.points.get(i));
        near.min_by(|a, b| (a.time - time).abs().total_cmp(&(b.time - time).abs()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_this_computer() {
        let mut eye = Eye::new(Probe::new());
        eye.look();
        // Du travail, pour qu'il se voie.
        let end = Instant::now() + Duration::from_millis(300);
        let mut x = 0u64;
        while Instant::now() < end {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        let (s, p) = eye.look();
        let me = std::process::id();
        let mine = s.groups.iter().find(|g| g.members.iter().any(|m| m.at.pid == me)).unwrap();
        let share = mine.members.iter().find(|m| m.at.pid == me).unwrap().load.cpu * s.cores.len() as f32;
        assert!(share > 0.5 && share < 4.0, "{share}");
        assert_eq!(s.groups.iter().map(|g| g.members.len()).sum::<usize>(), s.processes);
        assert!(s.groups.iter().all(|g| !g.title.is_empty() && !g.members.is_empty()));
        let hosts = s.groups.iter().find(|g| g.title == "Services de Windows").unwrap();
        assert!(hosts.kind == Kind::Windows && hosts.members.len() > 5);
        assert!(s.groups.iter().any(|g| g.vital && g.title == "Système"));
        assert!(p.by_memory[0].1 >= p.by_memory[1].1 && p.by_memory[1].1 >= p.by_memory[2].1);
    }

    #[test]
    fn names_programs_that_are_gone() {
        assert_eq!(title_of("Jeu-Win64-Shipping.exe", None), "Jeu");
        assert_eq!(title_of("Microsoft.Media.Player.exe", None), "Media Player");
        assert_eq!(title_of("outil.exe", None), "outil");
    }

    #[test]
    fn reads_commands() {
        assert_eq!(script(r#""C:\Py thon\pythonw.exe" -u "D:\a b\conso.py" x"#).as_deref(), Some("conso.py"));
        assert_eq!(script(r"java -Xmx2G -jar C:\jeux\serveur.jar nogui").as_deref(), Some("serveur.jar"));
        assert_eq!(script("node --version"), None);
        assert_eq!(role("chrome.exe --type=renderer --extension-process"), "Extension");
        assert_eq!(role("chrome.exe --type=gpu-process"), "Affichage");
        assert_eq!(role("chrome.exe"), "");
        assert_eq!(tidy("Hôte d&apos;échange  Intel(R) Module"), "Hôte d'échange Intel");
        assert_eq!((pretty("Mon Outil.EXE").as_str(), pretty("é.x").as_str()), ("Mon Outil", "é.x"));
    }

    #[test]
    fn remembers_ten_minutes() {
        let mut past = Past::default();
        let point = |t: f64| Point { time: t, cpu: t as f32, memory: 0.0, disks: vec![], nets: vec![], gpus: vec![], by_cpu: top(&[], |_| 0.0), by_memory: top(&[], |_| 0.0), by_disk: top(&[], |_| 0.0), by_gpu: top(&[], |_| 0.0) };
        for i in 0..900 {
            past.push(point(i as f64));
        }
        assert!((600..=610).contains(&past.points.len()));
        assert_eq!(past.at(500.4).unwrap().time, 500.0);
        assert_eq!((past.at(-5.0).unwrap().time, past.at(1e9).unwrap().time), (past.points[0].time, 899.0));
    }
}
