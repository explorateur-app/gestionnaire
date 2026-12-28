//! Réglages, dans un petit fichier lisible.

use crate::theme::{ACCENTS, Mode};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// Applications, arrière-plan, Windows.
    Kinds,
    /// Tous les programmes ensemble, le plus gourmand en premier.
    Mixed,
    /// Chaque processus à part.
    Flat,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Name,
    Cpu,
    Memory,
    Files,
    Gpu,
}

pub const VIEWS: [View; 3] = [View::Kinds, View::Mixed, View::Flat];
pub const SORTS: [Sort; 5] = [Sort::Name, Sort::Cpu, Sort::Memory, Sort::Files, Sort::Gpu];
/// Nom, secondes entre deux mesures.
pub const SPEEDS: [(&str, f64); 4] = [("Rapide", 0.5), ("Normale", 1.0), ("Lente", 3.0), ("En pause", 0.0)];

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub mode: Mode,
    pub accent: usize,
    pub view: View,
    pub sort: Sort,
    /// Le plus petit en premier.
    pub up: bool,
    pub speed: usize,
    /// Toujours devant les autres fenêtres.
    pub top: bool,
    /// Services : seulement ceux qui ne viennent pas de Microsoft.
    pub others: bool,
    /// Position et taille de la fenêtre, en pixels.
    pub window: Option<[i32; 4]>,
    pub maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { mode: Mode::Auto, accent: 3, view: View::Kinds, sort: Sort::Cpu, up: false, speed: 1, top: false, others: false, window: None, maximized: false }
    }
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("GESTIONNAIRE_DONNEES").map(PathBuf::from);
    base.unwrap_or_else(|| PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Gestionnaire"))
}

fn file() -> PathBuf {
    data_dir().join("reglages.ini")
}

const MODES: [Mode; 3] = [Mode::Auto, Mode::Dark, Mode::Light];

fn place<T: PartialEq>(all: &[T], one: &T) -> usize {
    all.iter().position(|x| x == one).unwrap_or(0)
}

impl Settings {
    pub fn load() -> Settings {
        Settings::parse(&std::fs::read_to_string(file()).unwrap_or_default())
    }

    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let n = value.parse::<usize>().ok();
            let on = value == "1";
            match (key, n) {
                ("theme", Some(n)) => s.mode = MODES[n.min(2)],
                ("accent", Some(n)) => s.accent = n.min(ACCENTS.len() - 1),
                ("vue", Some(n)) => s.view = VIEWS[n.min(2)],
                ("tri", Some(n)) => s.sort = SORTS[n.min(4)],
                // Une pause ne survit pas à la fermeture : la liste paraîtrait cassée.
                ("vitesse", Some(n)) => s.speed = if n < 3 { n } else { 1 },
                ("croissant", _) => s.up = on,
                ("devant", _) => s.top = on,
                ("autres", _) => s.others = on,
                ("agrandie", _) => s.maximized = on,
                ("fenetre", _) => {
                    let v: Vec<i32> = value.split(',').filter_map(|n| n.parse().ok()).collect();
                    s.window = v.try_into().ok();
                }
                _ => {}
            }
        }
        s
    }

    fn encode(&self) -> String {
        let mut o = format!(
            "theme={}\naccent={}\nvue={}\ntri={}\ncroissant={}\nvitesse={}\ndevant={}\nautres={}\nagrandie={}\n",
            place(&MODES, &self.mode),
            self.accent,
            place(&VIEWS, &self.view),
            place(&SORTS, &self.sort),
            self.up as u8,
            self.speed,
            self.top as u8,
            self.others as u8,
            self.maximized as u8
        );
        if let Some([x, y, w, h]) = self.window {
            o += &format!("fenetre={x},{y},{w},{h}\n");
        }
        o
    }

    /// Écrit à côté puis remplace : une coupure ne laisse jamais un fichier à moitié écrit.
    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(data_dir())?;
        let temp = data_dir().join(format!("reglages.{}.tmp", std::process::id()));
        std::fs::write(&temp, self.encode())?;
        std::fs::rename(temp, file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_bad_values() {
        let s = Settings { mode: Mode::Light, accent: 2, view: View::Flat, sort: Sort::Gpu, up: true, speed: 2, top: true, others: true, window: Some([-5, 6, 900, 700]), maximized: true };
        assert_eq!(Settings::parse(&s.encode()), s);
        let odd = Settings::parse("theme=9\naccent=900\nfenetre=1,2\nvitesse=3\ntri=x\nn'importe quoi");
        assert_eq!((odd.window, odd.speed, odd.sort), (None, 1, Sort::Cpu));
    }
}
