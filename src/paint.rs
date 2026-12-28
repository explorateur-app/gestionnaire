//! Dessin de la fenêtre et des pages.

use crate::after::{self, CALM, COUNT, THENS, Then, WHENS, When};
use crate::app::*;
use crate::format::{self, count, plural, size};
use crate::gfx::{Align, Color, Font, Gfx, Rect, Shade, rgb, rgba};
use crate::journal::{Cause, Fact, summary};
use crate::services::State;
use crate::settings::{SPEEDS, Sort, VIEWS, View};
use crate::theme::{ACCENTS, Mode, system_accent};
use crate::ui::{Act, Area, Cursor, Tone, Ui};
use crate::watch::{Group, Kind, Load, Proc, Snap, Top};
use std::path::Path;

pub const SIDE: f32 = 212.0;
pub const TOP: f32 = 40.0;
const BAR: f32 = 68.0;
const PAD: f32 = 28.0;
/// Au-delà, les lignes deviennent trop longues à suivre des yeux.
const WIDEST: f32 = 980.0;
/// Haut de la page Programmes : titre, tuiles, puis titres des colonnes.
const HEAD: f32 = 90.0;
const TILES: f32 = 76.0;
const COLUMNS: f32 = 42.0;

const COLS: [(Sort, &str, f32); 4] = [(Sort::Cpu, "Processeur", 92.0), (Sort::Memory, "Mémoire", 88.0), (Sort::Files, "Fichiers", 92.0), (Sort::Gpu, "Graphique", 88.0)];
const PID: f32 = 68.0;

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn height(l: &Line) -> f32 {
    match l.what {
        What::Kind(..) => 38.0,
        What::Group(_) => 38.0,
        What::Proc(..) => 30.0,
    }
}

/// Place d'une ligne dans la liste entière.
pub fn line_place(app: &App, line: usize) -> (f32, f32) {
    let y = app.lines[..line].iter().map(height).sum();
    (y, app.lines.get(line).map_or(0.0, height))
}

pub fn percent(v: f32) -> String {
    let p = v * 100.0;
    if p > 0.0 && p < 9.95 { format!("{:.1} %", p.max(0.1)).replace('.', ",") } else { format!("{p:.0} %") }
}

/// Débit : rien en dessous de 1 Ko/s.
fn rate(bytes: f64) -> String {
    if bytes < 1024.0 { "0".into() } else { format!("{}/s", size(bytes as u64)) }
}

/// Débit d'un réseau, dans l'unité des abonnements.
fn bits(bytes: f64) -> String {
    let v = bytes * 8.0;
    match v {
        ..1e3 => "0 Kbit/s".into(),
        ..1e6 => format!("{:.0} Kbit/s", v / 1e3),
        ..1e7 => format!("{:.1} Mbit/s", v / 1e6).replace('.', ","),
        ..1e9 => format!("{:.0} Mbit/s", v / 1e6),
        _ => format!("{:.1} Gbit/s", v / 1e9).replace('.', ","),
    }
}

fn uptime() -> String {
    let s = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
    match (s / 86_400, s / 3600 % 24, s / 60 % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m:02}"),
        (d, h, _) => format!("{d} j {h} h"),
    }
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::App => "Applications ouvertes",
        Kind::Back => "En arrière-plan",
        Kind::Windows => "Windows",
    }
}

/// Une courbe : ses valeurs entre 0 et 1, et sa couleur.
struct Trace {
    points: Vec<(f64, f32)>,
    color: Color,
}

impl App {
    /// Panneau qui porte la page.
    fn panel(&self) -> Rect {
        Rect::new(SIDE, TOP, self.size.0 - SIDE - 10.0, self.size.1 - TOP - 10.0)
    }

    pub fn paint_at(&mut self, g: &mut Gfx, clip: Rect, now: f64) -> bool {
        self.icons.poll(g);
        self.ui.begin(now, clip);
        g.begin();
        g.push_clip(clip);
        g.fill(clip, self.ui.t.base);
        self.paint_side(g);
        self.paint_page(g);
        self.paint_float(g);
        self.paint_buttons(g);
        g.pop_clip();
        let (x, y) = self.ui.mouse;
        self.ui.point(x, y);
        g.end()
    }

    fn paint_buttons(&mut self, g: &mut Gfx) {
        let area = Rect::new(self.size.0 - 138.0, 0.0, 138.0, 34.0);
        if !self.ui.enter(Area::Title, area) {
            return;
        }
        let t = self.ui.t;
        let middle = if self.maximized { '\u{E923}' } else { '\u{E922}' };
        for (i, (glyph, act)) in [('\u{E921}', Act::Minimize), (middle, Act::Maximize), ('\u{E8BB}', Act::Close)].into_iter().enumerate() {
            let r = Rect::new(area.x + 46.0 * i as f32, 0.0, 46.0, 34.0);
            self.ui.zone(r, act);
            let glow = self.ui.glow(&act, r);
            let (back, front) = if act == Act::Close { (rgb(0xe81123), t.soft.mix(rgb(0xffffff), glow)) } else { (t.press, t.soft.mix(t.text, glow)) };
            g.fill(r, back.alpha(glow));
            g.icon(glyph, r.cx(), r.cy(), Font::IconTiny, front.alpha(if self.active { 1.0 } else { 0.55 }));
        }
    }

    // ------------------------------------------------ colonne de gauche

    fn paint_side(&mut self, g: &mut Gfx) {
        let area = Rect::new(0.0, 0.0, SIDE, self.size.1);
        if !self.ui.enter(Area::Side, area) {
            return;
        }
        let t = self.ui.t;
        mark(g, Rect::new(16.0, 11.0, 22.0, 22.0));
        g.text("Gestionnaire", Rect::new(47.0, 8.0, 150.0, 28.0), Font::Strong, t.text, Align::Left);
        let mut y = TOP + 8.0;
        for (i, (tab, label, glyph)) in TABS.into_iter().enumerate() {
            // Les réglages se tiennent à part.
            y += if tab == Tab::Settings { 10.0 } else { 0.0 };
            let r = Rect::new(8.0, y, SIDE - 18.0, 38.0);
            let act = Act::Tab(i as u8);
            let on = self.tab == tab;
            self.ui.zone(r, act);
            let glow = self.ui.glow(&act, r);
            let v = self.ui.ease(("page", i), on as u8 as f32, on as u8 as f32, 22.0, r);
            g.round(r, 9.0, t.hover.alpha(glow * (1.0 - v)));
            g.round(r, 9.0, t.select.alpha(v));
            g.icon(glyph, r.x + 20.0, r.cy(), Font::Icon, t.soft.mix(t.accent, v));
            g.text(label, Rect::new(r.x + 42.0, r.y, r.w - 50.0, r.h), if on { Font::Strong } else { Font::Body }, t.soft.mix(t.text, v.max(glow)), Align::Left);
            y += 41.0;
        }
        let Some(s) = self.snap.as_ref().map(|s| (s.cpu, s.memory.ratio(), s.disk())) else { return };
        if self.vigil.is_some() {
            self.paint_vigil(g, Rect::new(10.0, y + 10.0, SIDE - 22.0, 82.0));
            y += 92.0;
        }
        // Les courbes restent sous les yeux quand la page n'est pas celle des programmes.
        if self.tab != Tab::Programs && self.tab != Tab::Performance && self.size.1 - y > 190.0 {
            let mut y = self.size.1 - 14.0 - 54.0 * 3.0;
            for (label, value, ratio) in [("Processeur", percent(s.0), s.0), ("Mémoire", percent(s.1), s.1), ("Disque", percent(s.2), s.2)] {
                let r = Rect::new(18.0, y, SIDE - 38.0, 44.0);
                let hot = ratio > 0.9;
                g.text(label, Rect { h: 20.0, ..r }, Font::SmallStrong, t.soft, Align::Left);
                g.text(&value, Rect { h: 20.0, ..r }, Font::Caption, if hot { t.warn } else { t.faint }, Align::Right);
                let c = if hot { t.warn } else { t.accent };
                self.ui.meter(g, Rect::new(r.x, r.y + 25.0, r.w, 5.0), ratio.max(0.01), c.alpha(0.75), c);
                y += 54.0;
            }
        } else {
            let line = Rect::new(18.0, self.size.1 - 34.0, SIDE - 38.0, 20.0);
            g.text(&format!("Allumé depuis {}", uptime()), line, Font::Caption, t.faint, Align::Left);
        }
    }

    /// Le programme dont on attend la fin, et ce qui se passera après.
    fn paint_vigil(&mut self, g: &mut Gfx, r: Rect) {
        let t = self.ui.t;
        let Some(v) = &self.vigil else { return };
        let after = match v.wish.then {
            Then::Tell => "puis je te préviens",
            Then::Sleep => "puis je mets le PC en veille",
            Then::Off => "puis j'éteins le PC",
        };
        let calm = v.calm(self.ui.now);
        let state = match v.wish.when {
            When::Quiet if !v.worked => "Il n'a pas encore commencé".to_owned(),
            When::Quiet if calm >= 5.0 => format!("Calme depuis {calm:.0} s sur {CALM:.0}"),
            _ => after.to_owned(),
        };
        let title = v.wish.title.clone();
        g.round(r, 10.0, t.accent.alpha(0.12));
        g.outline(r, 10.0, 1.0, t.accent.alpha(0.45));
        let inner = r.inset(12.0, 9.0);
        g.text("J'attends la fin de", Rect { h: 18.0, w: inner.w - 24.0, ..inner }, Font::Caption, t.soft, Align::Left);
        g.text(&title, Rect { y: inner.y + 19.0, h: 21.0, ..inner }, Font::SmallStrong, t.text, Align::Left);
        g.text(&state, Rect { y: inner.y + 42.0, h: 18.0, ..inner }, Font::Caption, t.accent, Align::Left);
        self.ui.icon_button(g, Rect::new(r.right() - 30.0, r.y + 5.0, 24.0, 24.0), '\u{E8BB}', Act::Button(CANCEL), true, false);
    }

    // ------------------------------------------------ page

    fn paint_page(&mut self, g: &mut Gfx) {
        let panel = self.panel();
        if !self.ui.enter(Area::Page, panel) {
            return;
        }
        let t = self.ui.t;
        g.round(panel, 12.0, t.card);
        g.outline(panel, 12.0, 1.0, t.line);
        let (title, detail, warn) = self.head();
        let top = match self.tab {
            Tab::Programs => HEAD + TILES + COLUMNS,
            Tab::Services => 126.0,
            _ => HEAD,
        };
        let mut body = Rect::new(panel.x + 1.0, panel.y + top, panel.w - 2.0, panel.h - top - 1.0);
        if self.has_bar() {
            body.h -= BAR;
        }
        self.body = if self.tab == Tab::Programs { body } else { Rect::default() };
        let tab = self.tab as usize;
        let most = (self.extent.1 - body.h).max(0.0);
        self.scroll[tab] = self.scroll[tab].min(most);
        let at = self.ui.ease("défilement", self.scroll[tab], self.scroll[tab], 24.0, panel);
        let w = (body.w - 2.0 * PAD).min(WIDEST);
        let x = body.x + (body.w - w) / 2.0;
        g.push_clip(body);
        let from = body.y - g.snap(at);
        let area = Rect::new(x, from + 2.0, w, body.h);
        let end = match self.tab {
            Tab::Programs => self.paint_programs(g, area),
            Tab::Performance => self.paint_performance(g, area),
            Tab::Journal => self.paint_journal(g, area),
            Tab::Startup => self.paint_startup(g, area),
            Tab::Services => self.paint_services(g, area),
            Tab::Settings => self.paint_settings(g, area),
        };
        g.pop_clip();
        let whole = end - from + 22.0;
        if self.extent != (body.h, whole) {
            self.extent = (body.h, whole);
            // La hauteur vient de changer : la place de la barre aussi.
            if self.scroll[tab] > (whole - body.h).max(0.0) {
                self.ui.touch(panel);
            }
        }
        self.ui.scrollbar(g, body.inset(0.0, 2.0), at, whole);

        // Par-dessus les lignes qui défilent.
        self.ui.zone(Rect { h: top, ..panel }, Act::Wall);
        let mut line = Rect::new(x, panel.y + 24.0, w, 34.0);
        self.paint_actions(g, &mut line);
        g.text(title, line, Font::Big, t.text, Align::Left);
        let mut low = Rect::new(x, panel.y + 58.0, w, 20.0);
        if warn {
            let i = low.take_left(20.0);
            g.icon('\u{E7BA}', i.x + 7.0, i.cy(), Font::IconSmall, t.warn);
        }
        g.text(&detail, low, Font::Small, if warn { t.warn } else { t.soft }, Align::Left);
        match self.tab {
            Tab::Programs => {
                self.paint_tiles(g, Rect::new(x, panel.y + HEAD, w, TILES - 10.0));
                self.paint_columns(g, Rect::new(x, panel.y + HEAD + TILES, w, COLUMNS));
                g.hline(body.x, body.y, body.w, t.line);
            }
            Tab::Services => {
                let mut x = x;
                for (i, label) in ["Tous", "Sans ceux de Microsoft"].into_iter().enumerate() {
                    x += self.ui.chip(g, x, panel.y + 88.0, label, None, Act::Chip(i as u8), self.s.others == (i == 1)) + 8.0;
                }
            }
            _ => {}
        }
        if at > 1.0 {
            g.hline(body.x, body.y, body.w, t.line);
        }
    }

    /// Titre, phrase en dessous, et si elle est inquiétante.
    fn head(&self) -> (&'static str, String, bool) {
        match self.tab {
            Tab::Programs => {
                let (text, bad) = self.verdict();
                ("Programmes", text, bad)
            }
            Tab::Performance => ("Performances", "Passe la souris sur une courbe pour voir qui a causé un pic.".into(), false),
            Tab::Journal => ("Boîte noire", self.facts.as_deref().map_or(String::new(), summary), false),
            Tab::Startup => {
                let on: Vec<_> = self.startup.iter().flatten().filter(|e| e.on).collect();
                let memory: u64 = on.iter().map(|e| e.memory).sum();
                let detail = match on.len() {
                    0 => "Rien ne se lance avec Windows.".into(),
                    n if memory > 0 => format!("{} avec Windows et prennent {} de mémoire en ce moment.", plural(n, "programme se lance", "programmes se lancent"), size(memory)),
                    n => format!("{} avec Windows.", plural(n, "programme se lance", "programmes se lancent")),
                };
                ("Démarrage", detail, false)
            }
            Tab::Services => {
                let all = self.services.as_deref().unwrap_or_default();
                let on = all.iter().filter(|s| s.state == State::On).count();
                ("Services", if all.is_empty() { String::new() } else { format!("{on} tournent, sur {}. Un doute ? Laisse-le tranquille.", count(all.len() as u64)) }, false)
            }
            Tab::Settings => ("Réglages", "Enregistrés tout de suite.".into(), false),
        }
    }

    /// Recherche et boutons, à droite du titre.
    fn paint_actions(&mut self, g: &mut Gfx, line: &mut Rect) {
        let t = self.ui.t;
        if self.tab == Tab::Performance {
            let mut x = line.right();
            for (i, (label, _)) in SPANS.iter().enumerate().rev() {
                x -= Ui::chip_width(g, label, false);
                self.ui.chip(g, x, line.cy() - 13.0, label, None, Act::Chip(i as u8), self.span == i);
                x -= 8.0;
            }
            return;
        }
        if self.tab == Tab::Journal {
            let mut x = line.right();
            for (i, label) in ["Tout", "Ralentissements", "Erreurs"].into_iter().enumerate().rev() {
                x -= Ui::chip_width(g, label, false);
                self.ui.chip(g, x, line.cy() - 13.0, label, None, Act::Chip(i as u8), self.facet == i as u8);
                x -= 8.0;
            }
            return;
        }
        if self.tab == Tab::Programs {
            let r = line.take_right(self.ui.button_width(g, Some('\u{E710}'), "Nouvelle tâche"));
            line.take_right(10.0);
            self.ui.button(g, Rect { y: r.y + 1.0, h: 33.0, ..r }, Some('\u{E710}'), "Nouvelle tâche", Act::Button(RUN), Tone::Plain);
        }
        if !matches!(self.tab, Tab::Programs | Tab::Services) {
            return;
        }
        let r = line.take_right(200.0);
        line.take_right(12.0);
        let r = Rect { y: r.y + 1.0, h: 33.0, ..r };
        self.ui.zone(r, Act::Field);
        let on = !self.query.is_empty();
        g.round(r, 8.0, t.field);
        g.outline(r, 8.0, 1.0, if on { t.accent.alpha(0.8) } else { t.line });
        g.icon('\u{E721}', r.x + 18.0, r.cy(), Font::IconSmall, if on { t.accent } else { t.faint });
        let mut inner = Rect::new(r.x + 34.0, r.y, r.w - 40.0, r.h);
        if on {
            let x = inner.take_right(26.0);
            self.ui.icon_button(g, x.centered(24.0, 24.0), '\u{E8BB}', Act::Button(CLEAR), true, false);
            self.paint_input(g, inner, &self.query.clone(), Font::Small);
        } else {
            g.text("Tape pour chercher", inner, Font::Small, t.faint, Align::Left);
        }
    }

    /// Texte en cours de frappe : la fin reste visible, suivie du curseur.
    fn paint_input(&mut self, g: &mut Gfx, r: Rect, text: &str, font: Font) {
        let t = self.ui.t;
        let w = g.width(text, font);
        g.push_clip(r);
        let x = r.x - (w + 6.0 - r.w).max(0.0);
        g.text(text, Rect { x, w: w + 4.0, ..r }, font, t.text, Align::Left);
        g.fill(Rect::new(g.snap(x + w + 1.0), r.cy() - 8.0, 1.5, 16.0), t.accent);
        g.pop_clip();
    }

    // ------------------------------------------------ éléments communs

    fn card(&self, g: &Gfx, r: Rect) {
        let t = self.ui.t;
        if self.ui.shows(r) {
            g.round(r, 12.0, t.field);
            g.outline(r, 12.0, 1.0, t.line);
        }
    }

    /// Ligne d'une liste : le fond au survol, et le trait qui la sépare de la précédente.
    fn row_back(&mut self, g: &Gfx, r: Rect, act: Act, first: bool, live: bool) {
        let t = self.ui.t;
        if live {
            self.ui.zone_as(r, act, Cursor::Hand);
            let glow = self.ui.glow(&act, r);
            g.round(r.inset(4.0, 2.0), 8.0, t.hover.alpha(glow));
        }
        if !first {
            g.hline(r.x + 16.0, r.y, r.w - 32.0, t.line);
        }
    }

    /// Deux lignes de texte, l'une sous l'autre.
    fn two_lines(&self, g: &mut Gfx, r: Rect, title: &str, detail: &str, color: Color) {
        let t = self.ui.t;
        if detail.is_empty() {
            return g.text(title, r, Font::Strong, t.text, Align::Left);
        }
        let y = r.cy() - 19.0;
        g.text(title, Rect { y, h: 20.0, ..r }, Font::Strong, t.text, Align::Left);
        g.text(detail, Rect { y: y + 20.0, h: 18.0, ..r }, Font::Caption, color, Align::Left);
    }

    /// Icône d'un programme ; s'il n'en a pas, une pastille avec son initiale.
    fn badge_icon(&mut self, g: &mut Gfx, x: f32, y: f32, px: f32, group: &Group) {
        const COLORS: [u32; 7] = [0x45B8FF, 0x8B9BFF, 0x3DD6A3, 0xFF7AB8, 0xBD93FF, 0xFF7D6B, 0x5FC9D8];
        let r = g.snap_rect(Rect::new(x, y - px / 2.0, px, px));
        if let Some(img) = group.path.as_deref().and_then(|p| self.icons.get(p, g.px(px))) {
            return g.draw(img, r, 1.0);
        }
        let t = self.ui.t;
        let font = if px < 26.0 { Font::Caption } else { Font::Strong };
        if group.kind == Kind::Windows {
            g.round(r, px * 0.26, t.press);
            return g.icon('\u{E770}', r.cx(), r.cy(), if px < 26.0 { Font::IconTiny } else { Font::Icon }, t.soft);
        }
        let c = t.tint(COLORS[group.title.bytes().map(usize::from).sum::<usize>() % COLORS.len()]);
        g.round(r, px * 0.26, c.alpha(0.22));
        let first: String = group.title.chars().next().into_iter().flat_map(char::to_uppercase).collect();
        g.text(&first, r, font, c, Align::Center);
    }

    /// Icône d'un programme, telle que Windows la montre.
    fn file_icon(&mut self, g: &mut Gfx, x: f32, y: f32, px: f32, path: Option<&Path>, fallback: char) {
        let r = g.snap_rect(Rect::new(x, y - px / 2.0, px, px));
        match path.and_then(|p| self.icons.get(p, g.px(px))) {
            Some(img) => g.draw(img, r, 1.0),
            None => g.icon(fallback, r.cx(), r.cy(), if px < 20.0 { Font::IconSmall } else { Font::Icon }, self.ui.t.faint),
        }
    }

    /// Page vide ou en attente : un symbole et une phrase.
    fn empty(&mut self, g: &mut Gfx, r: Rect, glyph: char, title: &str, detail: &str) -> f32 {
        let t = self.ui.t;
        let y = r.y + (self.extent.0.max(300.0) * 0.5 - 100.0).max(20.0);
        g.circle(r.cx(), y + 32.0, 32.0, t.accent.alpha(0.15));
        g.icon(glyph, r.cx(), y + 32.0, Font::IconBig, t.accent);
        g.text(title, Rect::new(r.x, y + 82.0, r.w, 32.0), Font::Big, t.text, Align::Center);
        g.text(detail, Rect::new(r.x, y + 118.0, r.w, 24.0), Font::Body, t.soft, Align::Center);
        y + 150.0
    }

    // ------------------------------------------------ courbes

    /// Valeurs du passé sur la durée demandée, tirées de chaque point par `f`.
    fn trace(&self, span: f64, color: Color, f: impl Fn(&crate::watch::Point) -> f32) -> Trace {
        let from = self.past.now() - span;
        let first = self.past.points.partition_point(|p| p.time < from).saturating_sub(1);
        Trace { points: self.past.points.iter().skip(first).map(|p| (p.time, f(p).clamp(0.0, 1.0))).collect(), color }
    }

    fn paint_trace(&self, g: &Gfx, r: Rect, span: f64, trace: &Trace, width: f32, fill: f32) {
        let now = self.past.now();
        // Pas plus d'un point par pixel : au-delà, le plus haut du pixel suffit.
        let mut points: Vec<(f32, f32)> = Vec::with_capacity(trace.points.len().min(r.w as usize + 2));
        for (time, v) in &trace.points {
            let (x, y) = (r.right() - ((now - time) / span) as f32 * r.w, r.bottom() - v * (r.h - width) - width / 2.0);
            match points.last_mut() {
                Some(last) if x - last.0 < 0.8 => last.1 = last.1.min(y),
                _ => points.push((x, y)),
            }
        }
        g.push_clip(r);
        g.curve(&points, r.bottom(), width, trace.color, trace.color.alpha(fill));
        g.pop_clip();
    }

    fn res_trace(&self, span: f64, res: Res, color: Color) -> Trace {
        // Un réseau n'a pas de maximum utile : l'échelle suit son plus haut récent.
        let most = self.net_scale(span, res);
        self.trace(span, color, move |p| match res {
            Res::Cpu => p.cpu,
            Res::Memory => p.memory,
            Res::Disk(i) => p.disks.iter().find(|d| d.0 == i).map_or(0.0, |d| d.1),
            Res::Net(i) => p.nets.iter().find(|n| n.0 == i).map_or(0.0, |n| (n.1 / most) as f32),
            Res::Gpu(i) => p.gpus.iter().find(|g| g.0 == i).map_or(0.0, |g| g.1),
        })
    }

    /// Haut de l'échelle d'un réseau, en octets par seconde : une valeur ronde.
    fn net_scale(&self, span: f64, res: Res) -> f64 {
        let Res::Net(id) = res else { return 1.0 };
        let from = self.past.now() - span;
        let most = self.past.points.iter().filter(|p| p.time >= from).flat_map(|p| &p.nets).filter(|n| n.0 == id).fold(0.0f64, |m, n| m.max(n.1).max(n.2)) * 8.0;
        let steps = [1e5, 5e5, 1e6, 5e6, 1e7, 2.5e7, 5e7, 1e8, 2.5e8, 5e8, 1e9, 2.5e9, 5e9, 1e10];
        steps.into_iter().find(|s| *s >= most).unwrap_or(1e11) / 8.0
    }

    fn color(&self, res: Res) -> Color {
        let t = self.ui.t;
        match res {
            Res::Cpu => t.accent,
            Res::Memory => t.tint(0x8B9BFF),
            Res::Disk(_) => t.tint(0x3DD6A3),
            Res::Net(_) => t.tint(0x45B8FF),
            Res::Gpu(_) => t.tint(0xFF7AB8),
        }
    }

    // ------------------------------------------------ programmes

    /// Les quatre ressources, d'un coup d'œil. Un clic ouvre le détail.
    fn paint_tiles(&mut self, g: &mut Gfx, r: Rect) {
        let t = self.ui.t;
        let (gap, n) = (10.0, 4);
        let w = (r.w - gap * (n - 1) as f32) / n as f32;
        let Some(s) = &self.snap else { return };
        let all = resources(s);
        let worst = |f: &dyn Fn(&Res) -> Option<f32>| all.iter().enumerate().filter_map(|(i, r)| Some((i, *r, f(r)?))).max_by(|a, b| a.2.total_cmp(&b.2));
        let disk = worst(&|r| if let Res::Disk(i) = r { s.disks.iter().find(|d| d.index == *i).map(|d| d.busy) } else { None });
        let gpu = worst(&|r| if let Res::Gpu(i) = r { s.gpus.iter().find(|g| g.id == *i).map(|g| g.busy) } else { None });
        let mut tiles = vec![(0, Res::Cpu, "Processeur", percent(s.cpu), s.cpu), (1, Res::Memory, "Mémoire", percent(s.memory.ratio()), s.memory.ratio())];
        tiles.extend(disk.map(|(i, r, v)| (i, r, "Disque", percent(v), v)));
        tiles.extend(gpu.map(|(i, r, v)| (i, r, "Graphique", percent(v), v)));
        for (k, (i, res, label, value, ratio)) in tiles.into_iter().enumerate() {
            let b = Rect::new(r.x + (w + gap) * k as f32, r.y, w, r.h);
            let act = Act::Tile(i as u8);
            self.ui.zone_as(b, act, Cursor::Hand);
            let glow = self.ui.glow(&act, b);
            let c = if ratio > 0.9 { t.warn } else { self.color(res) };
            g.round(b, 10.0, t.field.mix(t.press, glow));
            g.push_clip(b.inset(1.0, 1.0));
            let area = Rect::new(b.x, b.y + 22.0, b.w, b.h - 22.0);
            let trace = if matches!(res, Res::Disk(_)) {
                self.trace(60.0, c, |p| p.disks.iter().fold(0.0, |m, d| m.max(d.1)))
            } else {
                self.res_trace(60.0, res, c)
            };
            self.paint_trace(g, area, 60.0, &trace, 1.6, 0.16);
            g.pop_clip();
            g.outline(b, 10.0, 1.0, t.line);
            g.text(label, Rect::new(b.x + 12.0, b.y + 7.0, b.w - 24.0, 18.0), Font::Small, t.soft, Align::Left);
            g.text(&value, Rect::new(b.x + 12.0, b.y + 5.0, b.w - 24.0, 22.0), Font::Title, if ratio > 0.9 { t.warn } else { t.text }, Align::Right);
        }
    }

    /// Largeur du nom, puis place de chaque colonne.
    fn columns(&self, r: Rect) -> (Rect, Vec<(Sort, &'static str, Rect)>, Rect) {
        let mut r = r;
        r.take_right(6.0);
        let mut cells: Vec<_> = COLS.iter().rev().map(|(s, l, w)| (*s, *l, r.take_right(*w))).collect();
        cells.reverse();
        let pid = r.take_right(if self.s.view == View::Flat { PID } else { 0.0 });
        (r, cells, pid)
    }

    fn paint_columns(&mut self, g: &mut Gfx, r: Rect) {
        let t = self.ui.t;
        let (name, cells, pid) = self.columns(r);
        let mut x = name.x;
        for (i, (label, view)) in ["Par genre", "Ensemble", "Processus"].into_iter().zip(VIEWS).enumerate() {
            x += self.ui.chip(g, x, r.y + 5.0, label, None, Act::Chip(i as u8), self.s.view == view) + 7.0;
        }
        let mut heads: Vec<(usize, &str, Rect)> = cells.into_iter().enumerate().map(|(i, (_, l, c))| (i + 1, l, c)).collect();
        // Le nom se trie aussi, s'il reste de la place après les pastilles.
        if name.right() - x > 70.0 {
            heads.push((0, "Nom", Rect::new(x + 4.0, r.y, 62.0, r.h)));
        }
        for (i, label, c) in heads {
            let act = Act::Sort(i as u8);
            let on = self.s.sort == crate::settings::SORTS[i];
            let z = Rect::new(c.x, r.y + 5.0, c.w, 27.0);
            self.ui.zone_as(z, act, Cursor::Hand);
            let glow = self.ui.glow(&act, z);
            g.round(z.inset(2.0, 0.0), 7.0, t.hover.alpha(glow));
            let mut inner = z.inset(8.0, 0.0);
            if on {
                let a = inner.take_right(12.0);
                g.icon(if self.s.up { '\u{E70E}' } else { '\u{E70D}' }, a.x + 6.0, a.cy(), Font::IconTiny, t.accent);
            }
            g.text(label, inner, if on { Font::SmallStrong } else { Font::Small }, if on { t.text } else { t.soft }, Align::Right);
        }
        if pid.w > 0.0 {
            g.text("PID", Rect::new(pid.x, r.y + 5.0, pid.w - 8.0, 27.0), Font::Small, t.soft, Align::Right);
        }
    }

    fn paint_programs(&mut self, g: &mut Gfx, r: Rect) -> f32 {
        let Some(snap) = self.snap.take() else { return r.y };
        let lines = std::mem::take(&mut self.lines);
        let mut y = r.y + 2.0;
        if lines.is_empty() {
            let text = format!("Aucun programme ne contient « {} ».", self.query);
            y = self.empty(g, r, '\u{E721}', "Rien trouvé", &text);
        }
        for l in &lines {
            let line = Rect::new(r.x, y, r.w, height(l));
            y += line.h;
            if !self.ui.shows(line) || line.bottom() < self.body.y || line.y > self.body.bottom() {
                continue;
            }
            match l.what {
                What::Kind(k, n) => {
                    let t = self.ui.t;
                    let w = g.width(kind_name(k), Font::Title);
                    g.text(kind_name(k), Rect::new(line.x + 4.0, line.y + 6.0, w + 4.0, 28.0), Font::Title, t.text, Align::Left);
                    g.text(&count(n as u64), Rect::new(line.x + w + 14.0, line.y + 7.0, 60.0, 28.0), Font::Small, t.faint, Align::Left);
                }
                What::Group(i) => self.paint_group(g, line, l.id, &snap.groups[i], &snap),
                What::Proc(i, p) => self.paint_proc(g, line, l.id, &snap.groups[i], &snap.groups[i].members[p], &snap),
            }
        }
        self.lines = lines;
        self.snap = Some(snap);
        y
    }

    /// Fond d'une ligne vivante, selon qu'elle est survolée ou choisie.
    fn live_back(&mut self, g: &Gfx, r: Rect, id: usize) {
        let t = self.ui.t;
        let act = Act::Row(id);
        self.ui.zone(r, act);
        let glow = self.ui.glow(&act, r);
        let b = r.inset(0.0, 1.0);
        if self.pick == Some(id) {
            g.round(b, 7.0, t.select);
        } else if glow > 0.0 {
            g.round(b, 7.0, t.hover.alpha(glow));
        }
    }

    fn paint_cells(&mut self, g: &mut Gfx, r: Rect, load: &Load, strong: bool, snap: &Snap) {
        let t = self.ui.t;
        let (_, cells, _) = self.columns(r);
        let heat = |v: f32| v.clamp(0.0, 1.0).sqrt();
        for (sort, _, c) in cells {
            let (text, v) = match sort {
                Sort::Cpu => (if load.cpu < 0.0005 { "0".into() } else { percent(load.cpu) }, heat(load.cpu * 1.6)),
                Sort::Memory => (size(load.memory), heat(load.memory as f32 / snap.memory.total.max(1) as f32 * 3.0) - 0.14),
                Sort::Files => (if load.disk < 1024.0 { "0".into() } else { rate(load.disk) }, heat((load.disk / 2e8) as f32)),
                _ => (if load.gpu < 0.0005 { "0".into() } else { percent(load.gpu) }, heat(load.gpu)),
            };
            // Plus c'est chaud, plus ça prend.
            if v > 0.1 {
                g.round(c.inset(2.0, 3.0), 6.0, t.accent.mix(t.danger, (v - 0.6).max(0.0)).alpha(0.06 + 0.42 * v));
            }
            let quiet = text == "0";
            g.text(&text, c.inset(9.0, 0.0), if strong && !quiet { Font::SmallStrong } else { Font::Small }, if quiet { t.faint.alpha(0.6) } else { t.text }, Align::Right);
        }
    }

    /// Étiquette au bout du nom : « En pause », « Ne répond plus ».
    fn badge(&self, g: &mut Gfx, x: f32, y: f32, text: &str, c: Color) -> f32 {
        let w = g.width(text, Font::Caption) + 14.0;
        g.round(Rect::new(x, y - 9.0, w, 18.0), 9.0, c.alpha(0.16));
        g.text(text, Rect::new(x + 7.0, y - 9.0, w, 18.0), Font::Caption, c, Align::Left);
        w
    }

    fn paint_group(&mut self, g: &mut Gfx, r: Rect, id: usize, group: &Group, snap: &Snap) {
        let t = self.ui.t;
        self.live_back(g, r, id);
        let (name, _, _) = self.columns(r);
        let mut n = name;
        let arrow = n.take_left(26.0);
        if group.members.len() > 1 {
            let act = Act::Twist(id);
            let z = Rect::new(arrow.x + 2.0, r.y + 7.0, 24.0, 24.0);
            self.ui.zone(z, act);
            let glow = self.ui.glow(&act, z);
            g.round(z, 6.0, t.press.alpha(glow));
            g.icon(if self.open.contains(&id) { '\u{E70D}' } else { '\u{E76C}' }, z.cx(), z.cy(), Font::IconTiny, t.soft.mix(t.text, glow));
        }
        let icon = n.take_left(32.0);
        self.badge_icon(g, icon.x + 2.0, r.cy(), 20.0, group);
        n.take_right(10.0);
        let awaited = self.vigil.as_ref().is_some_and(|v| v.is_about(group));
        let tail = if group.hung { Some(("Ne répond plus", t.danger)) } else if awaited { Some(("Attendu", t.accent)) } else if group.suspended() { Some(("En pause", t.soft)) } else { None };
        let room = n.w - tail.map_or(0.0, |(l, _)| g.width(l, Font::Caption) + 22.0) - if group.members.len() > 1 { 34.0 } else { 0.0 };
        let w = g.width(&group.title, Font::Body).min(room);
        g.text(&group.title, Rect { w: w + 2.0, ..n }, Font::Body, t.text, Align::Left);
        let mut x = n.x + w + 8.0;
        if group.members.len() > 1 {
            let c = group.members.len().to_string();
            g.text(&c, Rect::new(x, r.y + 0.5, 30.0, r.h), Font::Caption, t.faint, Align::Left);
            x += g.width(&c, Font::Caption) + 8.0;
        }
        if let Some((label, c)) = tail {
            self.badge(g, x, r.cy(), label, c);
        }
        self.paint_cells(g, r, &group.calm, true, snap);
    }

    fn paint_proc(&mut self, g: &mut Gfx, r: Rect, id: usize, group: &Group, p: &Proc, snap: &Snap) {
        let t = self.ui.t;
        self.live_back(g, r, id);
        let (mut n, _, pid) = self.columns(r);
        let flat = self.s.view == View::Flat;
        if flat {
            let i = n.take_left(32.0);
            self.badge_icon(g, i.x + 6.0, r.cy(), 16.0, group);
            g.text(&p.at.pid.to_string(), pid.inset(8.0, 0.0), Font::Small, t.soft, Align::Right);
        } else {
            n.take_left(60.0);
            g.vline(r.x + 14.0, r.y, r.h, t.line);
        }
        n.take_right(10.0);
        let w = g.width(&p.name, Font::Small).min(n.w);
        let main = if p.role.is_empty() || flat { &p.name } else { &p.role };
        let mw = g.width(main, Font::Small).min(n.w - if p.suspended { 70.0 } else { 0.0 });
        g.text(main, Rect { w: mw + 2.0, ..n }, Font::Small, t.text, Align::Left);
        let mut x = n.x + mw + 10.0;
        if p.suspended {
            x += self.badge(g, x, r.cy(), "En pause", t.soft) + 8.0;
        }
        // Le rôle d'abord ; le nom du fichier, plus technique, à côté.
        let side = if flat { p.role.clone() } else if p.role.is_empty() { format!("PID {}", p.at.pid) } else if w + 60.0 < n.right() - x { format!("{}, PID {}", p.name, p.at.pid) } else { p.at.pid.to_string() };
        if n.right() - x > 40.0 {
            g.text(&side, Rect { x, w: n.right() - x, ..n }, Font::Caption, t.faint, Align::Left);
        }
        self.paint_cells(g, r, &p.calm, false, snap);
    }

    // ------------------------------------------------ performances

    fn res_card(&self, res: Res, s: &Snap) -> (String, String) {
        match res {
            Res::Cpu => ("Processeur".into(), percent(s.cpu)),
            Res::Memory => ("Mémoire".into(), percent(s.memory.ratio())),
            Res::Disk(i) => s.disks.iter().find(|d| d.index == i).map_or(Default::default(), |d| (if d.letters.is_empty() { format!("Disque {i}") } else { format!("Disque {}", d.letters) }, percent(d.busy))),
            Res::Net(i) => s.nets.iter().find(|n| n.id == i).map_or(Default::default(), |n| (n.name.clone(), bits(n.down))),
            Res::Gpu(i) => s.gpus.iter().find(|g| g.id == i).map_or(Default::default(), |g| (short_card(&g.name), percent(g.busy))),
        }
    }

    fn paint_performance(&mut self, g: &mut Gfx, r: Rect) -> f32 {
        let t = self.ui.t;
        let Some(snap) = self.snap.take() else { return r.y };
        let all = resources(&snap);
        if !all.contains(&self.res) {
            self.res = Res::Cpu;
        }
        let mut y = r.y + 2.0;
        let left = Rect::new(r.x, y, 196.0, 0.0);
        for (i, res) in all.iter().enumerate() {
            let b = Rect::new(left.x, y, left.w, 58.0);
            let act = Act::Tile(i as u8);
            let on = self.res == *res;
            self.ui.zone_as(b, act, Cursor::Hand);
            let glow = self.ui.glow(&act, b);
            let c = self.color(*res);
            g.round(b, 10.0, if on { t.press } else { t.hover.alpha(glow) });
            let chart = Rect::new(b.x + 9.0, b.y + 11.0, 58.0, 36.0);
            g.round(chart, 5.0, t.field);
            let trace = self.res_trace(60.0, *res, c);
            self.paint_trace(g, chart, 60.0, &trace, 1.4, 0.20);
            g.outline(chart, 5.0, 1.0, c.alpha(0.45));
            let (name, value) = self.res_card(*res, &snap);
            let text = Rect::new(b.x + 78.0, b.y, b.w - 84.0, b.h);
            g.text(&name, Rect { y: b.y + 10.0, h: 19.0, ..text }, Font::SmallStrong, t.text, Align::Left);
            g.text(&value, Rect { y: b.y + 29.0, h: 18.0, ..text }, Font::Small, t.soft, Align::Left);
            y += 62.0;
        }
        let right = Rect::new(r.x + 218.0, r.y + 2.0, r.w - 218.0, r.h);
        let end = self.paint_resource(g, right, &snap);
        self.snap = Some(snap);
        y.max(end)
    }

    fn paint_resource(&mut self, g: &mut Gfx, r: Rect, s: &Snap) -> f32 {
        let t = self.ui.t;
        let (res, c) = (self.res, self.color(self.res));
        let span = SPANS[self.span].1;
        let (name, _) = self.res_card(res, s);
        let (big, detail, facts): (String, String, Vec<(&str, String)>) = match res {
            Res::Cpu => (
                percent(s.cpu),
                self.processor.clone(),
                vec![("Vitesse", if s.mhz > 0.0 { format!("{:.2} GHz", s.mhz / 1000.0).replace('.', ",") } else { "…".into() }), ("Processus", count(s.processes as u64)), ("Fils d'exécution", count(s.threads as u64)), ("Allumé depuis", uptime())],
            ),
            Res::Memory => {
                let m = s.memory;
                (size(m.used), format!("sur {}", size(m.total)), vec![("Libre tout de suite", size(m.total - m.used)), ("Fichiers gardés", size(m.cached)), ("Promise aux programmes", format!("{} sur {}", size(m.promised), size(m.promise_limit)))])
            }
            Res::Disk(i) => s.disks.iter().find(|d| d.index == i).map_or(Default::default(), |d| (percent(d.busy), d.model.clone(), vec![("Lecture", zero(d.read)), ("Écriture", zero(d.written)), ("Taille", size(d.size))])),
            Res::Net(i) => s.nets.iter().find(|n| n.id == i).map_or(Default::default(), |n| (bits(n.down), if n.wifi { "en Wi-Fi".into() } else { "par câble".into() }, vec![("Réception", format!("{} ({})", bits(n.down), zero(n.down))), ("Envoi", format!("{} ({})", bits(n.up), zero(n.up))), ("Vitesse de la liaison", bits(n.speed as f64 / 8.0))])),
            Res::Gpu(i) => s.gpus.iter().find(|g| g.id == i).map_or(Default::default(), |x| {
                let mut facts = vec![("Mémoire partagée", size(x.shared))];
                if x.total > 512 << 20 {
                    facts.insert(0, ("Mémoire de la carte", format!("{} sur {}", size(x.used), size(x.total))));
                }
                if x.heat > 0.0 {
                    facts.push(("Température", format!("{:.0} °C", x.heat)));
                }
                (percent(x.busy), x.name.clone(), facts)
            }),
        };
        g.text(&name, Rect::new(r.x, r.y, r.w * 0.5, 26.0), Font::Title, t.text, Align::Left);
        g.text(&detail, Rect::new(r.x, r.y + 25.0, r.w * 0.62, 20.0), Font::Small, t.soft, Align::Left);
        g.text(&big, Rect::new(r.x + r.w * 0.4, r.y - 2.0, r.w * 0.6, 48.0), Font::Huge, c, Align::Right);
        let chart = Rect::new(r.x, r.y + 56.0, r.w, 236.0);
        self.paint_chart(g, chart, span, res, c);
        let mut y = chart.bottom() + 40.0;

        // Chiffres du moment, en colonnes.
        let w = r.w / facts.len().max(1) as f32;
        for (i, (label, value)) in facts.iter().enumerate() {
            let x = r.x + w * i as f32;
            g.text(label, Rect::new(x, y, w - 10.0, 18.0), Font::Caption, t.soft, Align::Left);
            g.text(value, Rect::new(x, y + 18.0, w - 10.0, 24.0), Font::Strong, t.text, Align::Left);
        }
        y += 62.0;
        match res {
            Res::Cpu => y = self.paint_cores(g, Rect::new(r.x, y, r.w, 0.0), &s.cores),
            Res::Memory => y = self.paint_memory(g, Rect::new(r.x, y, r.w, 0.0), s),
            Res::Gpu(i) => {
                for (kind, v) in s.gpus.iter().find(|g| g.id == i).iter().flat_map(|g| &g.engines) {
                    let label = match kind.as_str() {
                        "3D" => "3D et jeux",
                        "Copy" => "Copie",
                        "VideoDecode" => "Lecture de vidéos",
                        "VideoEncode" => "Enregistrement vidéo",
                        "VideoProcessing" => "Retouche vidéo",
                        // Les autres ne parlent à personne.
                        _ => continue,
                    };
                    g.text(label, Rect::new(r.x, y, 160.0, 22.0), Font::Small, t.soft, Align::Left);
                    g.text(&percent(*v), Rect::new(r.right() - 60.0, y, 60.0, 22.0), Font::Small, t.text, Align::Right);
                    self.ui.meter(g, Rect::new(r.x + 164.0, y + 8.0, r.w - 230.0, 6.0), v.max(0.004), c.alpha(0.7), c);
                    y += 26.0;
                }
            }
            _ => {}
        }
        y
    }

    /// La grande courbe, avec sa grille et ce que la souris désigne.
    fn paint_chart(&mut self, g: &mut Gfx, r: Rect, span: f64, res: Res, c: Color) {
        let t = self.ui.t;
        self.ui.zone(r, Act::Graph);
        g.round(r, 10.0, t.field);
        for i in 1..4 {
            g.hline(r.x, g.snap(r.y + r.h * i as f32 / 4.0), r.w, t.line.alpha(0.7));
        }
        for i in 1..6 {
            g.vline(g.snap(r.x + r.w * i as f32 / 6.0), r.y, r.h, t.line.alpha(0.7));
        }
        let inner = r.inset(1.0, 1.0);
        let main = self.res_trace(span, res, c);
        self.paint_trace(g, inner, span, &main, 2.0, 0.18);
        let scale = self.net_scale(span, res);
        if let Res::Net(id) = res {
            // L'envoi, en trait fin, sur la même échelle.
            let up = self.trace(span, t.soft, |p| p.nets.iter().find(|n| n.0 == id).map_or(0.0, |n| (n.2 / scale) as f32));
            self.paint_trace(g, inner, span, &up, 1.4, 0.0);
        }
        g.outline(r, 10.0, 1.0, t.line);
        let top = if matches!(res, Res::Net(_)) { bits(scale) } else { "100 %".into() };
        g.text(&top, Rect::new(r.x + 8.0, r.y + 4.0, 100.0, 18.0), Font::Caption, t.faint, Align::Left);
        let low = Rect::new(r.x, r.bottom() + 4.0, r.w, 18.0);
        g.text(&format!("il y a {}", SPANS[self.span].0), low, Font::Caption, t.faint, Align::Left);
        g.text(if matches!(res, Res::Net(_)) { "maintenant (trait gris : envoi)" } else { "maintenant" }, low, Font::Caption, t.faint, Align::Right);

        // Sous la souris : l'instant, la valeur, et qui en prenait le plus.
        if !self.ui.is_hot(&Act::Graph) {
            return;
        }
        let x = self.ui.mouse.0.clamp(r.x, r.right());
        let ago = ((r.right() - x) / r.w) as f64 * span;
        let Some(p) = self.past.at(self.past.now() - ago).filter(|p| (self.past.now() - ago - p.time).abs() < span / 20.0 + 3.0).cloned() else { return };
        let (v, top, unit): (String, Option<&Top>, u8) = match res {
            Res::Cpu => (percent(p.cpu), Some(&p.by_cpu), 0),
            Res::Memory => (percent(p.memory), Some(&p.by_memory), 1),
            Res::Disk(i) => p.disks.iter().find(|d| d.0 == i).map_or((String::new(), None, 2), |d| (format!("{}, {} lus, {} écrits", percent(d.1), zero(d.2), zero(d.3)), Some(&p.by_disk), 2)),
            Res::Net(i) => p.nets.iter().find(|n| n.0 == i).map_or((String::new(), None, 0), |n| (format!("{} reçus, {} envoyés", bits(n.1), bits(n.2)), None, 0)),
            Res::Gpu(i) => p.gpus.iter().find(|g| g.0 == i).map_or((String::new(), None, 0), |g| (percent(g.1), Some(&p.by_gpu), 0)),
        };
        g.vline(g.snap(x), r.y + 1.0, r.h - 2.0, c.alpha(0.7));
        let who: Vec<(String, String)> = top
            .into_iter()
            .flatten()
            .filter(|(n, v)| !n.is_empty() && *v > if unit == 0 { 0.004 } else { 1e5 })
            .map(|(n, v)| (n.to_string(), match unit { 0 => percent(*v), 1 => size(*v as u64), _ => rate(*v as f64) }))
            .collect();
        let when = if ago < 1.5 { "maintenant".into() } else if ago < 90.0 { format!("il y a {ago:.0} s") } else { format!("il y a {:.0} min", ago / 60.0) };
        let w = 236.0f32.max(g.width(&v, Font::Strong) + 28.0);
        let h = 52.0 + 20.0 * who.len() as f32 + if who.is_empty() { 0.0 } else { 4.0 };
        let bx = if x + w + 16.0 < r.right() { x + 12.0 } else { (x - w - 12.0).max(r.x + 4.0) };
        // En bas quand la courbe est haute, pour ne pas la cacher.
        let high = match res {
            Res::Cpu => p.cpu,
            Res::Memory => p.memory,
            Res::Net(_) => 0.0,
            Res::Disk(i) => p.disks.iter().find(|d| d.0 == i).map_or(0.0, |d| d.1),
            Res::Gpu(i) => p.gpus.iter().find(|g| g.0 == i).map_or(0.0, |g| g.1),
        };
        let b = Rect::new(bx, if high > 0.5 { r.bottom() - h - 12.0 } else { r.y + 12.0 }, w, h);
        g.shadow(b, 9.0, 14.0, 0.3 * t.shade);
        g.round(b, 9.0, t.raised);
        g.outline(b, 9.0, 1.0, t.line);
        let line = Rect::new(b.x + 13.0, b.y + 7.0, b.w - 26.0, 18.0);
        g.text(&when, line, Font::Caption, t.soft, Align::Left);
        g.text(&v, line.shift(0.0, 17.0), Font::Strong, t.text, Align::Left);
        for (i, (n, v)) in who.iter().enumerate() {
            let l = line.shift(0.0, 41.0 + 20.0 * i as f32);
            g.text(n, Rect { w: l.w - 74.0, ..l }, Font::Small, t.text, Align::Left);
            g.text(v, l, Font::Small, t.soft, Align::Right);
        }
    }

    /// Chaque cœur, en petite barre.
    fn paint_cores(&mut self, g: &mut Gfx, r: Rect, cores: &[f32]) -> f32 {
        let t = self.ui.t;
        g.text("Chaque cœur logique", Rect::new(r.x, r.y, r.w, 18.0), Font::Caption, t.soft, Align::Left);
        let (n, gap) = (cores.len().max(1), 5.0);
        let per = if n > 32 { n.div_ceil(2) } else { n };
        let w = (r.w - gap * (per - 1) as f32) / per as f32;
        let mut y = r.y + 24.0;
        for row in cores.chunks(per) {
            for (i, v) in row.iter().enumerate() {
                let b = Rect::new(r.x + (w + gap) * i as f32, y, w, 44.0);
                g.round(b, 4.0, t.field);
                let h = (b.h * v).max(2.0);
                g.round(Rect::new(b.x, b.bottom() - h, b.w, h), 4.0f32.min(h / 2.0), if *v > 0.9 { t.warn } else { t.accent });
            }
            y += 50.0;
        }
        y
    }

    /// La mémoire en une barre : prise, gardée par précaution, libre.
    fn paint_memory(&mut self, g: &mut Gfx, r: Rect, s: &Snap) -> f32 {
        let t = self.ui.t;
        let c = self.color(Res::Memory);
        let m = s.memory;
        let bar = Rect::new(r.x, r.y, r.w, 16.0);
        g.round(bar, 8.0, t.press);
        let used = bar.w * m.ratio();
        let kept = bar.w * (m.cached.min(m.total - m.used) as f32 / m.total.max(1) as f32);
        g.round(Rect { w: used + kept, ..bar }, 8.0, c.alpha(0.35));
        g.round(Rect { w: used, ..bar }, 8.0, c);
        let mut x = r.x;
        for (label, color) in [("Prise", c), ("Fichiers gardés, rendus dès qu'il le faut", c.alpha(0.35)), ("Vide", t.press)] {
            g.circle(x + 5.0, r.y + 34.0, 5.0, color);
            g.text(label, Rect::new(x + 16.0, r.y + 24.0, 300.0, 20.0), Font::Small, t.soft, Align::Left);
            x += g.width(label, Font::Small) + 38.0;
        }
        let mut y = r.y + 62.0;
        g.text("Qui en prend le plus", Rect::new(r.x, y, r.w, 18.0), Font::Caption, t.soft, Align::Left);
        y += 24.0;
        let mut all: Vec<&Group> = s.groups.iter().collect();
        all.sort_by_key(|g| std::cmp::Reverse(g.load.memory));
        let most = all.first().map_or(1, |g| g.load.memory.max(1));
        for x in all.into_iter().take(5) {
            self.badge_icon(g, r.x, y + 12.0, 18.0, x);
            g.text(&x.title, Rect::new(r.x + 28.0, y, r.w * 0.4 - 28.0, 24.0), Font::Small, t.text, Align::Left);
            self.ui.meter(g, Rect::new(r.x + r.w * 0.42, y + 9.0, r.w * 0.58 - 74.0, 6.0), x.load.memory as f32 / most as f32, c.alpha(0.7), c);
            g.text(&size(x.load.memory), Rect::new(r.right() - 70.0, y, 70.0, 24.0), Font::Small, t.text, Align::Right);
            y += 28.0;
        }
        y
    }

    // ------------------------------------------------ boîte noire

    fn paint_journal(&mut self, g: &mut Gfx, r: Rect) -> f32 {
        let t = self.ui.t;
        let hero = Rect::new(r.x, r.y + 2.0, r.w, 72.0);
        self.card(g, hero);
        if self.guard {
            g.round(hero, 12.0, t.accent.alpha(0.08));
        }
        g.circle(hero.x + 40.0, hero.cy(), 20.0, t.accent.alpha(0.16));
        g.icon('\u{E7B3}', hero.x + 40.0, hero.cy(), Font::Icon, t.accent);
        let detail = if self.guard { "Un veilleur sans fenêtre démarre avec Windows et note chaque ralentissement." } else { "Pour l'instant, les ralentissements sont notés seulement quand Gestionnaire est ouvert." };
        self.two_lines(g, Rect::new(hero.x + 76.0, hero.y, hero.w - 160.0, hero.h), "Veiller en permanence", detail, t.soft);
        self.ui.switch(g, Rect::new(hero.right() - 62.0, hero.cy() - 11.0, 42.0, 22.0), Act::Button(GUARD), self.guard);
        let low = Rect { y: hero.bottom(), ..r };
        if self.facts.is_none() {
            return self.empty(g, low, '\u{E81C}', "Lecture du journal de Windows", "Un instant.");
        }
        let all: Vec<Fact> = self.shown_facts().into_iter().cloned().collect();
        if all.is_empty() {
            return self.empty(g, low, '\u{E73E}', "Rien à signaler", "Aucun souci noté depuis 30 jours.");
        }
        let now = format::now();
        let mut y = hero.bottom() + 6.0;
        let mut i = 0;
        while i < all.len() {
            let day = format::day(all[i].at, now);
            let n = all[i..].iter().take_while(|f| format::day(f.at, now) == day).count();
            g.text(&day, Rect::new(r.x + 4.0, y + 8.0, r.w, 24.0), Font::SmallStrong, t.soft, Align::Left);
            y += 38.0;
            self.card(g, Rect::new(r.x, y, r.w, 56.0 * n as f32));
            for (k, f) in all[i..i + n].iter().enumerate() {
                let line = Rect::new(r.x, y, r.w, 56.0);
                y += 56.0;
                if !self.ui.shows(line) {
                    continue;
                }
                if k > 0 {
                    g.hline(line.x + 16.0, line.y, line.w - 32.0, t.line);
                }
                let (glyph, c) = match f.what {
                    Cause::Cpu => ('\u{E950}', t.warn),
                    Cause::Memory => ('\u{E964}', t.warn),
                    Cause::Disk => ('\u{EDA2}', t.warn),
                    Cause::Hung => ('\u{E916}', t.warn),
                    Cause::Crash => ('\u{E783}', t.warn),
                    Cause::Blue | Cause::Cut => ('\u{E7E8}', t.danger),
                };
                let (x, own) = (line.x + 18.0, matches!(f.what, Cause::Hung | Cause::Crash) && f.path.is_some());
                if own {
                    self.file_icon(g, x, line.cy(), 28.0, f.path.as_deref(), glyph);
                } else {
                    g.round(Rect::new(x, line.cy() - 15.0, 30.0, 30.0), 8.0, c.alpha(0.16));
                    g.icon(glyph, x + 15.0, line.cy(), Font::Icon, c);
                }
                self.two_lines(g, Rect::new(line.x + 64.0, line.y, line.w - 140.0, line.h), &f.title(), &f.detail(), t.soft);
                g.text(&format::hour(f.at), Rect::new(line.right() - 76.0, line.y, 56.0, line.h), Font::Small, t.faint, Align::Right);
            }
            i += n;
        }
        y += 18.0;
        let label = "Effacer les relevés";
        let w = self.ui.button_width(g, None, label);
        g.text("30 derniers jours. Tout reste sur ce PC.", Rect::new(r.x + 4.0, y, r.w - w - 20.0, 34.0), Font::Small, t.faint, Align::Left);
        self.ui.button(g, Rect::new(r.right() - w, y, w, 34.0), None, label, Act::Button(WIPE), Tone::Plain);
        y + 34.0
    }

    // ------------------------------------------------ démarrage

    fn paint_startup(&mut self, g: &mut Gfx, r: Rect) -> f32 {
        let t = self.ui.t;
        let Some(all) = self.startup.take() else { return self.empty(g, r, '\u{E7E8}', "Lecture du démarrage", "Un instant.") };
        if all.is_empty() {
            self.startup = Some(all);
            return self.empty(g, r, '\u{E73E}', "Rien au démarrage", "Aucun programme ne se lance tout seul avec Windows.");
        }
        g.text("Éteindre un programme ici ne l'enlève pas : il s'ouvre toujours quand tu le lances.", Rect::new(r.x, r.y, r.w, 20.0), Font::Small, t.faint, Align::Left);
        let mut y = r.y + 32.0;
        self.card(g, Rect::new(r.x, y, r.w, 58.0 * all.len() as f32));
        for (i, e) in all.iter().enumerate() {
            let line = Rect::new(r.x, y, r.w, 58.0);
            y += 58.0;
            if !self.ui.shows(line) {
                continue;
            }
            let wait = self.switching.contains(&e.id);
            self.row_back(g, line, Act::Row(i), i == 0, !e.keep && !wait);
            self.file_icon(g, line.x + 20.0, line.cy(), 28.0, e.exe.as_deref(), '\u{ECAA}');
            let detail = match (e.maker.as_str(), e.memory) {
                ("", 0) => String::new(),
                ("", m) => format!("{} de mémoire", size(m)),
                (maker, 0) => maker.into(),
                (maker, m) => format!("{maker}, {} de mémoire", size(m)),
            };
            self.two_lines(g, Rect::new(line.x + 64.0, line.y, line.w - 230.0, line.h), &e.title, &detail, t.soft);
            let right = Rect::new(line.right() - 62.0, line.cy() - 11.0, 42.0, 22.0);
            if e.keep {
                g.text("Protège ton PC, à garder", Rect::new(line.right() - 220.0, line.y, 200.0, line.h), Font::Caption, t.faint, Align::Right);
            } else {
                self.ui.switch(g, right, Act::Row(i), e.on);
                if e.source.admin() {
                    g.icon('\u{EA18}', right.x - 18.0, line.cy(), Font::IconSmall, t.faint);
                }
            }
        }
        self.startup = Some(all);
        y
    }

    // ------------------------------------------------ services

    fn paint_services(&mut self, g: &mut Gfx, r: Rect) -> f32 {
        let t = self.ui.t;
        if self.services.is_none() {
            return self.empty(g, r, '\u{E9F5}', "Lecture des services", "Un instant.");
        }
        let all: Vec<crate::services::Service> = self.shown_services().into_iter().cloned().collect();
        if all.is_empty() {
            return self.empty(g, r, '\u{E721}', "Rien trouvé", "Aucun service ne correspond.");
        }
        let mut y = r.y + 2.0;
        for s in &all {
            let line = Rect::new(r.x, y, r.w, 46.0);
            y += 46.0;
            if !self.ui.shows(line) || line.bottom() < self.panel().y || line.y > self.panel().bottom() {
                continue;
            }
            let act = Act::Row(service_id(s));
            self.ui.zone(line, act);
            let glow = self.ui.glow(&act, line);
            if self.service.as_ref() == Some(&s.name) {
                g.round(line.inset(0.0, 1.0), 7.0, t.select);
            } else {
                g.round(line.inset(0.0, 1.0), 7.0, t.hover.alpha(glow));
            }
            let c = match s.state {
                State::On => t.good,
                State::Off => t.faint.alpha(0.5),
                State::Moving => t.warn,
            };
            g.circle(line.x + 16.0, line.cy(), 4.5, c);
            let detail = if s.maker.is_empty() || s.windows { s.name.clone() } else { format!("{}, {}", s.name, s.maker) };
            self.two_lines(g, Rect::new(line.x + 34.0, line.y, line.w - 250.0, line.h), &s.title, &detail, t.faint);
            g.text(s.start, Rect::new(line.right() - 210.0, line.y, 110.0, line.h), Font::Small, t.soft, Align::Left);
            let state = match s.state {
                State::On => "Tourne",
                State::Off => "Arrêté",
                State::Moving => "En cours",
            };
            g.text(state, Rect::new(line.right() - 90.0, line.y, 80.0, line.h), Font::Small, if s.state == State::Off { t.faint } else { t.text }, Align::Right);
        }
        y
    }

    // ------------------------------------------------ réglages

    fn setting(&mut self, g: &mut Gfx, r: Rect, first: bool, title: &str, detail: &str, room: f32) {
        let t = self.ui.t;
        if !first {
            g.hline(r.x + 16.0, r.y, r.w - 32.0, t.line);
        }
        self.two_lines(g, Rect::new(r.x + 20.0, r.y, r.w - 40.0 - room, r.h), title, detail, t.soft);
    }

    fn paint_settings(&mut self, g: &mut Gfx, r: Rect) -> f32 {
        let t = self.ui.t;
        let h = 62.0;
        let button = |app: &mut App, g: &mut Gfx, line: Rect, label: &str, id: u8, tone: Tone| {
            let w = app.ui.button_width(g, None, label).max(110.0);
            app.ui.button(g, Rect::new(line.right() - 20.0 - w, line.cy() - 17.0, w, 34.0), None, label, Act::Button(id), tone);
        };
        // Le remplacement, en premier et en évidence.
        let hero = Rect::new(r.x, r.y + 2.0, r.w, 92.0);
        self.card(g, hero);
        if self.replaced {
            g.round(hero, 12.0, t.accent.alpha(0.08));
        }
        mark(g, Rect::new(hero.x + 20.0, hero.cy() - 22.0, 44.0, 44.0));
        let detail = match (&self.other, self.replaced) {
            (Some(_), _) => "Un autre programme a déjà pris la place. Tu peux la reprendre ici.",
            (_, true) if self.old => "C'est une ancienne version. Windows demandera ton accord.",
            (_, true) => "Ctrl+Maj+Échap et le clic droit sur la barre des tâches ouvrent celui-ci.",
            _ => "Ctrl+Maj+Échap ouvrira celui-ci. Rien n'est supprimé, et tu peux revenir en arrière.",
        };
        self.two_lines(g, Rect::new(hero.x + 82.0, hero.y, hero.w - 260.0, hero.h), if self.replaced { "Il remplace celui de Windows" } else { "Remplacer celui de Windows" }, detail, t.soft);
        let (label, tone) = if self.busy { ("Un instant…", Tone::Plain) } else if self.old { ("Mettre à jour", Tone::Accent) } else if self.replaced { ("Rendre la place", Tone::Plain) } else { ("Remplacer", Tone::Accent) };
        button(self, g, hero, label, if self.old { RENEW } else { REPLACE }, tone);

        let mut y = hero.bottom() + 14.0;
        self.card(g, Rect::new(r.x, y, r.w, h * 5.0));
        let line = |i: usize| Rect::new(r.x, y + h * i as f32, r.w, h);
        self.setting(g, line(0), true, "Toujours devant", "La fenêtre reste visible par-dessus les autres.", 80.0);
        self.ui.switch(g, Rect::new(r.right() - 62.0, line(0).cy() - 11.0, 42.0, 22.0), Act::Button(STAY), self.s.top);
        self.setting(g, line(1), false, "Vitesse des mesures", "", 380.0);
        let mut x = r.right() - 20.0;
        for (i, (label, _)) in SPEEDS.iter().enumerate().rev() {
            x -= Ui::chip_width(g, label, false);
            self.ui.chip(g, x, line(1).cy() - 13.0, label, None, Act::Chip(20 + i as u8), self.s.speed == i);
            x -= 8.0;
        }
        self.setting(g, line(2), false, "Thème", "", 380.0);
        let mut x = r.right() - 20.0;
        for (i, label, mode) in [(2u8, "Sombre", Mode::Dark), (1, "Clair", Mode::Light), (0, "Comme Windows", Mode::Auto)] {
            x -= Ui::chip_width(g, label, false);
            self.ui.chip(g, x, line(2).cy() - 13.0, label, None, Act::Chip(i), self.s.mode == mode);
            x -= 8.0;
        }
        self.setting(g, line(3), false, "Couleur", ACCENTS[self.s.accent].0, 300.0);
        for (i, (_, hex)) in ACCENTS.iter().enumerate() {
            let (x, y) = (r.right() - 32.0 - (ACCENTS.len() - 1 - i) as f32 * 32.0, line(3).cy());
            let act = Act::Chip(10 + i as u8);
            let z = Rect::new(x - 15.0, y - 15.0, 30.0, 30.0);
            self.ui.zone(z, act);
            let glow = self.ui.glow(&act, z);
            g.circle(x, y, 9.5 + glow, rgb(if *hex == 0 { system_accent() } else { *hex }));
            if self.s.accent == i {
                g.ring(x, y, 13.5, 2.0, t.text);
            }
            if *hex == 0 {
                g.icon('\u{E770}', x, y, Font::IconTiny, rgb(0xffffff));
            }
        }
        if self.admin {
            self.setting(g, line(4), false, "Droits d'administrateur", "Actifs : tous les programmes peuvent être arrêtés sans question de Windows.", 20.0);
        } else {
            self.setting(g, line(4), false, "Droits d'administrateur", "Sans eux, Windows demande ton accord pour certains programmes seulement.", 200.0);
            button(self, g, line(4), "Relancer avec", RAISE, Tone::Plain);
        }
        y += h * 5.0 + 14.0;
        self.card(g, Rect::new(r.x, y, r.w, h));
        let last = Rect::new(r.x, y, r.w, h);
        self.setting(g, last, true, "Celui de Windows", "Il est toujours là, si tu en as besoin.", 200.0);
        button(self, g, last, "L'ouvrir", ORIGINAL, Tone::Plain);
        y += h + 20.0;
        g.text(&format!("Gestionnaire {}, logiciel libre et gratuit. Aucune connexion à internet.", env!("CARGO_PKG_VERSION")), Rect::new(r.x, y, r.w - 150.0, 34.0), Font::Small, t.faint, Align::Left);
        let w = self.ui.button_width(g, None, "Ouvrir le site");
        self.ui.button(g, Rect::new(r.right() - w, y, w, 34.0), None, "Ouvrir le site", Act::Button(SITE), Tone::Plain);
        y + 34.0
    }

    // ------------------------------------------------ par-dessus la page

    fn has_bar(&self) -> bool {
        match self.tab {
            Tab::Programs => self.picked().is_some(),
            Tab::Services => self.picked_service().is_some(),
            _ => false,
        }
    }

    fn paint_float(&mut self, g: &mut Gfx) {
        let panel = self.panel();
        let whole = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        let over = self.menu.is_some() || self.sheet.is_some();
        let area = if over { whole } else { Rect::new(panel.x, panel.bottom() - BAR - 70.0, panel.w, BAR + 70.0) };
        if !self.ui.enter(Area::Float, area) {
            return;
        }
        let t = self.ui.t;
        let mut floor = panel.bottom();
        if self.has_bar() {
            let bar = Rect::new(panel.x + 1.0, panel.bottom() - BAR - 1.0, panel.w - 2.0, BAR);
            floor = bar.y;
            self.ui.zone(bar, Act::Wall);
            // Le bas suit l'arrondi du panneau.
            g.push_clip(bar);
            g.round(Rect { y: bar.y - 14.0, h: BAR + 14.0, ..bar }, 11.0, t.raised);
            g.pop_clip();
            g.hline(bar.x, bar.y, bar.w, t.line);
            let w = (bar.w - 2.0 * PAD).min(WIDEST);
            self.paint_bar(g, Rect::new(bar.x + (bar.w - w) / 2.0, bar.y, w, BAR));
        }
        if let Some(toast) = &self.toast {
            let w = (g.width(&toast.text, Font::Small) + 62.0).min(panel.w - 40.0);
            let r = Rect::new(panel.cx() - w / 2.0, floor - 58.0, w, 42.0);
            g.shadow(r, 10.0, 16.0, 0.30 * t.shade);
            g.round(r, 10.0, t.raised);
            g.outline(r, 10.0, 1.0, if toast.bad { t.warn.alpha(0.5) } else { t.line });
            let (glyph, c) = if toast.bad { ('\u{E783}', t.warn) } else { ('\u{E73E}', t.good) };
            g.icon(glyph, r.x + 22.0, r.cy(), Font::Icon, c);
            g.text(&toast.text, Rect::new(r.x + 42.0, r.y, r.w - 52.0, r.h), Font::Small, t.text, Align::Left);
            self.ui.zone(r, Act::Toast);
        }
        if self.menu.is_some() {
            self.ui.zone(whole, Act::Shade);
            self.paint_menu(g);
        }
        if self.sheet.is_some() {
            self.ui.zone(whole, Act::Shade);
            g.fill(whole, rgba(0x000000, if t.dark { 0.5 } else { 0.28 }));
            self.paint_sheet(g);
        }
    }

    /// Le programme choisi : ce que c'est, et de quoi l'arrêter.
    fn paint_bar(&mut self, g: &mut Gfx, mut r: Rect) {
        let t = self.ui.t;
        let button = |app: &mut App, g: &mut Gfx, r: &mut Rect, label: &str, id: u8, tone: Tone| {
            let w = app.ui.button_width(g, None, label).max(110.0);
            let b = r.take_right(w);
            app.ui.button(g, Rect { y: b.cy() - 19.0, h: 38.0, ..b }, None, label, Act::Button(id), tone);
            r.take_right(10.0);
        };
        if self.tab == Tab::Services {
            let Some(s) = self.picked_service().cloned() else { return };
            if self.busy {
                g.text("Un instant…", r.take_right(120.0), Font::Small, t.soft, Align::Right);
            } else if s.state == State::Off {
                button(self, g, &mut r, "Lancer", MAIN, Tone::Accent);
            } else if s.stops {
                button(self, g, &mut r, "Arrêter", MAIN, Tone::Accent);
                button(self, g, &mut r, "Relancer", AGAIN, Tone::Plain);
            } else {
                g.text("Windows ne permet pas de l'arrêter", r.take_right(240.0), Font::Small, t.faint, Align::Right);
            }
            r.take_right(14.0);
            let detail = if s.pid != 0 { format!("{}, processus {}", s.name, s.pid) } else { s.name.clone() };
            return self.two_lines(g, r, &s.title, &detail, t.soft);
        }
        let Some((group, one)) = self.picked() else { return };
        let title = one.map_or_else(|| group.title.clone(), |p| if p.role.is_empty() { p.name.clone() } else { p.role.clone() });
        let about = group.about;
        let detail = match one {
            Some(p) => format!("{}, processus {}, {}", group.title, p.at.pid, plural(p.threads as usize, "fil", "fils")),
            None if !about.is_empty() => about.to_owned(),
            None if !group.maker.is_empty() => format!("Édité par {}.", group.maker),
            None => group.path.as_ref().map_or(String::new(), |p| p.display().to_string()),
        };
        let (group, vital) = (Group { members: Vec::new(), ..group.clone() }, group.vital);
        if vital {
            g.text("Vital pour Windows", r.take_right(140.0), Font::Small, t.faint, Align::Right);
        } else {
            button(self, g, &mut r, "Fin de tâche", MAIN, Tone::Danger);
        }
        let more = r.take_right(42.0);
        self.ui.icon_button(g, more.centered(38.0, 38.0), '\u{E712}', Act::Button(MORE), true, self.menu.is_some());
        r.take_right(14.0);
        let i = r.take_left(46.0);
        self.badge_icon(g, i.x, i.cy(), 32.0, &group);
        self.two_lines(g, r, &title, &detail, t.soft);
    }

    fn paint_menu(&mut self, g: &mut Gfx) {
        let t = self.ui.t;
        let Some(menu) = self.menu.take() else { return };
        let row = |i: &Item| if i.cmd == Cmd::Line { 9.0 } else { 34.0 };
        let (w, h) = (256.0, menu.items.iter().map(row).sum::<f32>() + 12.0);
        // Toujours entier dans la fenêtre.
        let x = if menu.at.0 + w + 8.0 > self.size.0 { (menu.at.0 - w).max(8.0) } else { menu.at.0 };
        let y = menu.at.1.min(self.size.1 - h - 8.0).max(8.0);
        let r = Rect::new(x, y, w, h);
        g.shadow(r, 10.0, 20.0, 0.38 * t.shade);
        g.round(r, 10.0, t.raised);
        g.outline(r, 10.0, 1.0, t.line);
        self.ui.zone(r, Act::Wall);
        let mut y = r.y + 6.0;
        for (i, item) in menu.items.iter().enumerate() {
            let line = Rect::new(r.x + 6.0, y, r.w - 12.0, row(item));
            y += line.h;
            if item.cmd == Cmd::Line {
                g.hline(line.x + 6.0, g.snap(line.cy()), line.w - 12.0, t.line);
                continue;
            }
            let act = Act::Item(i as u8);
            self.ui.zone(line, act);
            let glow = self.ui.glow(&act, line);
            g.round(line, 7.0, t.hover.alpha(glow));
            let c = if item.cmd == Cmd::End { t.danger } else { t.text };
            g.icon(item.glyph, line.x + 18.0, line.cy(), Font::IconSmall, if item.cmd == Cmd::End { t.danger } else { t.soft });
            g.text(item.label, Rect::new(line.x + 38.0, line.y, line.w - 66.0, line.h), Font::Small, c, Align::Left);
            if item.on {
                g.icon('\u{E73E}', line.right() - 16.0, line.cy(), Font::IconSmall, t.accent);
            }
        }
        self.menu = Some(menu);
    }

    fn paint_sheet(&mut self, g: &mut Gfx) {
        let t = self.ui.t;
        let Some(sheet) = self.sheet.take() else { return };
        let w = 500.0;
        let h = match sheet {
            Sheet::Run { .. } => 252.0,
            Sheet::After(_) => 372.0,
            Sheet::Count { .. } => 236.0,
            Sheet::Over { .. } => 176.0,
            Sheet::Confirm { .. } => 196.0,
        };
        let r = Rect::new((self.size.0 - w) / 2.0, ((self.size.1 - h) * 0.42).max(20.0), w, h);
        g.shadow(r, 14.0, 34.0, 0.5 * t.shade);
        g.round(r, 14.0, t.raised);
        g.outline(r, 14.0, 1.0, t.line);
        self.ui.zone(r, Act::Wall);
        let mut inner = r.inset(26.0, 22.0);
        let mut low = inner.take_bottom(38.0);
        let button = |app: &mut App, g: &mut Gfx, low: &mut Rect, label: &str, id: u8, tone: Tone| {
            let w = app.ui.button_width(g, None, label).max(110.0);
            let b = low.take_right(w);
            app.ui.button(g, b, None, label, Act::Button(id), tone);
            low.take_right(10.0);
        };
        match &sheet {
            Sheet::Confirm { title, detail, no, yes, .. } => {
                g.text(title, inner.take_top(32.0), Font::Big, t.text, Align::Left);
                inner.take_top(8.0);
                g.paragraph(&utf16(detail), inner, Font::Body, t.soft, Align::Left);
                // Le choix prudent est celui qu'on voit en premier.
                button(self, g, &mut low, no, NO, Tone::Accent);
                button(self, g, &mut low, yes, YES, Tone::Plain);
            }
            Sheet::After(wish) => {
                let mut head = inner.take_top(38.0);
                let i = head.take_left(44.0);
                self.file_icon(g, i.x, i.cy(), 32.0, wish.path.as_deref(), '\u{ECAA}');
                g.text(&format!("Quand {} a fini…", wish.title), head, Font::Big, t.text, Align::Left);
                let mut chips = |app: &mut App, g: &mut Gfx, title: &str, all: &[(usize, &str, bool)]| {
                    inner.take_top(14.0);
                    g.text(title, inner.take_top(24.0), Font::SmallStrong, t.soft, Align::Left);
                    let line = inner.take_top(34.0);
                    let mut x = line.x;
                    for &(i, label, on) in all {
                        x += app.ui.chip(g, x, line.y + 4.0, label, None, Act::Side(i), on) + 8.0;
                    }
                };
                let whens: Vec<_> = WHENS.iter().enumerate().map(|(i, (w, l))| (i, *l, *w == wish.when)).collect();
                chips(self, g, "Pour lui, finir, c'est quand :", &whens);
                // Un PC sans veille ne la propose pas.
                let thens: Vec<_> = THENS.iter().enumerate().filter(|(_, (w, _))| *w != Then::Sleep || after::can_sleep()).map(|(i, (w, l))| (10 + i, *l, *w == wish.then)).collect();
                chips(self, g, "Et ensuite :", &thens);
                inner.take_top(14.0);
                let fini = match wish.when {
                    When::Closed => "Il doit se fermer complètement, pas seulement disparaître de l'écran.",
                    When::Quiet => "Une minute sans toucher au processeur, au disque ni à la carte graphique. S'il n'a pas commencé, je l'attends.",
                };
                let next = match wish.then {
                    Then::Tell => "Garde Gestionnaire ouvert ou réduit.",
                    Then::Sleep => "Tu auras 60 secondes pour annuler.",
                    Then::Off => "Tu auras 60 secondes pour annuler. S'il reste un document à enregistrer, Windows attendra.",
                };
                g.paragraph(&utf16(&format!("{fini} {next}")), inner, Font::Small, t.soft, Align::Left);
                button(self, g, &mut low, "C'est parti", YES, Tone::Accent);
                button(self, g, &mut low, "Annuler", NO, Tone::Plain);
            }
            Sheet::Count { title, then, until } => {
                let left = (until - self.ui.now).max(0.0);
                let ring = inner.take_right(96.0);
                let (x, y) = (ring.right() - 44.0, inner.y + 48.0);
                g.ring(x, y, 40.0, 5.0, t.line);
                g.arc(x, y, 40.0, 0.0, (left / COUNT) as f32, 5.0, t.accent);
                g.text(&format!("{:.0}", left.ceil()), Rect::new(x - 40.0, y - 22.0, 80.0, 44.0), Font::Huge, t.text, Align::Center);
                g.text(if *then == Then::Off { "Le PC va s'éteindre" } else { "Le PC va se mettre en veille" }, inner.take_top(34.0), Font::Big, t.text, Align::Left);
                inner.take_top(6.0);
                let more = if *then == Then::Off { " Enregistre ce qui est ouvert." } else { "" };
                g.paragraph(&utf16(&format!("{title} a fini.{more}")), inner, Font::Body, t.soft, Align::Left);
                button(self, g, &mut low, "Annuler", NO, Tone::Accent);
                button(self, g, &mut low, "Tout de suite", YES, Tone::Plain);
            }
            Sheet::Over { title, text } => {
                let i = inner.take_left(52.0);
                g.circle(i.x + 18.0, i.y + 24.0, 18.0, t.good.alpha(0.18));
                g.icon('\u{E73E}', i.x + 18.0, i.y + 24.0, Font::Icon, t.good);
                g.text(title, inner.take_top(30.0), Font::Big, t.text, Align::Left);
                g.text(text, inner.take_top(24.0), Font::Body, t.soft, Align::Left);
                button(self, g, &mut low, "OK", YES, Tone::Accent);
            }
            Sheet::Run { text, admin, error, busy } => {
                g.text("Nouvelle tâche", inner.take_top(32.0), Font::Big, t.text, Align::Left);
                g.text("Un programme, un dossier, un document ou une adresse web.", inner.take_top(26.0), Font::Small, t.soft, Align::Left);
                inner.take_top(8.0);
                let field = inner.take_top(38.0);
                g.round(field, 8.0, t.field);
                g.outline(field, 8.0, 1.5, if error.is_empty() { t.accent } else { t.danger });
                let place = field.inset(12.0, 0.0);
                if text.is_empty() {
                    g.text("notepad", place.shift(5.0, 0.0), Font::Body, t.faint, Align::Left);
                }
                self.paint_input(g, place, text, Font::Body);
                inner.take_top(6.0);
                let mut line = inner.take_top(36.0);
                if error.is_empty() {
                    let act = Act::Button(AS_ADMIN);
                    let label = "Avec les droits d'administrateur";
                    self.ui.zone_as(Rect { w: g.width(label, Font::Small) + 34.0, ..line }, act, Cursor::Hand);
                    self.ui.check(g, line.x + 10.0, line.cy(), act, *admin);
                    line.take_left(30.0);
                    g.text(label, line, Font::Small, t.text, Align::Left);
                } else {
                    g.text(error, line, Font::Small, t.danger, Align::Left);
                }
                button(self, g, &mut low, if *busy { "Un instant…" } else { "Lancer" }, YES, Tone::Accent);
                button(self, g, &mut low, "Annuler", NO, Tone::Plain);
            }
        }
        self.sheet = Some(sheet);
    }
}

fn zero(bytes: f64) -> String {
    if bytes < 1024.0 { "0 Ko/s".into() } else { rate(bytes) }
}

/// « NVIDIA GeForce RTX 3060 Laptop GPU » → « RTX 3060 ».
fn short_card(name: &str) -> String {
    let mut s = name.to_owned();
    for w in ["NVIDIA ", "GeForce ", " Laptop GPU", "AMD ", "(TM)", "(R)", "Intel "] {
        s = s.replace(w, "");
    }
    if name.contains("Intel") { format!("Intel {}", s.trim()) } else { s.trim().to_owned() }
}

/// Le logo, dessiné : un battement de cœur sur fond de soleil couchant.
pub fn mark(g: &mut Gfx, r: Rect) {
    let u = r.w / 22.0;
    g.gradient(r, 6.5 * u, rgb(0xFFB020), rgb(0xF0532D), true);
    let points = [(3.6, 12.0), (7.0, 12.0), (9.2, 6.0), (12.6, 16.6), (14.8, 12.0), (18.4, 12.0)].map(|(x, y)| (r.x + x * u, r.y + y * u));
    g.curve(&points, r.bottom(), 2.0 * u, rgb(0xffffff), rgba(0, 0.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaks_plainly() {
        assert_eq!((percent(0.0).as_str(), percent(0.004).as_str(), percent(0.257).as_str()), ("0 %", "0,4 %", "26 %"));
        assert_eq!((bits(0.0).as_str(), bits(1.25e6).as_str(), bits(2.4e8).as_str()), ("0 Kbit/s", "10 Mbit/s", "1,9 Gbit/s"));
        assert_eq!((rate(10.0).as_str(), zero(10.0).as_str()), ("0", "0 Ko/s"));
        assert_eq!((short_card("NVIDIA GeForce RTX 3060 Laptop GPU").as_str(), short_card("Intel(R) UHD Graphics").as_str()), ("RTX 3060", "Intel UHD Graphics"));
    }
}
