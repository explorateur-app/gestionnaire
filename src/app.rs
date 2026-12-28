//! État de l'application et travail en arrière-plan. Ne connaît pas la fenêtre.

use crate::act::{self, Deed, Fail, Target};
use crate::after::{self, Subject, THENS, Vigil, WHENS, When, Wish};
use crate::base::Bases;
use crate::gfx::{Gfx, Rect};
use crate::integration::Spot;
use crate::journal::{self, Fact};
use crate::paint::TOP;
use crate::probe::Probe;
use crate::recorder::{self, Recorder};
use crate::replace::{self, Place};
use crate::services::{self, Service, State};
use crate::settings::{SORTS, SPEEDS, Settings, Sort, VIEWS, View};
use crate::shell::{self, Icons};
use crate::startup::{self, Entry, Source};
use crate::theme::{self, ACCENTS, Mode, Theme};
use crate::ui::{Act, Ui};
use crate::wake::Waker;
use crate::watch::{Group, Kind, Load, Order, Past, Point, Proc, Snap, Watch};
use crate::window::{Ask, Screen};
use crate::{admin, format, system};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(usize)]
pub enum Tab {
    Programs,
    Performance,
    Journal,
    Startup,
    Services,
    Settings,
}

pub const TABS: [(Tab, &str, char); 6] = [
    (Tab::Programs, "Programmes", '\u{ECAA}'),
    (Tab::Performance, "Performances", '\u{E9D9}'),
    (Tab::Journal, "Boîte noire", '\u{E81C}'),
    (Tab::Startup, "Démarrage", '\u{E7E8}'),
    (Tab::Services, "Services", '\u{E9F5}'),
    (Tab::Settings, "Réglages", '\u{E713}'),
];

/// Taille de départ et taille minimale, en unités logiques.
pub const SIZE: (f32, f32) = (1080.0, 720.0);
pub const LEAST: (f32, f32) = (900.0, 600.0);

/// Durées montrées par les courbes, en secondes.
pub const SPANS: [(&str, f64); 3] = [("1 minute", 60.0), ("5 minutes", 300.0), ("10 minutes", 600.0)];

/// Ce que la page Performances montre.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Res {
    Cpu,
    Memory,
    Disk(u32),
    Net(u64),
    Gpu(u64),
}

/// Ce que montre une ligne, par sa place dans la dernière mesure.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Kind(Kind, usize),
    Group(usize),
    Proc(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Line {
    pub id: usize,
    pub what: What,
}

/// Commandes du menu d'un programme.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    Show,
    Close,
    End,
    Do(Deed),
    After,
    Restart,
    Reveal,
    CopyPath,
    CopyPid,
    Search,
    Line,
}

pub struct Item {
    pub cmd: Cmd,
    pub label: &'static str,
    pub glyph: char,
    pub on: bool,
}

pub struct Menu {
    pub at: (f32, f32),
    pub items: Vec<Item>,
}

/// Ce qu'un « oui » déclenche.
#[derive(Clone, PartialEq, Debug)]
pub enum Then {
    End(String, Vec<Target>),
    Service(String, &'static str),
    /// Fermer la fenêtre alors qu'elle attend la fin d'un programme.
    Leave,
}

pub enum Sheet {
    Confirm { title: String, detail: String, no: &'static str, yes: &'static str, then: Then },
    /// « Nouvelle tâche ».
    Run { text: String, admin: bool, error: String, busy: bool },
    /// « Quand c'est fini… »
    After(Wish),
    /// Le PC va s'endormir ou s'éteindre.
    Count { title: String, then: after::Then, until: f64 },
    /// C'est fini : ce qu'on attendait, et quand.
    Over { title: String, text: String },
}

pub struct Toast {
    pub text: String,
    pub bad: bool,
    pub until: f64,
}

enum Msg {
    Startup(Vec<Entry>),
    Switched(Source, String, bool, Result<bool, String>),
    Services(Vec<Service>),
    /// Texte en cas de réussite, et résultat (`false` : l'utilisateur a refusé).
    Done(String, Result<bool, String>),
    Ran(Result<(), String>),
    Replaced(Result<bool, String>),
    Renewed(Result<bool, String>),
    Released,
    Facts(Vec<Fact>),
    Guarded(Result<(), String>),
}

pub struct App {
    pub ui: Ui,
    pub s: Settings,
    pub size: (f32, f32),
    pub maximized: bool,
    pub window: HWND,
    pub tab: Tab,
    pub icons: Icons,
    pub bases: Arc<Bases>,
    pub watch: Option<Watch>,
    pub snap: Option<Snap>,
    pub past: Past,

    pub lines: Vec<Line>,
    /// Programmes dépliés.
    pub open: HashSet<usize>,
    pub pick: Option<usize>,
    pub query: String,
    /// La liste, à l'écran : tant que la souris y bouge, l'ordre ne change pas.
    pub body: Rect,
    moved: f64,
    clicked: (usize, f64),

    pub res: Res,
    pub span: usize,

    /// Boîte noire : ce qui s'est passé, et ce qu'on en montre (tout, ralentissements, erreurs).
    pub facts: Option<Vec<Fact>>,
    pub facet: u8,
    facts_at: f64,
    /// Le veilleur se lance avec Windows.
    pub guard: bool,
    recorder: Option<Recorder>,
    /// Le programme dont on attend la fin.
    pub vigil: Option<Vigil>,
    /// Heure où retirer l'icône de notification.
    bell: Option<f64>,

    pub startup: Option<Vec<Entry>>,
    /// Bascules envoyées, pas encore confirmées.
    pub switching: Vec<String>,
    pub services: Option<Vec<Service>>,
    pub service: Option<String>,
    /// Un ordre est en route : une chose à la fois.
    pub busy: bool,

    pub replaced: bool,
    /// Il s'ouvre à la place de celui de Windows, mais dans une version dépassée.
    pub old: bool,
    pub other: Option<String>,
    pub admin: bool,
    /// Modèle du processeur.
    pub processor: String,

    pub menu: Option<Menu>,
    pub sheet: Option<Sheet>,
    pub scroll: [f32; TABS.len()],
    /// Hauteur visible et hauteur du contenu, connues après le dessin.
    pub extent: (f32, f32),
    grab: Option<f32>,
    pub toast: Option<Toast>,
    pub asks: Vec<Ask>,
    pub active: bool,
    small: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    wake: Waker,
    pub started: Instant,
}

/// Boutons, par page.
pub const MAIN: u8 = 1;
pub const MORE: u8 = 2;
pub const RUN: u8 = 3;
pub const YES: u8 = 4;
pub const NO: u8 = 5;
pub const AS_ADMIN: u8 = 6;
pub const REPLACE: u8 = 7;
pub const STAY: u8 = 8;
pub const ORIGINAL: u8 = 9;
pub const RAISE: u8 = 10;
pub const SITE: u8 = 11;
pub const AGAIN: u8 = 12;
pub const CLEAR: u8 = 13;
pub const CANCEL: u8 = 14;
pub const GUARD: u8 = 15;
pub const WIPE: u8 = 16;
pub const RENEW: u8 = 17;

fn number(x: impl Hash) -> usize {
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    h.finish() as usize
}

pub fn id_of(g: &Group) -> usize {
    number(&g.key)
}

pub fn id_of_proc(p: &Proc) -> usize {
    number(p.at)
}

impl App {
    pub fn new(s: Settings, wake: Waker, still: bool) -> App {
        let (tx, rx) = channel();
        let mut ui = Ui::new(Theme::new(true, ACCENTS[3].1));
        ui.still = still;
        let mut app = App {
            ui,
            s,
            size: SIZE,
            maximized: false,
            window: HWND::default(),
            tab: Tab::Programs,
            icons: Icons::new(&wake),
            bases: Arc::new(Bases::here()),
            watch: None,
            snap: None,
            past: Past::default(),
            lines: Vec::new(),
            open: HashSet::new(),
            pick: None,
            query: String::new(),
            body: Rect::default(),
            moved: -100.0,
            clicked: (0, -10.0),
            res: Res::Cpu,
            span: 0,
            facts: None,
            facet: 0,
            facts_at: 0.0,
            guard: false,
            recorder: None,
            vigil: None,
            bell: None,
            startup: None,
            switching: Vec::new(),
            services: None,
            service: None,
            busy: false,
            replaced: false,
            old: false,
            other: None,
            admin: system::is_admin(),
            processor: crate::probe::processor(),
            menu: None,
            sheet: None,
            scroll: [0.0; TABS.len()],
            extent: (0.0, 0.0),
            grab: None,
            toast: None,
            asks: Vec::new(),
            active: true,
            small: false,
            tx,
            rx,
            wake,
            started: Instant::now(),
        };
        app.guard = recorder::is_wanted(&app.bases);
        app.restyle();
        app.read_place();
        if app.old {
            app.toast("Nouvelle version installée : va dans Réglages, « Mettre à jour ».", true);
        }
        app
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn restyle(&mut self) {
        let dark = match self.s.mode {
            Mode::Auto => theme::system_is_dark(),
            Mode::Dark => true,
            Mode::Light => false,
        };
        let accent = match ACCENTS[self.s.accent].1 {
            0 => theme::system_accent(),
            c => c,
        };
        self.ui.t = Theme::new(dark, accent);
        self.asks.push(Ask::Theme);
        self.redraw();
    }

    pub fn redraw(&mut self) {
        self.ui.touch(Rect::new(0.0, 0.0, self.size.0, self.size.1));
    }

    fn read_place(&mut self) {
        let p = Place::here();
        (self.replaced, self.other, self.old) = (p.is_on(), p.other(), p.is_old(&Spot::here().exe()));
    }

    fn work(&self, f: impl FnOnce(&Bases) -> Msg + Send + 'static) {
        let (tx, wake, bases) = (self.tx.clone(), self.wake.clone(), self.bases.clone());
        std::thread::spawn(move || {
            shell::start_com();
            let _ = tx.send(f(&bases));
            wake.wake();
        });
    }

    fn tell(&self, order: Order) {
        if let Some(w) = &self.watch {
            w.tell(order);
        }
    }

    /// Rythme des mesures : ralenti quand personne ne regarde.
    fn pace(&self) {
        let s = SPEEDS[self.s.speed].1;
        self.tell(Order::Every(match s {
            // En pause, il faut quand même voir finir ce qu'on attend.
            0.0 if self.vigil.is_some() => 5.0,
            s if self.small && s > 0.0 => s.max(5.0),
            s => s,
        }));
    }

    // ------------------------------------------------ mesures

    pub fn measured(&mut self, snap: Snap, point: Point) {
        // La première mesure n'a rien à comparer : elle ne compte pas dans les courbes.
        if !snap.cores.is_empty() {
            self.past.push(point);
            self.record(&snap);
        }
        let now = self.now();
        let over = !snap.groups.is_empty() && self.vigil.as_mut().is_some_and(|v| v.look(&snap, now));
        self.snap = Some(snap);
        self.arrange();
        if over {
            self.over();
        }
        if self.tab == Tab::Journal && !self.small && now - self.facts_at > 30.0 {
            self.load_facts();
        }
        if !self.small {
            self.redraw();
        }
    }

    /// Note les ralentissements, sauf si le veilleur s'en charge déjà.
    fn record(&mut self, snap: &Snap) {
        // Sans fenêtre, c'est un essai avec un PC inventé.
        if self.window.is_invalid() {
            return;
        }
        if recorder::is_awake() {
            self.recorder = None;
        } else if self.recorder.get_or_insert_with(Recorder::start).record(snap) && self.tab == Tab::Journal {
            self.load_facts();
        }
    }

    fn frozen(&self) -> bool {
        let (x, y) = self.ui.mouse;
        self.menu.is_some() || (self.tab == Tab::Programs && self.body.has(x, y) && self.now() - self.moved < 8.0)
    }

    /// Range les programmes en lignes, selon la vue, le tri et la recherche.
    pub fn arrange(&mut self) {
        let Some(snap) = &self.snap else { return };
        let before: HashMap<usize, usize> = if self.frozen() { self.lines.iter().enumerate().map(|(i, l)| (l.id, i)).collect() } else { HashMap::new() };
        let query = self.query.trim().to_lowercase();
        let (sort, up) = (self.s.sort, self.s.up);
        // Une ligne déjà là garde sa place ; une nouvelle va à la fin.
        let order = |a: (usize, &str, &Load), b: (usize, &str, &Load)| {
            let kept = |id| before.get(id).copied().unwrap_or(usize::MAX);
            let held = if before.is_empty() { Ordering::Equal } else { kept(&a.0).cmp(&kept(&b.0)) };
            held.then_with(|| compare(sort, up, (a.1, a.2), (b.1, b.2)))
        };
        let mut lines = Vec::new();
        if self.s.view == View::Flat {
            let mut all: Vec<(usize, usize, usize)> = Vec::new();
            for (gi, g) in snap.groups.iter().enumerate() {
                let whole = found(&query, &g.title);
                all.extend(g.members.iter().enumerate().filter(|(_, p)| whole || finds(&query, p)).map(|(pi, p)| (id_of_proc(p), gi, pi)));
            }
            let p = |x: &(usize, usize, usize)| &snap.groups[x.1].members[x.2];
            all.sort_by(|a, b| order((a.0, &p(a).name, &p(a).calm), (b.0, &p(b).name, &p(b).calm)));
            lines.extend(all.into_iter().map(|(id, g, p)| Line { id, what: What::Proc(g, p) }));
        } else {
            let mut all: Vec<(usize, usize)> = snap.groups.iter().enumerate().filter(|(_, g)| found(&query, &g.title) || g.members.iter().any(|p| finds(&query, p))).map(|(i, g)| (id_of(g), i)).collect();
            let g = |x: &(usize, usize)| &snap.groups[x.1];
            all.sort_by(|a, b| {
                let kinds = if self.s.view == View::Kinds { g(a).kind.cmp(&g(b).kind) } else { Ordering::Equal };
                kinds.then_with(|| order((a.0, &g(a).title, &g(a).calm), (b.0, &g(b).title, &g(b).calm)))
            });
            let mut kind = None;
            for x in &all {
                if self.s.view == View::Kinds && kind != Some(g(x).kind) {
                    kind = Some(g(x).kind);
                    let n = all.iter().filter(|y| g(y).kind == g(x).kind).count();
                    lines.push(Line { id: number(g(x).kind), what: What::Kind(g(x).kind, n) });
                }
                lines.push(Line { id: x.0, what: What::Group(x.1) });
                if self.open.contains(&x.0) && g(x).members.len() > 1 {
                    let mut inside: Vec<(usize, usize)> = g(x).members.iter().enumerate().map(|(i, p)| (id_of_proc(p), i)).collect();
                    if !before.is_empty() {
                        inside.sort_by_key(|(id, _)| before.get(id).copied().unwrap_or(usize::MAX));
                    }
                    lines.extend(inside.into_iter().map(|(id, i)| Line { id, what: What::Proc(x.1, i) }));
                }
            }
        }
        self.lines = lines;
        // Ce qui a disparu ne reste pas choisi.
        if self.pick.is_some_and(|id| !self.exists(id)) {
            self.pick = None;
        }
    }

    fn exists(&self, id: usize) -> bool {
        self.snap.iter().flat_map(|s| &s.groups).any(|g| id_of(g) == id || g.members.iter().any(|p| id_of_proc(p) == id))
    }

    /// Le programme, ou le processus précis, que désigne ce numéro.
    pub fn seek(&self, id: usize) -> Option<(&Group, Option<&Proc>)> {
        let groups = &self.snap.as_ref()?.groups;
        groups.iter().find(|g| id_of(g) == id).map(|g| (g, None)).or_else(|| groups.iter().find_map(|g| Some((g, Some(g.members.iter().find(|p| id_of_proc(p) == id)?)))))
    }

    pub fn picked(&self) -> Option<(&Group, Option<&Proc>)> {
        self.seek(self.pick?)
    }

    /// Une phrase sur ce qui ralentit le PC, et si c'est inquiétant.
    pub fn verdict(&self) -> (String, bool) {
        let Some(s) = &self.snap else { return ("Première mesure…".into(), false) };
        let most = |f: &dyn Fn(&Group) -> f64| s.groups.iter().max_by(|a, b| f(a).total_cmp(&f(b)));
        let percent = |v: f32| format!("{:.0} %", v * 100.0);
        if let Some(g) = s.groups.iter().find(|g| g.hung) {
            return (format!("{} ne répond plus. Attends un peu, ou arrête-le.", g.title), true);
        }
        let memory = most(&|g| if g.vital { 0.0 } else { g.load.memory as f64 });
        if s.memory.ratio() > 0.9
            && let Some(g) = memory
        {
            return (format!("La mémoire est presque pleine. {} en prend le plus : {}.", g.title, format::size(g.load.memory)), true);
        }
        let cpu = most(&|g| g.calm.cpu as f64);
        if let Some(g) = cpu.filter(|g| s.calm_cpu > 0.85 && g.calm.cpu > 0.1) {
            return (format!("Le processeur est à fond. {} en prend {}.", g.title, percent(g.calm.cpu)), true);
        }
        if s.calm_disk > 0.85
            && let Some(d) = s.disks.iter().max_by(|a, b| a.busy.total_cmp(&b.busy))
        {
            let who = most(&|g| g.calm.disk).filter(|g| g.calm.disk > 1e6).map_or(String::new(), |g| format!(" {} lit et écrit le plus.", g.title));
            return (format!("Le disque {} travaille sans arrêt.{who}", d.letters), true);
        }
        if let Some(g) = cpu.filter(|g| g.calm.cpu > 0.2) {
            return (format!("{} fait travailler le processeur ({}). Rien d'alarmant.", g.title, percent(g.calm.cpu)), false);
        }
        ("Rien ne ralentit ce PC en ce moment.".into(), false)
    }

    // ------------------------------------------------ pages

    fn load_startup(&mut self) {
        let all: Vec<system::Process> = self.snap.iter().flat_map(|s| &s.groups).flat_map(|g| &g.members).filter_map(|p| Some(system::Process { path: p.path.as_ref()?.to_path_buf(), memory: p.load.memory })).collect();
        self.work(move |bases| Msg::Startup(startup::list(bases, &all)));
    }

    pub fn load_facts(&mut self) {
        self.facts_at = self.now();
        self.work(|_| Msg::Facts(journal::load()));
    }

    /// Ce que la boîte noire montre, selon le filtre.
    pub fn shown_facts(&self) -> Vec<&Fact> {
        self.facts.iter().flatten().filter(|f| self.facet == 0 || f.what.slow() == (self.facet == 1)).collect()
    }

    fn load_services(&mut self) {
        self.work(|_| Msg::Services(services::list()));
    }

    /// Services à montrer, selon le filtre et la recherche.
    pub fn shown_services(&self) -> Vec<&Service> {
        let q = self.query.trim().to_lowercase();
        self.services.iter().flatten().filter(|s| (!self.s.others || !s.windows) && (found(&q, &s.title) || found(&q, &s.name) || (q.len() > 1 && s.pid.to_string() == q))).collect()
    }

    pub fn picked_service(&self) -> Option<&Service> {
        let name = self.service.as_ref()?;
        self.services.iter().flatten().find(|s| s.name == *name)
    }

    pub fn go(&mut self, tab: Tab) {
        if tab != self.tab {
            self.query.clear();
            self.arrange();
        }
        self.tab = tab;
        self.menu = None;
        self.ui.forget("défilement");
        self.reload();
        self.watch_heat();
        self.redraw();
    }

    fn reload(&mut self) {
        match self.tab {
            Tab::Journal => {
                self.guard = recorder::is_wanted(&self.bases);
                self.load_facts();
            }
            Tab::Startup => self.load_startup(),
            Tab::Services => self.load_services(),
            Tab::Settings => self.read_place(),
            _ => {}
        }
    }

    /// La température réveille la carte graphique : lue seulement si on la regarde.
    fn watch_heat(&self) {
        self.tell(Order::Heat(self.tab == Tab::Performance && matches!(self.res, Res::Gpu(_)) && !self.small));
    }

    pub fn show(&mut self, res: Res) {
        self.res = res;
        self.scroll[Tab::Performance as usize] = 0.0;
        if self.tab == Tab::Performance { self.watch_heat() } else { self.go(Tab::Performance) }
    }

    // ------------------------------------------------ actions sur un programme

    /// Arrête un programme, ou demande d'abord si Windows en a besoin.
    fn end(&mut self, id: usize) {
        let Some((g, one)) = self.seek(id) else { return };
        let targets = one.map_or_else(|| g.targets(), |p| vec![p.at]);
        let title = one.filter(|_| g.members.len() > 1).map_or_else(|| g.title.clone(), |p| if p.role.is_empty() { p.name.clone() } else { format!("{} : {}", g.title, p.role) });
        if targets.iter().any(|t| t.pid == std::process::id()) {
            return self.asks.push(Ask::Close);
        }
        let vital = one.map_or(g.vital, |p| g.vital && crate::known::is_vital(&crate::known::stem(&p.name)));
        if vital {
            return self.toast(&format!("Windows s'arrêterait sans « {title} » : je n'y touche pas."), true);
        }
        if g.kind != Kind::Windows {
            return self.act(targets, Deed::End, format!("{title} est arrêté."));
        }
        let detail = match g.about {
            "" => "Il fait partie de Windows. Une fonction peut manquer jusqu'au prochain démarrage du PC.".to_owned(),
            a => format!("{a} Une fonction peut manquer jusqu'au prochain démarrage du PC."),
        };
        self.sheet = Some(Sheet::Confirm { title: format!("Arrêter « {title} » ?"), detail, no: "Laisser tranquille", yes: "Arrêter quand même", then: Then::End(title, targets) });
    }

    // ------------------------------------------------ quand c'est fini

    /// Commence à attendre ce programme, à la place du précédent.
    pub fn wait_for(&mut self, wish: Wish) {
        let text = match wish.then {
            after::Then::Tell => format!("Je te préviens quand {} a fini. Tu peux réduire la fenêtre.", wish.title),
            _ => format!("J'attends que {} ait fini. Tu peux réduire la fenêtre.", wish.title),
        };
        self.vigil = Some(Vigil::new(wish, self.now()));
        after::stay_awake(true);
        self.pace();
        self.toast(&text, false);
    }

    fn give_up(&mut self) {
        self.vigil = None;
        after::stay_awake(false);
        self.pace();
    }

    /// Le programme attendu a fini : prévenir, ou commencer le compte à rebours.
    fn over(&mut self) {
        let Some(v) = self.vigil.take() else { return };
        self.pace();
        let took = journal::span((self.now() - v.from) as u32);
        let (title, then) = (v.wish.title, v.wish.then);
        let text = format!("Fini à {}, après {took} d'attente.", format::hour(format::now()));
        let head = format!("{title} a fini");
        if then == after::Then::Tell {
            after::stay_awake(false);
            self.ring(&head, &text);
            // Une question ouverte garde sa place.
            if self.sheet.is_none() { self.sheet = Some(Sheet::Over { title: head, text }) } else { self.toast(&format!("{head}. {text}"), false) }
        } else {
            let what = if then == after::Then::Off { "s'éteint" } else { "se met en veille" };
            self.ring(&head, &format!("Le PC {what} dans {:.0} secondes. Ouvre Gestionnaire pour annuler.", after::COUNT));
            self.menu = None;
            self.sheet = Some(Sheet::Count { title, then, until: self.now() + after::COUNT });
            self.asks.push(Ask::Raise);
        }
        self.redraw();
    }

    fn ring(&mut self, title: &str, text: &str) {
        shell::notify(self.window, title, text);
        self.bell = Some(self.now() + 25.0);
    }

    /// Fin du compte à rebours : le PC s'endort ou s'éteint.
    fn power(&mut self, then: after::Then) {
        self.sheet = None;
        after::stay_awake(false);
        self.asks.push(Ask::Top(self.s.top));
        self.save();
        if let Err(e) = after::power(then) {
            self.toast(&format!("Windows a refusé : {e}"), true);
        }
    }

    /// Agit sur des processus ; si Windows refuse, redemande en administrateur.
    fn act(&mut self, targets: Vec<Target>, deed: Deed, done: String) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.work(move |_| {
            let mut refused = Vec::new();
            let mut fault = None;
            for t in targets {
                match act::act(t, deed) {
                    // Souvent parti avec le premier.
                    Ok(()) | Err(Fail::Gone) => {}
                    Err(Fail::Denied) => refused.push(t),
                    Err(e) => fault = Some(admin::explain(e)),
                }
            }
            let r = match fault {
                Some(e) => Err(e),
                None if refused.is_empty() => Ok(true),
                None => admin::act(&refused, deed),
            };
            Msg::Done(done, r)
        });
    }

    /// Commandes possibles sur ce programme.
    fn commands(&self, id: usize) -> Vec<Item> {
        let Some((g, one)) = self.seek(id) else { return Vec::new() };
        let item = |cmd, label, glyph| Item { cmd, label, glyph, on: false };
        let mut out = Vec::new();
        if one.is_none() && !g.windows.is_empty() {
            out.push(item(Cmd::Show, "Aller à la fenêtre", '\u{E8A7}'));
            out.push(item(Cmd::Close, "Fermer normalement", '\u{E8BB}'));
        }
        out.push(item(Cmd::End, "Fin de tâche", '\u{E71A}'));
        if g.members.iter().any(|p| p.name.eq_ignore_ascii_case("explorer.exe")) && g.kind != Kind::Back {
            out.push(item(Cmd::Restart, "Redémarrer le Bureau", '\u{E72C}'));
        }
        if !g.vital {
            if g.members.iter().all(|p| p.at.pid != std::process::id()) {
                out.push(item(Cmd::After, "Quand c'est fini…", '\u{E916}'));
            }
            out.push(item(Cmd::Line, "", ' '));
            let paused = one.map_or_else(|| g.suspended(), |p| p.suspended);
            out.push(if paused { item(Cmd::Do(Deed::Resume), "Reprendre", '\u{E768}') } else { item(Cmd::Do(Deed::Suspend), "Mettre en pause", '\u{E769}') });
            let now = one.or(g.members.first()).and_then(|p| act::priority(p.at));
            for (deed, label, glyph) in [(Deed::High, "Priorité haute", '\u{E74A}'), (Deed::Normal, "Priorité normale", '\u{E738}'), (Deed::Low, "Priorité basse, mode éco", '\u{EC0A}')] {
                out.push(Item { on: now == Some(deed), ..item(Cmd::Do(deed), label, glyph) });
            }
        }
        out.push(item(Cmd::Line, "", ' '));
        if one.map_or(&g.path, |p| &p.path).is_some() {
            out.push(item(Cmd::Reveal, "Ouvrir l'emplacement", '\u{E838}'));
            out.push(item(Cmd::CopyPath, "Copier le chemin", '\u{E8C8}'));
        }
        if one.is_some() || g.members.len() == 1 {
            out.push(item(Cmd::CopyPid, "Copier le numéro (PID)", '\u{E8EF}'));
        }
        out.push(item(Cmd::Search, "Chercher sur internet", '\u{E721}'));
        out
    }

    fn open_menu(&mut self, id: usize, at: (f32, f32)) {
        self.pick = Some(id);
        let items = self.commands(id);
        self.menu = (!items.is_empty()).then_some(Menu { at, items });
        self.redraw();
    }

    fn command(&mut self, cmd: Cmd) {
        let Some(id) = self.pick else { return };
        let Some((g, one)) = self.seek(id) else { return };
        let title = g.title.clone();
        let path = one.map_or(&g.path, |p| &p.path).clone();
        let targets = one.map_or_else(|| g.targets(), |p| vec![p.at]);
        match cmd {
            Cmd::Show => {
                let h = g.windows[0].0;
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::*;
                    let h = HWND(h as *mut _);
                    if IsIconic(h).as_bool() {
                        // Sans attendre : un programme bloqué ne doit pas bloquer celui-ci.
                        let _ = ShowWindowAsync(h, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(h);
                }
            }
            Cmd::Close => {
                act::close(&g.windows.iter().map(|w| w.0).collect::<Vec<_>>());
                self.toast(&format!("Demandé à {title}. Il peut te proposer d'enregistrer."), false);
                self.tell(Order::Now);
            }
            Cmd::End => self.end(id),
            Cmd::Do(deed) => {
                let text = match deed {
                    Deed::Suspend => format!("{title} est en pause : il garde sa mémoire mais ne fait plus rien."),
                    Deed::Resume => format!("{title} repart."),
                    Deed::High => format!("{title} passe avant les autres."),
                    Deed::Low => format!("{title} laisse passer les autres et consomme moins."),
                    _ => format!("{title} a la priorité normale."),
                };
                self.act(targets, deed, text);
            }
            Cmd::After => {
                let subject = one.map_or_else(|| Subject::Whole(g.key.clone()), |p| Subject::One(p.at));
                let title = one.filter(|p| g.members.len() > 1 && !p.role.is_empty()).map_or(title, |p| p.role.clone());
                self.sheet = Some(Sheet::After(Wish { subject, title, path, when: When::Closed, then: after::Then::Tell }));
            }
            Cmd::Restart => {
                let desk: Vec<Target> = g.members.iter().filter(|p| p.name.eq_ignore_ascii_case("explorer.exe")).map(|p| p.at).collect();
                self.busy = true;
                self.work(move |_| {
                    let mut probe = crate::probe::Probe::quick();
                    let back = std::cell::RefCell::new(&mut probe);
                    let r = act::restart_explorer(&desk, || back.borrow_mut().processes().iter().any(|p| p.name.eq_ignore_ascii_case("explorer.exe")));
                    Msg::Done("Le Bureau est reparti.".into(), r.map(|()| true).map_err(admin::explain))
                });
            }
            Cmd::Reveal => {
                if let Some(p) = path {
                    shell::reveal(&p);
                }
            }
            Cmd::CopyPath => {
                if let Some(p) = path {
                    self.copy(&p.display().to_string(), "Chemin copié.");
                }
            }
            Cmd::CopyPid => self.copy(&targets[0].pid.to_string(), "Numéro copié."),
            Cmd::Search => {
                let name = one.map_or(&g.members[0].name, |p| &p.name);
                self.browse(format!("https://www.google.com/search?q={}", encode(&format!("{name} processus"))));
            }
            Cmd::Line => {}
        }
    }

    fn copy(&mut self, text: &str, done: &str) {
        match shell::copy_text(self.window, text) {
            Ok(()) => self.toast(done, false),
            Err(e) => self.toast(&e, true),
        }
    }

    fn browse(&mut self, url: String) {
        self.work(move |_| Msg::Done(String::new(), act::launch(&url, false).map(|()| true)));
    }

    fn switch(&mut self, row: usize) {
        let Some(e) = self.startup.as_ref().and_then(|all| all.get(row)) else { return };
        if e.keep || self.switching.contains(&e.id) {
            return;
        }
        let (source, id, on) = (e.source, e.id.clone(), !e.on);
        self.switching.push(id.clone());
        self.work(move |bases| {
            let done = if source.admin() && bases.trial.is_none() { admin::startup(source, &id, on) } else { startup::set(bases, source, &id, on).map(|()| true).map_err(|e| e.to_string()) };
            Msg::Switched(source, id, on, done)
        });
    }

    /// Lance, arrête ou relance le service choisi.
    fn control(&mut self, name: String, order: &'static str) {
        if self.busy || self.bases.trial.is_some() {
            return;
        }
        self.busy = true;
        self.work(move |_| {
            let text = match order {
                "arreter" => "Le service est arrêté.",
                "lancer" => "Le service tourne.",
                _ => "Le service est reparti.",
            };
            Msg::Done(text.into(), admin::service(&name, order))
        });
    }

    fn ask_service(&mut self, order: &'static str) {
        let Some(s) = self.picked_service() else { return };
        let (name, title) = (s.name.clone(), s.title.clone());
        if s.windows && order != "lancer" {
            let detail = "Il fait partie de Windows. D'autres fonctions peuvent en dépendre ; tout revient au prochain démarrage du PC.".into();
            let yes = if order == "arreter" { "Arrêter quand même" } else { "Relancer" };
            self.sheet = Some(Sheet::Confirm { title: format!("{} « {title} » ?", if order == "arreter" { "Arrêter" } else { "Relancer" }), detail, no: "Laisser tranquille", yes, then: Then::Service(name, order) });
        } else {
            self.control(name, order);
        }
    }

    fn run(&mut self) {
        let Some(Sheet::Run { text, admin, error, busy }) = &mut self.sheet else { return };
        if text.trim().is_empty() || *busy {
            return;
        }
        (*busy, *error) = (true, String::new());
        let (text, admin) = (text.clone(), *admin);
        self.work(move |_| Msg::Ran(act::launch(&text, admin)));
    }

    pub fn toast(&mut self, text: &str, bad: bool) {
        self.toast = Some(Toast { text: text.into(), bad, until: self.now() + if bad { 7.0 } else { 4.5 } });
        self.redraw();
    }

    // ------------------------------------------------ nouvelles

    fn receive(&mut self, m: Msg) {
        match m {
            Msg::Startup(all) => self.startup = Some(all),
            Msg::Switched(source, id, on, r) => {
                self.switching.retain(|s| *s != id);
                match r {
                    Ok(true) => {
                        if let Some(e) = self.startup.iter_mut().flatten().find(|e| e.source == source && e.id == id) {
                            e.on = on;
                        }
                    }
                    Ok(false) => self.toast("Sans ton accord, ce réglage ne peut pas changer.", true),
                    Err(e) => self.toast(&e, true),
                }
            }
            Msg::Services(all) => self.services = Some(all),
            Msg::Done(text, r) => {
                self.busy = false;
                match r {
                    Ok(true) if text.is_empty() => {}
                    Ok(true) => self.toast(&text, false),
                    Ok(false) => self.toast("Sans ton accord, Windows ne laisse pas faire.", true),
                    Err(e) => self.toast(&e, true),
                }
                self.tell(Order::Now);
                if self.tab == Tab::Services {
                    self.load_services();
                }
            }
            Msg::Ran(r) => match (r, &mut self.sheet) {
                (Ok(()), _) => self.sheet = None,
                (Err(e), Some(Sheet::Run { error, busy, .. })) => (*error, *busy) = (e, false),
                (Err(e), _) => self.toast(&e, true),
            },
            Msg::Replaced(r) => {
                self.busy = false;
                self.read_place();
                match r {
                    Ok(true) if self.replaced => self.toast("Ctrl+Maj+Échap ouvre maintenant ce gestionnaire.", false),
                    Ok(true) => self.toast("Celui de Windows a repris sa place.", false),
                    Ok(false) => self.toast("Sans ton accord, rien n'a changé.", true),
                    Err(e) => self.toast(&e, true),
                }
            }
            Msg::Renewed(r) => {
                self.busy = false;
                self.read_place();
                match r {
                    Ok(true) => self.toast("C'est à jour. Ferme cette fenêtre et rouvre-la.", false),
                    Ok(false) => self.toast("Sans ton accord, l'ancienne version reste.", true),
                    Err(e) => self.toast(&e, true),
                }
            }
            // La version administrateur s'est ouverte et demandera à celle-ci de se fermer.
            Msg::Released => self.busy = false,
            Msg::Facts(all) => self.facts = Some(all),
            Msg::Guarded(r) => {
                self.busy = false;
                self.guard = recorder::is_wanted(&self.bases);
                match r {
                    Ok(()) if self.guard => self.toast("La boîte noire veille, même quand cette fenêtre est fermée.", false),
                    Ok(()) => self.toast("Le veilleur est parti. Il ne démarre plus avec Windows.", false),
                    Err(e) => self.toast(&e, true),
                }
            }
        }
    }

    /// Compte à rebours annulé.
    fn call_off(&mut self) {
        after::stay_awake(false);
        self.asks.push(Ask::Top(self.s.top));
        self.toast("Annulé : le PC reste allumé.", false);
    }

    pub fn save(&self) {
        if let Err(e) = self.s.save() {
            crate::log(&format!("réglages : {e}"));
        }
    }

    // ------------------------------------------------ commandes

    pub fn press(&mut self, act: Act) {
        match act {
            Act::Close => self.asks.push(Ask::Close),
            Act::Minimize => self.asks.push(Ask::Minimize),
            Act::Maximize => self.asks.push(Ask::Maximize),
            Act::Tab(i) => self.go(TABS[i as usize].0),
            Act::Toast => self.toast = None,
            Act::Shade => {
                self.menu = None;
                if matches!(self.sheet, Some(Sheet::Confirm { .. } | Sheet::After(_) | Sheet::Over { .. })) {
                    self.sheet = None;
                }
            }
            Act::Button(n) => self.button(n),
            Act::Chip(n) => self.chip(n),
            Act::Sort(n) => self.sort(SORTS[n as usize % SORTS.len()]),
            Act::Twist(id) => self.twist(id),
            Act::Item(i) => {
                if let Some(menu) = self.menu.take()
                    && let Some(item) = menu.items.get(i as usize)
                {
                    self.command(item.cmd);
                }
            }
            Act::Tile(i) => {
                if let Some(r) = self.snap.as_ref().and_then(|s| resources(s).get(i as usize).copied()) {
                    self.show(r);
                }
            }
            Act::Row(i) => match self.tab {
                Tab::Startup => self.switch(i),
                Tab::Services => self.service = self.shown_services().iter().map(|s| &s.name).find(|n| number(n) == i).cloned(),
                _ => {}
            },
            Act::Side(i) => {
                if let Some(Sheet::After(wish)) = &mut self.sheet {
                    match i {
                        0..10 => wish.when = WHENS[i % WHENS.len()].0,
                        _ => wish.then = THENS[(i - 10) % THENS.len()].0,
                    }
                }
            }
            Act::Wall | Act::Scroll | Act::Graph | Act::Field => {}
        }
        self.redraw();
    }

    fn sort(&mut self, sort: Sort) {
        if self.s.sort == sort {
            self.s.up = !self.s.up;
        } else {
            // Les noms de A à Z, le reste du plus gros au plus petit.
            (self.s.sort, self.s.up) = (sort, sort == Sort::Name);
        }
        self.resort();
        self.save();
    }

    /// Range à nouveau, même sous la souris : c'est demandé.
    fn resort(&mut self) {
        self.lines.clear();
        self.arrange();
        self.scroll[self.tab as usize] = 0.0;
    }

    pub fn twist(&mut self, id: usize) {
        if !self.open.remove(&id) {
            self.open.insert(id);
        }
        self.arrange();
    }

    fn button(&mut self, n: u8) {
        match (n, self.tab) {
            (RUN, _) => self.sheet = Some(Sheet::Run { text: String::new(), admin: false, error: String::new(), busy: false }),
            (YES, _) => match self.sheet.take() {
                Some(Sheet::Confirm { then: Then::End(title, targets), .. }) => self.act(targets, Deed::End, format!("{title} est arrêté.")),
                Some(Sheet::Confirm { then: Then::Service(name, order), .. }) => self.control(name, order),
                Some(Sheet::Confirm { then: Then::Leave, .. }) => {
                    self.give_up();
                    self.asks.push(Ask::Close);
                }
                Some(Sheet::After(wish)) => self.wait_for(wish),
                Some(Sheet::Count { then, .. }) => self.power(then),
                Some(Sheet::Over { .. }) => {}
                sheet => {
                    self.sheet = sheet;
                    self.run();
                }
            },
            (NO, _) => match self.sheet.take() {
                Some(Sheet::Confirm { then: Then::Leave, .. }) => self.asks.push(Ask::Minimize),
                Some(Sheet::Count { .. }) => self.call_off(),
                _ => {}
            },
            (CANCEL, _) => {
                self.give_up();
                self.toast("Je n'attends plus rien.", false);
            }
            (GUARD, _) if !self.busy => {
                let on = !self.guard;
                self.busy = true;
                // Il passe la main : jamais deux à noter la même chose.
                self.recorder.take().iter_mut().for_each(Recorder::finish);
                self.work(move |bases| Msg::Guarded(recorder::switch(bases, on)));
            }
            (WIPE, _) => {
                match journal::forget() {
                    Ok(()) => self.toast("Relevés effacés. Ce que Windows a noté lui-même reste.", false),
                    Err(e) => self.toast(&format!("Relevés non effacés : {e}"), true),
                }
                self.load_facts();
            }
            (AS_ADMIN, _) => {
                if let Some(Sheet::Run { admin, .. }) = &mut self.sheet {
                    *admin = !*admin;
                }
            }
            (CLEAR, _) => {
                self.query.clear();
                self.resort();
            }
            (MAIN, Tab::Programs) => {
                if let Some(id) = self.pick {
                    self.end(id);
                }
            }
            (MORE, Tab::Programs) => {
                if let Some(id) = self.pick {
                    let r = self.ui.hot_rect();
                    self.open_menu(id, (r.right(), r.y - 6.0));
                }
            }
            (MAIN, Tab::Services) => {
                let on = self.picked_service().is_some_and(|s| s.state != State::Off);
                self.ask_service(if on { "arreter" } else { "lancer" });
            }
            (AGAIN, Tab::Services) => self.ask_service("relancer"),
            (REPLACE, _) if !self.busy => {
                let on = !self.replaced;
                self.busy = true;
                self.work(move |_| Msg::Replaced(admin::replace(on)));
            }
            (RENEW, _) if !self.busy => {
                self.busy = true;
                self.work(|_| Msg::Renewed(admin::refresh()));
            }
            (STAY, _) => {
                self.s.top = !self.s.top;
                self.asks.push(Ask::Top(self.s.top));
                self.save();
            }
            (ORIGINAL, _) => {
                if let Err(e) = replace::open_original() {
                    self.toast(&e, true);
                }
            }
            (RAISE, _) if self.vigil.is_some() => self.toast("J'attends la fin d'un programme. Annule d'abord cette attente, à gauche.", true),
            (RAISE, _) if !self.busy => {
                self.busy = true;
                self.save();
                self.work(|_| match shell::relaunch_raised() {
                    Ok(true) => Msg::Released,
                    Ok(false) => Msg::Done(String::new(), Ok(false)),
                    Err(e) => Msg::Done(String::new(), Err(e)),
                });
            }
            (SITE, _) => self.browse(env!("CARGO_PKG_HOMEPAGE").into()),
            _ => {}
        }
    }

    fn chip(&mut self, n: u8) {
        match self.tab {
            Tab::Programs => {
                self.s.view = VIEWS[n as usize % 3];
                self.resort();
            }
            Tab::Performance => self.span = n as usize % SPANS.len(),
            Tab::Journal => {
                self.facet = n % 3;
                self.scroll[Tab::Journal as usize] = 0.0;
            }
            Tab::Services => {
                self.s.others = n == 1;
                self.scroll[Tab::Services as usize] = 0.0;
            }
            Tab::Settings => {
                match n {
                    0..=2 => self.s.mode = [Mode::Auto, Mode::Light, Mode::Dark][n as usize],
                    20..=23 => self.s.speed = n as usize - 20,
                    n => self.s.accent = (n as usize - 10).min(ACCENTS.len() - 1),
                }
                self.pace();
                self.restyle();
            }
            _ => {}
        }
        self.save();
    }

    /// Choisit la ligne voisine, avec les flèches du clavier.
    fn step(&mut self, by: isize) {
        if self.tab != Tab::Programs {
            let y = self.scroll[self.tab as usize] + by as f32 * 60.0;
            return self.scroll_to(y);
        }
        let live: Vec<(usize, usize)> = self.lines.iter().enumerate().filter(|(_, l)| !matches!(l.what, What::Kind(..))).map(|(i, l)| (i, l.id)).collect();
        let at = live.iter().position(|l| Some(l.1) == self.pick);
        let next = at.map_or(0, |i| (i as isize + by).clamp(0, live.len() as isize - 1) as usize);
        if let Some(&(line, id)) = live.get(next) {
            self.pick = Some(id);
            // La garder visible.
            let (y, h) = crate::paint::line_place(self, line);
            let at = self.scroll[Tab::Programs as usize];
            self.scroll_to(if y < at { y - 6.0 } else if y + h > at + self.extent.0 - 70.0 { y + h - self.extent.0 + 76.0 } else { at });
        }
    }

    pub fn scroll_to(&mut self, y: f32) {
        let (view, whole) = self.extent;
        let y = y.clamp(0.0, (whole - view).max(0.0));
        if y != self.scroll[self.tab as usize] {
            self.scroll[self.tab as usize] = y;
            self.redraw();
        }
    }

    /// Texte que le clavier modifie, s'il y en a un.
    fn field(&mut self) -> Option<&mut String> {
        match &mut self.sheet {
            Some(Sheet::Run { text, .. }) => Some(text),
            Some(_) => None,
            None => matches!(self.tab, Tab::Programs | Tab::Services).then_some(&mut self.query),
        }
    }

    fn edited(&mut self) {
        if self.sheet.is_none() {
            self.menu = None;
            self.resort();
        }
        self.redraw();
    }
}

/// Ressources présentes, dans l'ordre de la page Performances.
pub fn resources(s: &Snap) -> Vec<Res> {
    let mut out = vec![Res::Cpu, Res::Memory];
    out.extend(s.disks.iter().map(|d| Res::Disk(d.index)));
    out.extend(s.nets.iter().map(|n| Res::Net(n.id)));
    out.extend(s.gpus.iter().map(|g| Res::Gpu(g.id)));
    out
}

fn found(query: &str, text: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}

fn finds(query: &str, p: &Proc) -> bool {
    found(query, &p.name) || found(query, &p.role) || p.at.pid.to_string() == query
}

fn compare(sort: Sort, up: bool, a: (&str, &Load), b: (&str, &Load)) -> Ordering {
    let name = || a.0.to_lowercase().cmp(&b.0.to_lowercase());
    // Des paliers à la précision affichée : l'ordre suit toujours les chiffres qu'on lit.
    let step = |v: f64, of: f64| (v / of).round();
    let big = |f: &dyn Fn(&Load) -> f64| f(a.1).total_cmp(&f(b.1));
    let memory = |l: &Load| l.memory as f64;
    let o = match sort {
        Sort::Name => name(),
        Sort::Cpu => big(&|l| step(l.cpu as f64, 0.001)).then_with(|| big(&memory)),
        Sort::Memory => big(&|l| step(l.memory as f64, 1e6)),
        Sort::Files => big(&|l| step(l.disk, 1e4)).then_with(|| big(&memory)),
        Sort::Gpu => big(&|l| step(l.gpu as f64, 0.001)).then_with(|| big(&memory)),
    };
    (if up { o } else { o.reverse() }).then_with(name)
}

/// Texte sûr dans une adresse.
fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn service_id(s: &Service) -> usize {
    number(&s.name)
}

impl Screen for App {
    fn ui(&self) -> &Ui {
        &self.ui
    }

    fn redraw(&mut self) {
        App::redraw(self);
    }

    fn restyle(&mut self) {
        App::restyle(self);
    }

    /// Premier travail, une fois la fenêtre visible.
    fn shown(&mut self, window: HWND) {
        self.window = window;
        self.watch = Some(Watch::start(&self.wake, SPEEDS[self.s.speed].1, Probe::new));
        // Demandé mais absent : il a pu être arrêté.
        if self.guard {
            self.work(|bases| {
                recorder::wake_up(bases);
                Msg::Done(String::new(), Ok(true))
            });
        }
        if self.s.top {
            self.asks.push(Ask::Top(true));
        }
    }

    fn minimized(&mut self, on: bool) {
        if self.small != on {
            self.small = on;
            self.pace();
            self.watch_heat();
        }
    }

    fn resize(&mut self, size: (f32, f32), maximized: bool) {
        (self.size, self.maximized) = (size, maximized);
        self.menu = None;
        App::redraw(self);
    }

    fn paint(&mut self, g: &mut Gfx, clip: Rect) -> bool {
        self.paint_at(g, clip, self.now())
    }

    fn lost_graphics(&mut self) {
        self.icons.reset();
        App::redraw(self);
    }

    fn is_caption(&self, x: f32, y: f32) -> bool {
        y < TOP && self.menu.is_none() && self.sheet.is_none() && self.ui.at(x, y).is_none()
    }

    fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    fn wind_down(&mut self, place: Option<([i32; 4], bool)>) {
        if let Some((at, maximized)) = place {
            (self.s.window, self.s.maximized) = (Some(at), maximized);
        }
        self.recorder.take().iter_mut().for_each(Recorder::finish);
        if self.bell.take().is_some() {
            shell::hush(self.window);
        }
        self.save();
    }

    fn woken(&mut self) {
        self.wake.take();
        if self.icons.arrived() {
            self.redraw();
        }
        if let Some((snap, point)) = self.watch.as_ref().and_then(Watch::take) {
            self.measured(snap, point);
        }
        while let Ok(m) = self.rx.try_recv() {
            self.receive(m);
            self.redraw();
        }
    }

    /// Secondes avant le prochain passage de `tick`.
    fn next_tick(&self) -> Option<f64> {
        let now = self.now();
        let count = match self.sheet {
            // À chaque seconde pleine, pour le chiffre affiché.
            Some(Sheet::Count { until, .. }) => Some((until - now).fract().max(0.02)),
            _ => None,
        };
        let others = [self.toast.as_ref().map(|t| t.until), self.bell].into_iter().flatten().map(|t| (t - now).max(0.02));
        others.chain(count).min_by(f64::total_cmp)
    }

    fn tick(&mut self) {
        if self.toast.as_ref().is_some_and(|t| t.until <= self.now()) {
            self.toast = None;
            self.redraw();
        }
        if self.bell.is_some_and(|t| t <= self.now()) {
            self.bell = None;
            shell::hush(self.window);
        }
        if let Some(Sheet::Count { then, until, .. }) = self.sheet {
            if until <= self.now() {
                self.power(then);
            }
            self.redraw();
        }
    }

    /// Fermer pendant une attente l'annulerait : le dire d'abord.
    fn may_close(&mut self) -> bool {
        let Some(v) = &self.vigil else { return true };
        let title = format!("J'attends encore la fin de {}", v.wish.title);
        let detail = "Réduite, la fenêtre continue d'attendre et ne coûte presque rien. Fermée, l'attente est annulée.".into();
        self.menu = None;
        self.sheet = Some(Sheet::Confirm { title, detail, no: "Réduire et attendre", yes: "Fermer quand même", then: Then::Leave });
        self.redraw();
        false
    }

    /// La fenêtre revient au premier plan.
    fn activated(&mut self, on: bool) {
        self.active = on;
        // Avant d'être montrée, elle n'a encore rien à relire.
        if on && !self.window.is_invalid() {
            self.reload();
        } else {
            self.menu = None;
        }
        self.redraw();
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        if (x, y) != self.ui.mouse {
            self.moved = self.now();
        }
        self.ui.point(x, y);
        // Le trait suit la souris sur la courbe.
        if self.ui.is_hot(&Act::Graph) {
            let r = self.ui.hot_rect();
            self.ui.touch(r.inset(-2.0, -2.0));
        }
        if let Some(grab) = self.grab {
            let (view, whole) = self.extent;
            let thumb = (view * view / whole.max(1.0)).max(34.0).min(view);
            let ratio = (y - grab) / (view - thumb).max(1.0);
            self.scroll_to(ratio * (whole - view));
        }
    }

    fn mouse_down(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        self.ui.pressed = self.ui.hot;
        match self.ui.hot {
            Some(Act::Scroll) => {
                let whole = self.extent.1;
                let track = self.ui.hot_rect();
                let thumb = crate::ui::scroll_thumb(track, self.scroll[self.tab as usize], whole);
                // Hors de la partie mobile : elle vient sous la souris.
                let inside = if thumb.has(x, y) { y - thumb.y } else { thumb.h / 2.0 };
                self.grab = Some(track.y + inside);
                self.mouse_move(x, y);
            }
            // Choisi dès l'appui : entre l'appui et le relâché, la liste peut avoir changé.
            Some(Act::Row(id)) if self.tab == Tab::Programs => {
                let now = self.now();
                if self.clicked.0 == id && now - self.clicked.1 < 0.4 && self.seek(id).is_some_and(|(g, one)| one.is_none() && g.members.len() > 1) {
                    self.twist(id);
                    self.clicked = (0, -10.0);
                } else {
                    self.clicked = (id, now);
                }
                self.pick = Some(id);
            }
            Some(Act::Wall) | None if self.tab == Tab::Programs && self.body.has(x, y) => self.pick = None,
            _ => {}
        }
        self.redraw();
    }

    fn mouse_up(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        self.grab = None;
        if let Some(act) = self.ui.pressed.take().filter(|a| self.ui.is_hot(a)) {
            self.press(act);
        }
        self.redraw();
    }

    fn right_click(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        if self.sheet.is_some() {
            return;
        }
        self.menu = None;
        if self.tab == Tab::Programs
            && let Some(Act::Row(id) | Act::Twist(id)) = self.ui.hot
        {
            self.open_menu(id, (x, y));
        }
        self.redraw();
    }

    fn let_go(&mut self) {
        self.grab = None;
        if self.ui.pressed.take().is_some() {
            self.redraw();
        }
    }

    fn wheel(&mut self, notches: f32) {
        if self.menu.is_none() && self.sheet.is_none() {
            self.scroll_to(self.scroll[self.tab as usize] - notches * 104.0);
        }
    }

    fn typed(&mut self, c: char) {
        // Entrée, retour arrière et Échap passent par `key`.
        if c.is_control() {
            return;
        }
        let Some(text) = self.field() else { return };
        if text.chars().count() < 260 && !(text.is_empty() && c == ' ') {
            text.push(c);
            self.edited();
        }
    }

    fn key(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        let (view, at) = (self.extent.0, self.scroll[self.tab as usize]);
        let page = view * 0.9;
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => {
                if self.menu.take().is_some() {
                } else if let Some(sheet) = self.sheet.take() {
                    if matches!(sheet, Sheet::Count { .. }) {
                        self.call_off();
                    }
                } else if !self.query.is_empty() {
                    self.query.clear();
                    self.resort();
                } else {
                    (self.pick, self.service) = (None, None);
                }
            }
            // La fenêtre arrive par surprise : une touche déjà en route ne doit pas éteindre le PC.
            _ if matches!(self.sheet, Some(Sheet::Count { .. })) => return false,
            VK_RETURN if self.sheet.is_some() => self.button(YES),
            VK_BACK => {
                let Some(text) = self.field() else { return false };
                text.pop();
                if ctrl {
                    text.truncate(text.trim_end().rfind([' ', '\\']).map_or(0, |i| i + 1));
                }
                self.edited();
            }
            VK_V if ctrl => {
                let paste: String = shell::paste_text(self.window).unwrap_or_default().chars().filter(|c| !c.is_control()).take(260).collect();
                let Some(text) = self.field() else { return false };
                text.push_str(paste.trim());
                self.edited();
            }
            // Une question ouverte garde le clavier.
            _ if self.sheet.is_some() => return false,
            VK_TAB if ctrl => {
                let n = TABS.len();
                self.go(TABS[(self.tab as usize + if shift { n - 1 } else { 1 }) % n].0);
            }
            VK_N if ctrl => self.button(RUN),
            VK_F5 => {
                self.reload();
                self.resort();
                self.tell(Order::Now);
            }
            VK_DELETE if self.tab == Tab::Programs => self.button(MAIN),
            VK_RETURN | VK_LEFT | VK_RIGHT if self.tab == Tab::Programs => {
                let Some(id) = self.pick else { return false };
                let open = self.open.contains(&id);
                if vk == VK_RETURN.0 || open != (vk == VK_RIGHT.0) {
                    self.twist(id);
                }
            }
            VK_APPS if self.tab == Tab::Programs => {
                let Some(id) = self.pick else { return false };
                self.open_menu(id, (self.body.x + 220.0, self.body.y + 40.0));
            }
            VK_DOWN => self.step(1),
            VK_UP => self.step(-1),
            VK_NEXT => self.scroll_to(at + page),
            VK_PRIOR => self.scroll_to(at - page),
            VK_HOME => self.scroll_to(0.0),
            VK_END => self.scroll_to(f32::MAX),
            _ if ctrl && (0x31..0x37).contains(&vk) => self.go(TABS[vk as usize - 0x31].0),
            _ => return false,
        }
        self.redraw();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_and_searches() {
        let l = |cpu: f32, memory: u64| Load { cpu, memory, disk: 0.0, gpu: 0.0 };
        // Le plus gourmand d'abord ; à égalité, celui qui prend le plus de mémoire.
        assert_eq!(compare(Sort::Cpu, false, ("a", &l(0.3, 1)), ("b", &l(0.1, 9))), Ordering::Less);
        assert_eq!(compare(Sort::Cpu, false, ("a", &l(0.0004, 1)), ("b", &l(0.0, 9))), Ordering::Greater);
        assert_eq!(compare(Sort::Name, true, ("Zoé", &l(0.0, 1)), ("abri", &l(0.0, 1))), Ordering::Greater);
        assert!(found("chr", "Google Chrome") && !found("x", "Google"));
        assert_eq!(encode("a b&c.exe"), "a%20b%26c.exe");
    }
}
