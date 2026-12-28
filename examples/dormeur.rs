//! Un programme qui ne fait rien, pour essayer de l'arrêter. Il part seul au bout d'une minute.
//! `dormeur travaille` occupe un cœur ; `dormeur enfant` lance une copie de lui-même.
fn main() {
    let what = std::env::args().nth(1).unwrap_or_default();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    if what == "enfant" {
        let _ = std::process::Command::new(std::env::current_exe().unwrap()).spawn();
    }
    while std::time::Instant::now() < end {
        if what != "travaille" {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
