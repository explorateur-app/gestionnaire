//! Page d'installation et de désinstallation. Comme `app`, elle ne connaît pas la fenêtre :
//! elle se dessine aussi en mémoire.

use crate::gfx::{Align, Color, Font, Gfx, Rect, Shade, rgb, rgba};
use crate::integration::{Spot, VERSION};
use crate::paint::{mark, percent};
use crate::probe::Probe;
use crate::replace::Place;
use crate::settings::Settings;
use crate::theme::{self, ACCENTS, Mode, Theme};
use crate::ui::{Act, Area, Cursor, Tone, Ui};
use crate::wake::Waker;
use crate::window::{Ask, Screen};
use crate::watch::Eye;
use crate::{admin, format};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const SIZE: (f32, f32) = (780.0, 540.0);
const LEFT: f32 = 268.0;

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    Choose,
    Working,
    Done,
    Remove,
    Removed,
    Failed(String),
}

/// Ce PC en ce moment, lu avec le vrai moteur.
#[derive(Clone, PartialEq, Debug)]
pub struct Glance {
    pub cpu: f32,
    pub memory: f32,
    pub processes: usize,
    /// Temps qu'il a fallu pour tout lire.
    pub millis: f64,
    pub hungry: String,
}

enum Step {
    Seen(Glance),
    At(f32, String),
    /// Fini. `true` : l'utilisateur a refusé le remplacement.
    End(Result<bool, String>),
}

const MAIN: u8 = 1;
const OTHER: u8 = 2;
const DESKTOP: u8 = 10;
const FORGET: u8 = 11;
const REPLACE: u8 = 12;
const MODES: u8 = 20;

pub struct Setup {
    pub ui: Ui,
    pub page: Page,
    desktop: bool,
    /// Prendre la place du gestionnaire de Windows.
    pub replace: bool,
    /// Le remplacement a été refusé à la question de Windows.
    refused: bool,
    pub mode: Mode,
    /// À la désinstallation, effacer aussi les réglages.
    forget: bool,
    pub update: bool,
    removing: bool,
    pub seen: Option<Glance>,
    at: (f32, String),
    asks: Vec<Ask>,
    /// Éléments atteignables avec Tab, dans l'ordre de la page.
    stops: Vec<(Act, Rect)>,
    focus: Option<usize>,
    tx: Sender<Step>,
    rx: Receiver<Step>,
    wake: Waker,
    started: Instant,
}

/// Le fichier téléchargé s'appelle « Gestionnaire-Setup.exe » : lancé seul, il propose l'installation.
pub fn is_wanted() -> bool {
    std::env::args_os().len() < 2
        && std::env::current_exe().is_ok_and(|p| p.file_stem().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("setup")))
}

impl Setup {
    pub fn new(removing: bool, wake: Waker, still: bool) -> Setup {
        let spot = Spot::here();
        let (tx, rx) = channel();
        let mut ui = Ui::new(Theme::new(true, ACCENTS[3].1));
        ui.still = still;
        let mut s = Setup {
            ui,
            page: if removing { Page::Remove } else { Page::Choose },
            desktop: spot.wants_desktop(),
            replace: Place::here().is_on(),
            refused: false,
            mode: Settings::load().mode,
            forget: false,
            update: spot.is_installed(),
            removing,
            seen: None,
            at: (0.0, String::new()),
            asks: Vec::new(),
            stops: Vec::new(),
            focus: None,
            tx,
            rx,
            wake,
            started: Instant::now(),
        };
        s.restyle();
        if !removing {
            s.look();
        }
        s
    }

    fn work(&self, f: impl FnOnce(&dyn Fn(Step)) + Send + 'static) {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            crate::shell::start_com();
            f(&|s| {
                let _ = tx.send(s);
                wake.wake();
            });
        });
    }

    /// Lit ce PC, comme le fera le programme.
    fn look(&self) {
        self.work(|send| {
            let mut eye = Eye::new(Probe::new());
            eye.look();
            std::thread::sleep(Duration::from_millis(700));
            loop {
                let start = Instant::now();
                let (s, _) = eye.look();
                let millis = start.elapsed().as_secs_f64() * 1000.0;
                let hungry = s.groups.iter().filter(|g| !g.vital).max_by_key(|g| g.load.memory).map_or(String::new(), |g| format!("{} prend {}", g.title, format::size(g.load.memory)));
                send(Step::Seen(Glance { cpu: s.cpu, memory: s.memory.ratio(), processes: s.processes, millis, hungry }));
                std::thread::sleep(Duration::from_millis(1000));
            }
        });
    }

    fn replaced(&self) -> bool {
        self.replace && !self.refused
    }

    fn show(&mut self, page: Page) {
        self.page = page;
        self.focus = None;
        self.redraw();
    }

    // ------------------------------------------------ travail

    /// Lance l'installation ou la désinstallation sur un fil à part.
    fn start(&mut self) {
        self.at = (0.0, "Préparation".into());
        self.show(Page::Working);
        let (desktop, mode, forget, removing, replace) = (self.desktop, self.mode, self.forget, self.removing, self.replace);
        self.work(move |send| {
            // La version ouverte enregistre ses réglages en se fermant : l'attendre avant d'écrire.
            crate::window::close_all(Duration::from_secs(5));
            // Le veilleur tient aussi le programme : il repart une fois la nouvelle version en place.
            crate::recorder::dismiss(Duration::from_secs(5));
            let done = if removing { remove(forget) } else { install(desktop, mode, replace, &|r, t| send(Step::At(r, t.into()))) };
            send(Step::End(done));
        });
    }

    fn press(&mut self, act: Act) {
        match act {
            Act::Close => self.asks.push(Ask::Close),
            Act::Minimize => self.asks.push(Ask::Minimize),
            Act::Button(n) => self.button(n),
            _ => {}
        }
        self.redraw();
    }

    fn button(&mut self, n: u8) {
        match (n, &self.page) {
            (MAIN, Page::Choose | Page::Remove | Page::Failed(_)) => self.start(),
            (MAIN, Page::Done) => self.asks.push(Ask::Launch),
            (OTHER, Page::Choose) => self.asks.push(Ask::Try),
            (MAIN | OTHER, Page::Working) => {}
            (MAIN | OTHER, _) => self.asks.push(Ask::Close),
            (DESKTOP, _) => self.desktop = !self.desktop,
            (FORGET, _) => self.forget = !self.forget,
            (REPLACE, _) => self.replace = !self.replace,
            (MODES..=22, _) => {
                self.mode = [Mode::Auto, Mode::Light, Mode::Dark][(n - MODES) as usize];
                self.restyle();
            }
            _ => {}
        }
    }

    // ------------------------------------------------ dessin

    /// Bandeau : le logo, ce que fait le programme, et ce PC mesuré en direct.
    fn paint_left(&mut self, g: &mut Gfx) {
        let r = Rect::new(0.0, 0.0, LEFT, SIZE.1);
        let white = rgb(0xffffff);
        g.gradient(r, 0.0, rgb(0xE8862A), rgb(0x8E2430), true);
        // Le battement du logo, en grand, coupé par le bord.
        g.push_clip(r);
        let wave = [(-10.0, 0.0), (60.0, 0.0), (96.0, -96.0), (150.0, 84.0), (186.0, 0.0), (280.0, 0.0)].map(|(x, y)| (x, SIZE.1 - 150.0 + y));
        g.curve(&wave, SIZE.1, 26.0, rgba(0xffffff, 0.07), rgba(0, 0.0));
        g.pop_clip();
        let logo = Rect::new(30.0, 38.0, 64.0, 64.0);
        mark(g, logo);
        g.outline(logo, 19.0, 1.5, white.alpha(0.35));
        g.text("Gestionnaire", Rect::new(30.0, 118.0, LEFT - 36.0, 42.0), Font::Huge, white, Align::Left);
        g.text(&format!("Version {VERSION}"), Rect::new(31.0, 160.0, 200.0, 20.0), Font::Small, white.alpha(0.75), Align::Left);
        if self.removing {
            return;
        }
        let mut y = 208.0;
        for (glyph, a, b) in [('\u{E9D9}', "Dit ce qui ralentit le PC", "en une phrase, en haut"), ('\u{E71A}', "Arrête ce qui bloque", "et protège ce qui est vital"), ('\u{E946}', "Explique chaque programme", "de Windows, en français")] {
            g.icon(glyph, 40.0, y + 19.0, Font::Icon, white);
            g.text(a, Rect::new(66.0, y, LEFT - 72.0, 19.0), Font::SmallStrong, white, Align::Left);
            g.text(b, Rect::new(66.0, y + 18.0, LEFT - 72.0, 18.0), Font::Small, white.alpha(0.8), Align::Left);
            y += 52.0;
        }
        let y = SIZE.1 - 150.0;
        g.hline(30.0, y, LEFT - 60.0, white.alpha(0.25));
        let Some(s) = self.seen.clone() else {
            self.ui.touch(Rect::new(30.0, y + 14.0, 200.0, 80.0));
            g.spinner(40.0, y + 42.0, 8.0, self.ui.now, white);
            return g.text("Lecture de ce PC…", Rect::new(66.0, y + 30.0, 180.0, 24.0), Font::Small, white.alpha(0.9), Align::Left);
        };
        g.text("Ce PC, en ce moment", Rect::new(30.0, y + 12.0, LEFT - 40.0, 18.0), Font::Caption, white.alpha(0.8), Align::Left);
        for (i, (label, v)) in [("Processeur", s.cpu), ("Mémoire", s.memory)].into_iter().enumerate() {
            let x = 30.0 + 108.0 * i as f32;
            g.text(&percent(v), Rect::new(x, y + 28.0, 108.0, 34.0), Font::Big, white, Align::Left);
            g.text(label, Rect::new(x, y + 60.0, 108.0, 18.0), Font::Small, white.alpha(0.85), Align::Left);
        }
        g.text(&s.hungry, Rect::new(30.0, y + 88.0, LEFT - 44.0, 18.0), Font::Small, white, Align::Left);
        let speed = format!("{} processus lus en {:.0} ms", s.processes, s.millis.max(1.0));
        g.text(&speed, Rect::new(30.0, y + 108.0, LEFT - 44.0, 18.0), Font::Caption, white.alpha(0.8), Align::Left);
    }

    fn paint_caption(&mut self, g: &mut Gfx, area: Rect) {
        let t = self.ui.t;
        for (i, (glyph, act)) in [('\u{E8BB}', Act::Close), ('\u{E921}', Act::Minimize)].into_iter().enumerate() {
            if act == Act::Close && self.page == Page::Working {
                continue;
            }
            let r = Rect::new(area.right() - 46.0 * (i + 1) as f32, 0.0, 46.0, 34.0);
            self.ui.zone(r, act);
            let glow = self.ui.glow(&act, r);
            let (back, front) = if act == Act::Close { (rgb(0xe81123), t.soft.mix(rgb(0xffffff), glow)) } else { (t.press, t.soft.mix(t.text, glow)) };
            g.fill(r, back.alpha(glow));
            g.icon(glyph, r.cx(), r.cy(), Font::IconTiny, front);
        }
    }

    fn row(&mut self, g: &mut Gfx, area: &mut Rect, label: &str, detail: &str, id: u8, on: bool) {
        let t = self.ui.t;
        let r = area.take_top(62.0);
        g.hline(r.x, r.y, r.w, t.line);
        let text = Rect { w: r.w - 60.0, ..r };
        g.text(label, Rect { y: r.y + 11.0, h: 20.0, ..text }, Font::Strong, t.text, Align::Left);
        g.text(detail, Rect { y: r.y + 32.0, h: 18.0, ..text }, Font::Caption, t.soft, Align::Left);
        let s = Rect::new(r.right() - 42.0, r.cy() - 11.0, 42.0, 22.0);
        // Toute la ligne répond, pas seulement l'interrupteur.
        self.ui.zone_as(r, Act::Button(id), Cursor::Hand);
        self.ui.switch(g, s, Act::Button(id), on);
        self.stops.push((Act::Button(id), s));
    }

    fn title(&mut self, g: &mut Gfx, r: &mut Rect, title: &str, detail: &str) {
        let t = self.ui.t;
        g.text(title, r.take_top(34.0), Font::Big, t.text, Align::Left);
        g.text(detail, r.take_top(24.0), Font::Small, t.soft, Align::Left);
        r.take_top(16.0);
    }

    /// Bouton principal à droite, secondaire à sa gauche.
    fn buttons(&mut self, g: &mut Gfx, area: Rect, main: (&str, Tone), other: Option<&str>) {
        let mut r = area;
        let w = self.ui.button_width(g, None, main.0).max(132.0);
        let b = r.take_right(w);
        if let Some(label) = other {
            r.take_right(10.0);
            let w = self.ui.button_width(g, None, label).max(100.0);
            let b = r.take_right(w);
            self.ui.button(g, b, None, label, Act::Button(OTHER), Tone::Plain);
            self.stops.push((Act::Button(OTHER), b));
        }
        self.ui.button(g, b, None, main.0, Act::Button(MAIN), main.1);
        self.stops.push((Act::Button(MAIN), b));
    }

    fn paint_choose(&mut self, g: &mut Gfx, mut r: Rect) {
        let t = self.ui.t;
        let (title, main) = if self.update { ("Mettre à jour Gestionnaire", "Mettre à jour") } else { ("Installer Gestionnaire", "Installer") };
        let low = r.take_bottom(38.0);
        self.title(g, &mut r, title, "Pour toi seulement, sans droits d'administrateur.");
        self.row(g, &mut r, "Remplacer celui de Windows", "Ctrl+Maj+Échap ouvrira celui-ci. Windows te demandera ton accord.", REPLACE, self.replace);
        self.row(g, &mut r, "Raccourci sur le Bureau", "Il est toujours dans le menu Démarrer.", DESKTOP, self.desktop);
        let line = r.take_top(62.0);
        g.hline(line.x, line.y, line.w, t.line);
        g.text("Thème", line, Font::Strong, t.text, Align::Left);
        let mut x = line.right();
        for (i, label, mode) in [(2u8, "Sombre", Mode::Dark), (1, "Clair", Mode::Light), (0, "Comme Windows", Mode::Auto)] {
            let w = Ui::chip_width(g, label, false);
            x -= w;
            let act = Act::Button(MODES + i);
            self.ui.chip(g, x, line.cy() - 13.0, label, None, act, self.mode == mode);
            self.stops.push((act, Rect::new(x, line.cy() - 13.0, w, 27.0)));
            x -= 7.0;
        }
        g.hline(r.x, r.y, r.w, t.line);
        r.take_top(12.0);
        for (glyph, color, text) in [
            ('\u{E73E}', t.good, "Celui de Windows n'est pas supprimé, il revient d'un clic."),
            ('\u{E73E}', t.good, "Aucun compte, aucune publicité, aucune connexion à internet."),
            ('\u{E711}', t.danger, "Pas de « booster de RAM » : ça ralentit le PC."),
        ] {
            let line = r.take_top(27.0);
            g.icon(glyph, line.x + 8.0, line.cy(), Font::IconSmall, color);
            g.text(text, Rect { x: line.x + 28.0, w: line.w - 28.0, ..line }, Font::Small, t.soft, Align::Left);
        }
        self.buttons(g, low, (main, Tone::Accent), (!self.update).then_some("Essayer sans installer"));
    }

    fn paint_working(&mut self, g: &mut Gfx, r: Rect) {
        let t = self.ui.t;
        let y = r.cy() - 44.0;
        g.text(if self.removing { "Désinstallation…" } else { "Installation…" }, Rect::new(r.x, y, r.w, 34.0), Font::Big, t.text, Align::Left);
        let bar = Rect::new(r.x, y + 52.0, r.w, 8.0);
        let v = self.ui.ease("installation", 0.0, self.at.0, 9.0, bar.inset(-2.0, -2.0));
        self.ui.meter(g, bar, v, t.accent, t.accent.mix(rgb(0xF0532D), 0.4));
        g.text(&self.at.1.clone(), Rect::new(r.x, y + 70.0, r.w, 20.0), Font::Small, t.soft, Align::Left);
    }

    fn paint_done(&mut self, g: &mut Gfx, mut r: Rect) {
        let t = self.ui.t;
        let low = r.take_bottom(38.0);
        let badge = Rect::new(r.x, r.y + 4.0, 44.0, 44.0);
        g.circle(badge.cx(), badge.cy(), 22.0, t.good.alpha(0.18));
        g.icon('\u{E73E}', badge.cx(), badge.cy(), Font::IconBig, t.good);
        r.take_top(62.0);
        let detail = if self.refused { "Celui de Windows garde sa place : tu peux changer d'avis dans Réglages." } else { "Pour commencer :" };
        self.title(g, &mut r, if self.update { "C'est à jour" } else { "C'est installé" }, detail);
        for (n, label, detail) in [
            ("1", if self.replaced() { "Ctrl+Maj+Échap" } else { "Le menu Démarrer" }, if self.replaced() { "Il s'ouvre à la place de celui de Windows." } else { "Tape « Gestionnaire », ou épingle-le à la barre des tâches." }),
            ("2", "La phrase du haut", "Elle dit ce qui ralentit le PC, s'il y a quelque chose."),
            ("3", "Clic droit sur un programme", "Fermer, mettre en pause, changer la priorité, voir où il est."),
        ] {
            let line = r.take_top(60.0);
            g.hline(line.x, line.y, line.w, t.line);
            g.circle(line.x + 15.0, line.cy(), 15.0, t.select);
            g.text(n, Rect::new(line.x, line.y, 30.0, line.h), Font::SmallStrong, t.accent, Align::Center);
            let x = line.x + 46.0;
            g.text(label, Rect::new(x, line.y + 10.0, line.w - 46.0, 20.0), Font::Strong, t.text, Align::Left);
            g.text(detail, Rect::new(x, line.y + 31.0, line.w - 46.0, 18.0), Font::Caption, t.soft, Align::Left);
        }
        g.hline(r.x, r.y, r.w, t.line);
        self.buttons(g, low, ("Ouvrir Gestionnaire", Tone::Accent), Some("Fermer"));
    }

    fn paint_remove(&mut self, g: &mut Gfx, mut r: Rect) {
        let t = self.ui.t;
        let low = r.take_bottom(38.0);
        self.title(g, &mut r, "Désinstaller Gestionnaire ?", "Rien d'autre n'est touché.");
        self.row(g, &mut r, "Effacer aussi mes réglages", "Thème, couleur, vue et tri.", FORGET, self.forget);
        g.hline(r.x, r.y, r.w, t.line);
        g.text("Celui de Windows reprend sa place.", Rect { y: r.y + 12.0, h: 18.0, ..r }, Font::Caption, t.faint, Align::Left);
        self.buttons(g, low, ("Désinstaller", Tone::Danger), Some("Annuler"));
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_end(&mut self, g: &mut Gfx, mut r: Rect, glyph: char, color: Color, title: &str, detail: &str, main: &str) {
        let t = self.ui.t;
        let low = r.take_bottom(38.0);
        r.take_top(r.h / 2.0 - 90.0);
        let badge = r.take_top(56.0);
        g.circle(badge.x + 28.0, badge.cy(), 28.0, color.alpha(0.18));
        g.icon(glyph, badge.x + 28.0, badge.cy(), Font::IconBig, color);
        r.take_top(18.0);
        g.text(title, r.take_top(34.0), Font::Big, t.text, Align::Left);
        r.take_top(4.0);
        let text: Vec<u16> = detail.encode_utf16().collect();
        g.paragraph(&text, r, Font::Body, t.soft, Align::Left);
        let other = matches!(self.page, Page::Failed(_)).then_some("Fermer");
        self.buttons(g, low, (main, Tone::Accent), other);
    }
}

fn plain(e: std::io::Error) -> String {
    let text = e.to_string();
    text.split(" (os error").next().unwrap_or(&text).to_owned()
}

/// Installe, puis prend ou rend la place de celui de Windows. `true` : refusé.
fn install(desktop: bool, mode: Mode, replace: bool, step: &dyn Fn(f32, &str)) -> Result<bool, String> {
    Spot::here().install(desktop, &mut |r, t| step(r * 0.7, t)).map_err(plain)?;
    let mut s = Settings::load();
    s.mode = mode;
    s.save().map_err(plain)?;
    crate::recorder::wake_up(&crate::base::Bases::here());
    // Déjà en place, la copie de Program Files est à rafraîchir aussi.
    if replace || Place::here().is_on() {
        step(0.85, "Windows te demande ton accord");
        return admin::replace(replace).map(|done| !done);
    }
    Ok(false)
}

fn remove(forget: bool) -> Result<bool, String> {
    if Place::here().is_on() && !admin::replace(false)? {
        return Err("Il remplace encore celui de Windows. Accepte la question de Windows pour lui rendre sa place, puis le retirer.".into());
    }
    crate::recorder::want(&crate::base::Bases::here(), false).map_err(plain)?;
    Spot::here().uninstall(forget).map_err(plain)?;
    Ok(false)
}

impl Screen for Setup {
    fn ui(&self) -> &Ui {
        &self.ui
    }

    fn redraw(&mut self) {
        self.ui.touch(Rect::new(0.0, 0.0, SIZE.0, SIZE.1));
    }

    fn restyle(&mut self) {
        let dark = match self.mode {
            Mode::Auto => theme::system_is_dark(),
            Mode::Dark => true,
            Mode::Light => false,
        };
        self.ui.t = Theme::new(dark, ACCENTS[3].1);
        self.asks.push(Ask::Theme);
        self.redraw();
    }

    fn paint(&mut self, g: &mut Gfx, _clip: Rect) -> bool {
        let all = Rect::new(0.0, 0.0, SIZE.0, SIZE.1);
        self.ui.begin(self.started.elapsed().as_secs_f64(), all);
        self.stops.clear();
        self.ui.enter(Area::Title, all);
        g.begin();
        g.fill(all, self.ui.t.base);
        self.paint_left(g);
        let mut r = all;
        r.take_left(LEFT);
        self.paint_caption(g, r);
        let mut r = r.inset(34.0, 0.0);
        r.take_top(50.0);
        r.take_bottom(28.0);
        match self.page.clone() {
            Page::Choose => self.paint_choose(g, r),
            Page::Working => self.paint_working(g, r),
            Page::Done => self.paint_done(g, r),
            Page::Remove => self.paint_remove(g, r),
            Page::Removed => self.paint_end(g, r, '\u{E73E}', self.ui.t.good, "Gestionnaire est désinstallé", "Celui de Windows est de retour.", "Fermer"),
            Page::Failed(e) => self.paint_end(g, r, '\u{E783}', self.ui.t.danger, "Ça n'a pas marché", &e, "Réessayer"),
        }
        if let Some((_, r)) = self.focus.and_then(|i| self.stops.get(i)) {
            g.outline(r.inset(-3.0, -3.0), 11.0, 2.0, self.ui.t.text.alpha(0.85));
        }
        let (x, y) = self.ui.mouse;
        self.ui.point(x, y);
        g.end()
    }

    /// Endroit par lequel on déplace la fenêtre.
    fn is_caption(&self, x: f32, y: f32) -> bool {
        (y < 46.0 || x < LEFT) && self.ui.at(x, y).is_none()
    }

    fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// Avance avec les nouvelles des fils d'arrière-plan.
    fn woken(&mut self) {
        self.wake.take();
        while let Ok(step) = self.rx.try_recv() {
            match step {
                Step::Seen(s) => self.seen = Some(s),
                Step::At(r, text) => self.at = (r, text),
                Step::End(Ok(refused)) => {
                    self.refused = refused;
                    self.show(if self.removing { Page::Removed } else { Page::Done });
                }
                Step::End(Err(e)) => {
                    crate::log(&format!("installation : {e}"));
                    self.show(Page::Failed(e));
                }
            }
            self.redraw();
        }
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
    }

    fn mouse_down(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        self.ui.pressed = self.ui.hot;
        self.focus = None;
        self.redraw();
    }

    fn mouse_up(&mut self, x: f32, y: f32) {
        self.ui.point(x, y);
        if let Some(act) = self.ui.pressed.take().filter(|a| self.ui.is_hot(a)) {
            self.press(act);
        }
        self.redraw();
    }

    fn let_go(&mut self) {
        if self.ui.pressed.take().is_some() {
            self.redraw();
        }
    }

    fn key(&mut self, vk: u16, _ctrl: bool, shift: bool) -> bool {
        let n = self.stops.len();
        match VIRTUAL_KEY(vk) {
            VK_TAB if n > 0 => {
                self.focus = Some(match self.focus {
                    None if shift => n - 1,
                    None => 0,
                    Some(i) => (i + if shift { n - 1 } else { 1 }) % n,
                });
            }
            VK_SPACE | VK_RETURN if self.focus.is_some() => {
                if let Some((act, _)) = self.focus.and_then(|i| self.stops.get(i)).copied() {
                    self.press(act);
                }
            }
            VK_RETURN => self.press(Act::Button(MAIN)),
            VK_ESCAPE if self.page != Page::Working => self.asks.push(Ask::Close),
            _ => return false,
        }
        self.redraw();
        true
    }

    /// Fermer pendant la copie laisserait une installation à moitié faite.
    fn is_busy(&self) -> bool {
        self.page == Page::Working
    }
}
