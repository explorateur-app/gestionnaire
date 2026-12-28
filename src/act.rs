//! Agir sur un programme : le fermer, l'arrêter, le mettre en pause, changer sa priorité.
//!
//! Windows réutilise les numéros de processus. Chaque action vérifie donc l'heure de
//! naissance : jamais un autre programme à la place de celui qu'on a choisi.

use crate::known;
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use windows::core::{BOOL, HSTRING, PWSTR};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> NTSTATUS;
    fn NtResumeProcess(process: HANDLE) -> NTSTATUS;
}

/// Un processus précis : son numéro et sa date de naissance.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Target {
    pub pid: u32,
    pub created: i64,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Fail {
    /// Il faut être administrateur.
    Denied,
    /// Déjà parti.
    Gone,
    /// Windows s'arrêterait avec lui.
    Vital,
    Other(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Deed {
    End,
    Suspend,
    Resume,
    High,
    Normal,
    Low,
}

const DEEDS: [(Deed, &str); 6] = [(Deed::End, "finir"), (Deed::Suspend, "pause"), (Deed::Resume, "reprendre"), (Deed::High, "haute"), (Deed::Normal, "normale"), (Deed::Low, "basse")];

impl Deed {
    pub fn code(self) -> &'static str {
        DEEDS.iter().find(|d| d.0 == self).map_or("", |d| d.1)
    }

    pub fn from_code(code: &str) -> Option<Deed> {
        DEEDS.iter().find(|d| d.1 == code).map(|d| d.0)
    }

    fn access(self) -> PROCESS_ACCESS_RIGHTS {
        PROCESS_QUERY_LIMITED_INFORMATION
            | match self {
                Deed::End => PROCESS_TERMINATE,
                Deed::Suspend | Deed::Resume => PROCESS_SUSPEND_RESUME,
                _ => PROCESS_SET_INFORMATION,
            }
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn born(h: HANDLE) -> i64 {
    let mut t = [FILETIME::default(); 4];
    let [a, b, c, d] = &mut t;
    unsafe {
        let _ = GetProcessTimes(h, a, b, c, d);
    }
    (t[0].dwHighDateTime as i64) << 32 | t[0].dwLowDateTime as i64
}

fn failure(e: windows::core::Error) -> Fail {
    match WIN32_ERROR::from_error(&e) {
        Some(ERROR_ACCESS_DENIED) => Fail::Denied,
        Some(ERROR_INVALID_PARAMETER) => Fail::Gone,
        _ => Fail::Other(e.message()),
    }
}

fn open(t: Target, access: PROCESS_ACCESS_RIGHTS) -> Result<Handle, Fail> {
    let h = Handle(unsafe { OpenProcess(access, false, t.pid) }.map_err(failure)?);
    if born(h.0) != t.created { Err(Fail::Gone) } else { Ok(h) }
}

/// Chemin d'un processus ouvert, ou vide.
fn path(h: &Handle) -> PathBuf {
    let (mut name, mut len) = ([0u16; 1024], 1024);
    let done = unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len) };
    if done.is_ok() { String::from_utf16_lossy(&name[..len as usize]).into() } else { PathBuf::new() }
}

/// Windows s'arrêterait-il avec lui ? Demandé à Windows, en plus de la liste connue.
fn is_vital(h: &Handle) -> bool {
    let mut critical = BOOL::default();
    let name = path(h).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let listed = !name.is_empty() && known::is_vital(&known::stem(&name)) && crate::system::below(&path(h), &crate::system::windows());
    listed || unsafe { IsProcessCritical(h.0, &mut critical) }.is_ok() && critical.as_bool()
}

pub fn act(t: Target, deed: Deed) -> Result<(), Fail> {
    if t.pid <= 4 {
        return Err(Fail::Vital);
    }
    // D'abord avec le strict nécessaire : un processus vital se reconnaît même sans droits.
    let seen = open(t, PROCESS_QUERY_LIMITED_INFORMATION)?;
    if matches!(deed, Deed::End | Deed::Suspend) && is_vital(&seen) {
        return Err(Fail::Vital);
    }
    let h = open(t, deed.access())?;
    let nt = |s: NTSTATUS| if s.is_ok() { Ok(()) } else { Err(Fail::Other("Windows a refusé.".into())) };
    unsafe {
        match deed {
            Deed::End => TerminateProcess(h.0, 1).map_err(failure),
            Deed::Suspend => nt(NtSuspendProcess(h.0)),
            Deed::Resume => nt(NtResumeProcess(h.0)),
            Deed::High => throttle(&h, false).and(SetPriorityClass(h.0, HIGH_PRIORITY_CLASS)).map_err(failure),
            Deed::Normal => throttle(&h, false).and(SetPriorityClass(h.0, NORMAL_PRIORITY_CLASS)).map_err(failure),
            Deed::Low => throttle(&h, true).and(SetPriorityClass(h.0, IDLE_PRIORITY_CLASS)).map_err(failure),
        }
    }
}

/// Demande à Windows de le faire tourner doucement, sur les cœurs économes.
fn throttle(h: &Handle, on: bool) -> windows::core::Result<()> {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    // Absent avant Windows 10 1709 : la priorité suffit alors.
    let _ = unsafe { SetProcessInformation(h.0, ProcessPowerThrottling, (&raw const state).cast(), size_of_val(&state) as u32) };
    Ok(())
}

/// Priorité actuelle ; `None` si Windows ne veut pas la dire.
pub fn priority(t: Target) -> Option<Deed> {
    let h = open(t, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    match PROCESS_CREATION_FLAGS(unsafe { GetPriorityClass(h.0) }) {
        IDLE_PRIORITY_CLASS | BELOW_NORMAL_PRIORITY_CLASS => Some(Deed::Low),
        NORMAL_PRIORITY_CLASS => Some(Deed::Normal),
        ABOVE_NORMAL_PRIORITY_CLASS | HIGH_PRIORITY_CLASS | REALTIME_PRIORITY_CLASS => Some(Deed::High),
        _ => None,
    }
}

/// Demande aux fenêtres de se fermer, comme la croix : le programme peut encore enregistrer.
pub fn close(windows: &[isize]) {
    for w in windows {
        unsafe {
            let _ = PostMessageW(Some(HWND(*w as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Arrête le Bureau ; Windows le relance, et sinon c'est fait ici.
pub fn restart_explorer(all: &[Target], is_back: impl Fn() -> bool) -> Result<(), Fail> {
    for t in all {
        act(*t, Deed::End)?;
    }
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if is_back() {
            return Ok(());
        }
    }
    std::process::Command::new(crate::system::windows().join("explorer.exe")).spawn().map(drop).map_err(|e| Fail::Other(e.to_string()))
}

/// « "C:\Mon dossier\a.exe" /x » → programme et reste.
pub fn split_command(text: &str) -> (String, String) {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('"') {
        let (a, b) = rest.split_once('"').unwrap_or((rest, ""));
        return (a.into(), b.trim().into());
    }
    // Un chemin avec des espaces, écrit sans guillemets.
    if std::path::Path::new(text).exists() {
        return (text.into(), String::new());
    }
    let (a, b) = text.split_once(' ').unwrap_or((text, ""));
    (a.into(), b.trim().into())
}

/// « Nouvelle tâche » : un programme, un dossier, un document ou une adresse.
pub fn launch(text: &str, admin: bool) -> Result<(), String> {
    // Ce programme peut avoir les droits d'administrateur. Sans la case cochée, le nouveau
    // venu ne doit pas les recevoir : c'est l'utilisateur du Bureau qui le lance.
    if !admin && crate::system::is_admin() {
        return match crate::shell::as_user(&format!("--ouvrir {}", crate::admin::hex(text)))? {
            0 => Ok(()),
            code => Err(refusal(code, text)),
        };
    }
    match open_here(text, admin) {
        0 => Ok(()),
        code => Err(refusal(code, text)),
    }
}

/// Ouvre avec les droits de ce programme. 0 : réussi ; sinon, l'erreur de Windows.
pub fn open_here(text: &str, admin: bool) -> u32 {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::w;
    crate::shell::start_com();
    let (file, args) = split_command(&crate::base::expand(text));
    let home = HSTRING::from(std::env::var("USERPROFILE").unwrap_or_default());
    let r = unsafe { ShellExecuteW(None, if admin { w!("runas") } else { w!("open") }, &HSTRING::from(&file), &HSTRING::from(&args), &home, SW_SHOWNORMAL) };
    match r.0 as usize {
        33.. => 0,
        // L'utilisateur a refusé la question de Windows : rien à redire.
        5 if admin => 0,
        n => n.max(1) as u32,
    }
}

fn refusal(code: u32, text: &str) -> String {
    match code {
        2 | 3 => format!("Windows ne trouve pas « {} ».", split_command(text).0),
        31 => "Aucun programme n'ouvre ce type de fichier.".into(),
        n => format!("Windows n'a pas pu l'ouvrir (erreur {n})."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;

    /// Un programme lancé par l'essai lui-même, sans fenêtre ; il part avec lui.
    struct Victim(std::process::Child);

    impl Drop for Victim {
        fn drop(&mut self) {
            let _ = self.0.kill();
        }
    }

    fn victim() -> (Victim, Target) {
        use std::process::{Command, Stdio};
        let c = Command::new("ping").args(["-n", "20", "127.0.0.1"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0).spawn().unwrap();
        let t = Target { pid: c.id(), created: born(HANDLE(c.as_raw_handle())) };
        (Victim(c), t)
    }

    #[test]
    fn ends_only_the_right_one() {
        let (mut c, t) = victim();
        // Même numéro, autre naissance : on n'y touche pas.
        assert_eq!(act(Target { created: t.created + 1, ..t }, Deed::End), Err(Fail::Gone));
        assert!(c.0.try_wait().unwrap().is_none());
        act(t, Deed::Low).unwrap();
        assert_eq!(priority(t), Some(Deed::Low));
        act(t, Deed::Normal).unwrap();
        assert_eq!(priority(t), Some(Deed::Normal));
        act(t, Deed::Suspend).unwrap();
        let seen = |p: u32| crate::probe::Probe::new().processes().into_iter().find(|r| r.pid == p).unwrap();
        assert!(seen(t.pid).suspended);
        act(t, Deed::Resume).unwrap();
        assert!(!seen(t.pid).suspended);
        act(t, Deed::End).unwrap();
        assert!(!c.0.wait().unwrap().success());
        assert_eq!(act(Target { pid: 4, created: 0 }, Deed::End), Err(Fail::Vital));
    }

    #[test]
    fn never_touches_vital_ones() {
        // Demandé à Windows sans rien arrêter : la vérification passe avant.
        for r in crate::probe::Probe::new().processes().iter().filter(|r| matches!(r.name.as_str(), "csrss.exe" | "wininit.exe" | "smss.exe" | "services.exe")) {
            let h = open(Target { pid: r.pid, created: r.created }, PROCESS_QUERY_LIMITED_INFORMATION);
            assert!(h.is_err() || is_vital(&h.unwrap()), "{}", r.name);
        }
    }

    #[test]
    fn commands() {
        assert_eq!(split_command(r#" "C:\A b\c.exe"  /x "y z" "#), (r"C:\A b\c.exe".into(), r#"/x "y z""#.into()));
        assert_eq!(split_command("notepad a.txt"), ("notepad".into(), "a.txt".into()));
        assert_eq!(split_command(r"C:\Program Files").0, r"C:\Program Files");
        for (d, c) in DEEDS {
            assert_eq!((Deed::from_code(c), d.code()), (Some(d), c));
        }
    }
}
