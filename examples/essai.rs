//! Pilote le gestionnaire en mémoire, sans fenêtre, et enregistre des captures.
//!
//! `essai <dossier des captures> <étape>…`, par exemple :
//! `taille:1080,720 demo onglet:1 clic:400,200 photo:performances`
//!
//! Sans `reel`, le PC est inventé : aucun vrai programme n'est montré ni touché.

use gestionnaire::act::Target;
use gestionnaire::after::{Subject, Then, When, Wish};
use gestionnaire::app::{App, Res, Sheet, TABS, id_of};
use gestionnaire::format::{SECOND, days_ago, now};
use gestionnaire::gfx::{Gfx, Rect};
use gestionnaire::journal::{Cause, Fact, merge};
use gestionnaire::probe::{Disk, Gpu, Memory, Net, Probe};
use gestionnaire::services::{Service, State};
use gestionnaire::settings::Settings;
use gestionnaire::setup::{self, Glance, Page, Setup};
use gestionnaire::startup::{Entry, Source};
use gestionnaire::theme::Mode;
use gestionnaire::wake::Waker;
use gestionnaire::watch::{Eye, Group, Kind, Load, Point, Proc, Snap, Top};
use gestionnaire::window::{Ask, Screen};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MB: u64 = 1 << 20;

/// `ECHELLE=2` donne des captures deux fois plus fines.
fn scale() -> f32 {
    std::env::var("ECHELLE").ok().and_then(|v| v.parse().ok()).unwrap_or(1.25)
}

fn px(v: f32) -> u32 {
    (v * scale()).round() as u32
}

/// Nom, dossier, genre, processus, mémoire en Mo, processeur en %, fichiers en Mo/s, graphique en %.
type Made = (&'static str, &'static str, Kind, usize, u64, f32, f64, f32);

const PEOPLE: [Made; 24] = [
    ("Google Chrome", r"C:\Program Files\Google\Chrome\Application\chrome.exe", Kind::App, 18, 2380, 11.4, 0.6, 9.0),
    ("Un grand jeu", r"C:\demo\jeu.exe", Kind::App, 2, 3650, 21.8, 14.2, 61.0),
    ("Discord", r"C:\demo\discord.exe", Kind::App, 6, 612, 1.3, 0.1, 2.1),
    ("Bloc-notes", r"C:\Windows\System32\notepad.exe", Kind::App, 1, 42, 0.0, 0.0, 0.0),
    ("Vieux logiciel", r"C:\demo\vieux.exe", Kind::App, 1, 388, 0.0, 0.0, 0.0),
    ("Steam", r"C:\demo\steam.exe", Kind::Back, 9, 355, 0.3, 2.4, 0.0),
    ("Microsoft Edge", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", Kind::Back, 7, 146, 0.0, 0.0, 0.0),
    ("Spotify", r"C:\demo\spotify.exe", Kind::Back, 5, 231, 0.6, 0.0, 0.0),
    ("Services NVIDIA", r"C:\demo\nv.exe", Kind::Back, 4, 50, 0.1, 0.0, 0.0),
    ("Microsoft OneDrive", r"C:\demo\onedrive.exe", Kind::Back, 1, 88, 0.0, 0.0, 0.0),
    ("Pilote audio", r"C:\demo\audio.exe", Kind::Back, 2, 24, 0.0, 0.0, 0.0),
    ("sauvegarde.py (Python)", r"C:\demo\python.exe", Kind::Back, 1, 31, 0.0, 0.0, 0.0),
    ("Services de Windows", r"C:\Windows\System32\svchost.exe", Kind::Windows, 88, 640, 0.9, 0.3, 0.0),
    ("Antivirus de Windows", r"C:\Windows\System32\SecurityHealthSystray.exe", Kind::Windows, 4, 268, 0.7, 1.1, 0.0),
    ("Affichage des fenêtres", r"C:\Windows\System32\dwm.exe", Kind::Windows, 1, 96, 1.8, 0.0, 6.5),
    ("Explorateur Windows", r"C:\Windows\explorer.exe", Kind::Windows, 1, 164, 0.2, 0.0, 0.0),
    ("Index de recherche", r"C:\Windows\System32\SearchIndexer.exe", Kind::Windows, 3, 58, 0.0, 0.2, 0.0),
    ("Mises à jour de Windows", r"C:\Windows\servicing\TrustedInstaller.exe", Kind::Windows, 2, 47, 0.0, 0.0, 0.0),
    ("Menu Démarrer", r"C:\Windows\System32\x.exe", Kind::Windows, 1, 55, 0.0, 0.0, 0.0),
    ("Son de Windows", r"C:\Windows\System32\audiodg.exe", Kind::Windows, 1, 21, 0.3, 0.0, 0.0),
    ("Impression", r"C:\Windows\System32\spoolsv.exe", Kind::Windows, 1, 9, 0.0, 0.0, 0.0),
    ("Client de Windows", r"C:\Windows\System32\csrss.exe", Kind::Windows, 2, 5, 0.0, 0.0, 0.0),
    ("Sécurité des comptes", r"C:\Windows\System32\lsass.exe", Kind::Windows, 2, 17, 0.0, 0.0, 0.0),
    ("Système", "", Kind::Windows, 1, 1, 0.4, 0.2, 0.0),
];

/// Un nombre entre 0 et 1, toujours le même pour la même place.
fn noise(i: usize, k: usize) -> f32 {
    let mut x = (i as u64 * 1_000_003 + k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) & 0xffff) as f32 / 65535.0
}

/// Une valeur qui ondule autour de `mid`, avec une bosse vers `peak`.
fn wave(i: usize, k: usize, mid: f32, peak: usize) -> f32 {
    let slow = (i as f32 / 23.0 + k as f32).sin() * 0.06 + (i as f32 / 7.0).sin() * 0.03;
    let bump = 0.55 * (-((i as f32 - peak as f32) / 9.0).powi(2)).exp();
    (mid + slow + bump + (noise(i, k) - 0.5) * 0.07).clamp(0.01, 0.99)
}

fn made() -> (Snap, Vec<Point>) {
    let mut pid = 900;
    let groups: Vec<Group> = PEOPLE
        .iter()
        .map(|&(title, path, kind, n, memory, cpu, disk, gpu)| {
            let file = path.rsplit('\\').next().unwrap_or("").to_owned();
            let path: Option<Arc<std::path::Path>> = (!path.is_empty()).then(|| std::path::Path::new(path).into());
            let whole = Load { cpu: cpu / 100.0, memory: memory * MB, disk: disk * MB as f64, gpu: gpu / 100.0 };
            let roles = ["Accueil de l'exemple", "Page", "Affichage", "Page", "Réseau", "Extension", "Page", "Son"];
            let members = (0..n)
                .map(|i| {
                    pid += 412;
                    // Le premier prend la moitié, les autres se partagent le reste.
                    let part = if n == 1 { 1.0 } else if i == 0 { 0.5 } else { 0.5 / (n - 1) as f64 };
                    let load = Load { cpu: whole.cpu * part as f32, memory: (whole.memory as f64 * part) as u64, disk: whole.disk * part, gpu: whole.gpu * part as f32 };
                    Proc { at: Target { pid, created: pid as i64 }, parent: 0, name: if file.is_empty() { "System".into() } else { file.clone() }, role: if n > 4 { roles[i % 8].into() } else { String::new() }, path: path.clone(), load, calm: load, threads: 24, handles: 610, suspended: title == "Microsoft OneDrive" }
                })
                .collect();
            let about = match title {
                "Google Chrome" => "Le navigateur de Google. Un processus par onglet et par extension.",
                "Services de Windows" => "Une boîte qui contient des services : réseau, son, mises à jour…",
                "Affichage des fenêtres" => "Dessine toutes les fenêtres à l'écran. Monte quand l'écran bouge beaucoup.",
                _ => "",
            };
            let vital = matches!(title, "Système" | "Client de Windows" | "Sécurité des comptes");
            Group { key: title.into(), title: title.into(), maker: "Éditeur d'exemple".into(), about, kind, path, load: whole, calm: whole, members, windows: if kind == Kind::App { vec![(0, title.into())] } else { vec![] }, hung: title == "Vieux logiciel" && std::env::var_os("BLOQUE").is_some(), vital }
        })
        .collect();
    let top = |a: (&str, f32), b: (&str, f32), c: (&str, f32)| -> Top { [a, b, c].map(|(n, v)| (n.into(), v)) };
    let points: Vec<Point> = (0..600)
        .map(|i| {
            let cpu = wave(i, 1, 0.34, 572);
            let game = if (540..600).contains(&i) { 0.6 } else { 0.35 };
            Point {
                time: i as f64,
                cpu,
                memory: 0.62 + 0.05 * (i as f32 / 80.0).sin() + 0.01 * noise(i, 3),
                disks: vec![(0, wave(i, 4, 0.10, 560) * 0.8, 14e6 * noise(i, 5) as f64, 6e6 * noise(i, 6) as f64), (1, wave(i, 7, 0.03, 200) * 0.5, 2e6 * noise(i, 8) as f64, 0.0)],
                nets: vec![(1, 6.2e6 * wave(i, 9, 0.35, 580) as f64, 0.7e6 * wave(i, 10, 0.3, 300) as f64)],
                gpus: vec![(1, wave(i, 11, 0.42, 575), 0.55)],
                by_cpu: top(("Un grand jeu", cpu * game), ("Google Chrome", cpu * 0.22), ("Affichage des fenêtres", 0.018)),
                by_memory: top(("Un grand jeu", 3650.0 * MB as f32), ("Google Chrome", 2380.0 * MB as f32), ("Services de Windows", 640.0 * MB as f32)),
                by_disk: top(("Un grand jeu", 14.2 * MB as f32), ("Steam", 2.4 * MB as f32), ("Antivirus de Windows", 1.1 * MB as f32)),
                by_gpu: top(("Un grand jeu", 0.61), ("Google Chrome", 0.09), ("Affichage des fenêtres", 0.065)),
            }
        })
        .collect();
    let last = points.last().unwrap();
    let snap = Snap {
        cpu: 0.41,
        calm_cpu: 0.41,
        calm_disk: 0.1,
        cores: (0..12).map(|i| (0.18 + 0.62 * noise(i, 20)).min(0.95)).collect(),
        mhz: 4210.0,
        memory: Memory { total: 16 << 30, used: (last.memory as f64 * (16u64 << 30) as f64) as u64, cached: 4 << 30, promised: 13 << 30, promise_limit: 24 << 30 },
        disks: vec![Disk { index: 0, model: "SSD d'exemple 512 Go".into(), letters: "C:".into(), size: 512_110_190_592, busy: last.disks[0].1, read: last.disks[0].2, written: last.disks[0].3 }, Disk { index: 1, model: "Disque d'exemple 1 To".into(), letters: "D:".into(), size: 1_000_204_886_016, busy: last.disks[1].1, read: 0.0, written: 0.0 }],
        nets: vec![Net { id: 1, name: "Wi-Fi".into(), wifi: true, down: last.nets[0].1, up: last.nets[0].2, speed: 1_200_000_000 }],
        gpus: vec![Gpu { id: 1, name: "NVIDIA GeForce RTX 4060".into(), busy: 0.63, used: 4500 * MB, total: 8 << 30, shared: 310 * MB, heat: 64.0, engines: vec![("3D".into(), 0.63), ("Copy".into(), 0.04), ("VideoDecode".into(), 0.12), ("VideoEncode".into(), 0.0)] }],
        processes: groups.iter().map(|g| g.members.len()).sum(),
        threads: 3412,
        handles: 148_220,
        groups,
    };
    (snap, points)
}

/// Un PC inventé, pour les captures publiques.
fn show_off(app: &mut App) {
    let (snap, points) = made();
    let last = points.len() - 1;
    for (i, p) in points.into_iter().enumerate() {
        if i == last { app.measured(snap.clone(), p) } else { app.past.push(p) }
    }
    app.admin = false;
    app.processor = "Processeur d'exemple, 6 cœurs".into();
    app.replaced = false;
    let entry = |title: &str, maker: &str, exe: &str, on, mb: u64, source, keep| Entry { source, id: title.into(), title: title.into(), maker: maker.into(), exe: Some(exe.into()), on, memory: mb * MB, keep };
    app.startup = Some(vec![
        entry("Discord", "Discord Inc.", r"C:\demo\discord.exe", true, 612, Source::User, false),
        entry("Steam", "Valve Corporation", r"C:\demo\steam.exe", true, 355, Source::User, false),
        entry("Microsoft Edge", "Microsoft Corporation", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", true, 146, Source::User, false),
        entry("Sécurité Windows", "Microsoft Corporation", r"C:\Windows\System32\SecurityHealthSystray.exe", true, 9, Source::Machine, true),
        entry("Pilote audio", "Realtek", r"C:\demo\audio.exe", true, 24, Source::Machine, false),
        entry("Spotify", "Spotify AB", r"C:\demo\spotify.exe", false, 0, Source::User, false),
    ]);
    // Hier et avant-hier : les heures inventées sont toujours passées.
    let day = |days: i64, h: i64, min: i64| days_ago(now(), days) + (h * 3600 + min * 60) * SECOND;
    let fact = |at, what, seconds, who: &[(&str, f64)], note: &str| Fact { at, what, seconds, count: 1, who: who.iter().map(|(n, v)| ((*n).into(), *v)).collect(), path: None, note: note.into() };
    let gb = (1u64 << 30) as f64;
    app.facts = Some(merge(
        vec![],
        vec![
            fact(day(1, 21, 14), Cause::Cpu, 48, &[("Un grand jeu", 0.62), ("Google Chrome", 0.21)], ""),
            fact(day(1, 20, 2), Cause::Memory, 190, &[("Google Chrome", 6.4 * gb), ("Un grand jeu", 3.9 * gb)], ""),
            fact(day(1, 18, 40), Cause::Hung, 12, &[("Vieux logiciel", 0.0)], ""),
            fact(day(1, 11, 5), Cause::Disk, 75, &[("Steam", 212e6)], ""),
            fact(day(5, 22, 31), Cause::Blue, 0, &[("Un grand jeu", 0.0), ("Discord", 0.0), ("Google Chrome", 0.0)], "0x116"),
            fact(day(5, 19, 8), Cause::Crash, 0, &[("Vieux logiciel", 0.0)], "vieux.dll"),
            fact(day(5, 17, 50), Cause::Crash, 0, &[("Vieux logiciel", 0.0)], "vieux.dll"),
        ],
        now(),
    ));
    let service = |name: &str, title: &str, state, start, maker: &str, windows| Service { name: name.into(), title: title.into(), state, pid: if state == State::On { 4120 } else { 0 }, start, maker: maker.into(), windows, stops: true };
    app.services = Some(vec![
        service("Audiosrv", "Audio Windows", State::On, "Automatique", "Microsoft Corporation", true),
        service("Dhcp", "Client DHCP", State::On, "Automatique", "Microsoft Corporation", true),
        service("ExempleMaj", "Mises à jour d'un logiciel", State::On, "Automatique", "Éditeur d'exemple", false),
        service("Fax", "Télécopie", State::Off, "À la demande", "Microsoft Corporation", true),
        service("Spooler", "Spouleur d'impression", State::On, "Automatique", "Microsoft Corporation", true),
        service("SteamService", "Steam Client Service", State::Off, "À la demande", "Valve Corporation", false),
        service("WSearch", "Windows Search", State::Moving, "Automatique", "Microsoft Corporation", true),
    ]);
    app.redraw();
}

/// Rectangle élargi à des pixels entiers, comme le fait la fenêtre.
fn whole(r: Rect, app: &App) -> Rect {
    let (x, y) = ((r.x * scale()).floor() / scale(), (r.y * scale()).floor() / scale());
    let r = Rect::new(x, y, (r.right() * scale()).ceil() / scale() - x, (r.bottom() * scale()).ceil() / scale() - y);
    r.clip(&Rect::new(0.0, 0.0, app.size.0, app.size.1))
}

/// Vit et dessine pendant `ms`, en ne repeignant que ce qui a changé, comme la fenêtre.
fn turn(app: &mut App, g: &mut Gfx, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        app.woken();
        app.tick();
        if let Some(r) = app.ui.dirty() {
            app.paint(g, whole(r, app));
        }
        app.asks.drain(..).filter(|a| *a != Ask::Theme).for_each(|a| println!("demande : {a:?}"));
        // Une image peut en appeler une autre : le survol change quand la page change.
        let late = Instant::now() > end;
        if late && (app.ui.dirty().is_none() || Instant::now() > end + Duration::from_secs(1)) {
            break;
        }
        if !late {
            std::thread::sleep(Duration::from_millis(4));
        }
    }
}

/// Dessine une page de l'installation.
fn pose(out: &str, name: &str, mode: Mode) {
    let page = match name {
        "choisir" => Page::Choose,
        "travail" => Page::Working,
        "fait" => Page::Done,
        "retirer" => Page::Remove,
        "retire" => Page::Removed,
        _ => Page::Failed("Le disque est plein.".into()),
    };
    let mut s = Setup::new(matches!(page, Page::Remove | Page::Removed), Waker::default(), true);
    s.page = page;
    s.mode = mode;
    s.replace = true;
    s.restyle();
    // Le PC inventé, comme dans les autres captures publiques.
    s.seen = Some(Glance { cpu: 0.41, memory: 0.64, processes: 163, millis: 6.0, hungry: "Un grand jeu prend 3,6 Go".into() });
    let mut g = Gfx::offscreen(px(setup::SIZE.0), px(setup::SIZE.1), scale()).unwrap();
    s.paint(&mut g, Rect::default());
    g.save_png(&format!("{out}\\pose-{name}.png")).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (out, steps) = args.split_first().expect("dossier des captures");
    gestionnaire::shell::start_com();
    let mut settings = Settings::load();
    if let Some(t) = steps.iter().find_map(|s| s.strip_prefix("theme:")) {
        settings.mode = if t == "clair" { Mode::Light } else { Mode::Dark };
    }
    let start = Instant::now();
    let mut app = App::new(settings, Waker::default(), !steps.iter().any(|s| s == "anime"));
    let mut g = Gfx::offscreen(px(app.size.0), px(app.size.1), scale()).unwrap();
    turn(&mut app, &mut g, 0);
    println!("premier dessin : {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    let mut eye = None;
    for step in steps {
        let (what, value) = step.split_once(':').unwrap_or((step, ""));
        let n: Vec<f32> = value.split(',').filter_map(|v| v.parse().ok()).collect();
        match what {
            "taille" => {
                app.size = (n[0], n[1]);
                g = Gfx::offscreen(px(n[0]), px(n[1]), scale()).unwrap();
                app.lost_graphics();
            }
            "demo" => show_off(&mut app),
            // Le vrai PC : à garder pour soi.
            "reel" => {
                let eye = eye.get_or_insert_with(|| Eye::new(Probe::new()));
                for _ in 0..n.first().map_or(2, |n| *n as usize) {
                    let (s, p) = eye.look();
                    app.measured(s, p);
                    turn(&mut app, &mut g, 400);
                }
            }
            // Il remplace celui de Windows, dans une version dépassée.
            "depasse" => {
                (app.replaced, app.old) = (true, true);
                app.redraw();
            }
            "onglet" => {
                // Sans relire le vrai PC par-dessus la démonstration.
                app.tab = TABS[n[0] as usize].0;
                app.redraw();
            }
            // « attendre:Steam,1,2 » : fini quand il ne travaille plus, puis éteindre. Rien n'est éteint pour de vrai.
            "attendre" => {
                let mut v = value.split(',');
                let title = v.next().unwrap_or("");
                let g = app.snap.as_ref().and_then(|s| s.groups.iter().find(|g| g.title == title)).unwrap();
                let when = if v.next() == Some("1") { When::Quiet } else { When::Closed };
                let then = [Then::Tell, Then::Sleep, Then::Off][v.next().map_or(0, |n| n.parse().unwrap())];
                let wish = Wish { subject: Subject::Whole(g.key.clone()), title: title.into(), path: g.path.clone(), when, then };
                app.wait_for(wish);
            }
            // Le programme attendu se ferme.
            "finit" => {
                let (mut s, p) = made();
                s.groups.retain(|g| g.title != value);
                let end = Instant::now() + Duration::from_secs(8);
                while app.vigil.is_some() && Instant::now() < end {
                    app.measured(s.clone(), p[599].clone());
                    turn(&mut app, &mut g, 500);
                }
            }
            // Le compte à rebours arrive à sa fin.
            "presse" => {
                if let Some(Sheet::Count { until, .. }) = &mut app.sheet {
                    *until = app.started.elapsed().as_secs_f64() + n[0] as f64;
                }
            }
            "ferme" => println!("peut fermer : {}", app.may_close()),
            "va" => app.go(TABS[n[0] as usize].0),
            "ressource" => [Res::Cpu, Res::Memory, Res::Disk(0), Res::Net(1), Res::Gpu(1)][n[0] as usize].clone_into(&mut app.res),
            "tout" => app.redraw(),
            "choisit" => app.pick = app.snap.as_ref().and_then(|s| s.groups.iter().find(|g| g.title == value)).map(id_of),
            // Par le nom de son fichier, avec tout son groupe ou ce seul processus.
            "fichier" => app.pick = app.snap.as_ref().and_then(|s| s.groups.iter().find(|g| g.members[0].name == value)).map(id_of),
            "ouvre" => {
                let id = app.snap.as_ref().and_then(|s| s.groups.iter().find(|g| g.title == value)).map(id_of);
                id.into_iter().for_each(|id| app.twist(id));
                app.redraw();
            }
            "attends" => turn(&mut app, &mut g, value.parse().unwrap()),
            "clic" => {
                app.mouse_move(n[0], n[1]);
                app.mouse_down(n[0], n[1]);
                turn(&mut app, &mut g, 0);
                app.mouse_up(n[0], n[1]);
            }
            "droit" => {
                app.mouse_move(n[0], n[1]);
                app.right_click(n[0], n[1]);
            }
            "bouge" => app.mouse_move(n[0], n[1]),
            "molette" => app.wheel(n[0]),
            "tape" => value.chars().for_each(|c| app.typed(c)),
            "touche" => {
                app.key(n[0] as u16, false, false);
            }
            "etat" => println!("{:?} · {} lignes · choisi {:?} · recherche {:?} · message {:?} · verdict {:?}", app.tab, app.lines.len(), app.picked().map(|p| p.0.title.clone()), app.query, app.toast.as_ref().map(|t| &t.text), app.verdict()),
            "pose" => pose(out, value, app.s.mode),
            "photo" => g.save_png(&format!("{out}\\{value}.png")).unwrap(),
            // Repeindre par morceaux doit donner la même image que tout repeindre.
            "traces" => {
                let before = g.pixels();
                let now = app.ui.now;
                app.paint_at(&mut g, Rect::new(0.0, 0.0, app.size.0, app.size.1), now);
                let after = g.pixels();
                let bad = before.chunks_exact(4).zip(after.chunks_exact(4)).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 6)).count();
                println!("traces {value} : {bad} pixels");
            }
            // Au repos, plus rien ne doit demander à être repeint.
            "repos" => {
                let mut n = 0;
                let end = Instant::now() + Duration::from_millis(600);
                while Instant::now() < end {
                    app.woken();
                    app.tick();
                    if let Some(r) = app.ui.dirty() {
                        n += 1;
                        app.paint(&mut g, whole(r, &app));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                println!("repos {value} : {n} dessins, prochaine échéance {:?}", app.next_tick());
            }
            "chrono" => {
                let all = Rect::new(0.0, 0.0, app.size.0, app.size.1);
                let mut t: Vec<f64> = (0..40)
                    .map(|_| {
                        let s = Instant::now();
                        app.paint(&mut g, all);
                        s.elapsed().as_secs_f64() * 1000.0
                    })
                    .collect();
                t.sort_by(f64::total_cmp);
                println!("dessin complet {value} : médiane {:.1} ms, pire {:.1} ms", t[20], t[39]);
            }
            "anime" | "theme" => {}
            _ => panic!("étape inconnue : {step}"),
        }
        turn(&mut app, &mut g, 0);
    }
}
