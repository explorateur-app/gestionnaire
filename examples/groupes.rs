//! Affiche les programmes vus et le coût d'une mesure complète.
use gestionnaire::probe::Probe;
use gestionnaire::watch::Eye;
use std::time::Instant;

fn main() {
    let t = Instant::now();
    let mut eye = Eye::new(Probe::new());
    let new = t.elapsed();
    eye.look();
    println!("préparation {new:?}, première mesure prête à {:?}", t.elapsed());
    let mut spent = Vec::new();
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(700));
        let t = Instant::now();
        eye.look();
        spent.push(t.elapsed().as_secs_f64() * 1e3);
    }
    println!("mesures suivantes : {spent:.1?} ms");
    let (s, _) = eye.look();
    let mut g = s.groups;
    g.sort_by_key(|g| (g.kind, std::cmp::Reverse(g.load.memory)));
    println!("{} programmes, {} processus", g.len(), s.processes);
    for g in &g {
        println!("{:?} {:<38.38} {:>3} proc {:>6} Mo {:>5.1} % f{} {:<20.20} {}", g.kind, g.title, g.members.len(), g.load.memory >> 20, g.load.cpu * 100.0, g.windows.len(), g.maker, g.members[0].name);
    }
}
