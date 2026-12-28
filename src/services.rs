//! Services de Windows : liste, état, et de quoi les lancer ou les arrêter.

use crate::system::version_info;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Services::*;
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    On,
    Off,
    /// En train de démarrer ou de s'arrêter.
    Moving,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Service {
    pub name: String,
    pub title: String,
    pub state: State,
    pub pid: u32,
    /// « Automatique », « À la demande », « Désactivé ».
    pub start: &'static str,
    pub maker: String,
    /// Fait partie de Windows.
    pub windows: bool,
    /// Accepte qu'on l'arrête.
    pub stops: bool,
}

struct Held(SC_HANDLE);

impl Drop for Held {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn manager(access: u32) -> windows::core::Result<Held> {
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access).map(Held) }
}

/// Appelle `f` pour chaque service : nom, titre, état.
fn each(wanted: ENUM_SERVICE_STATE, mut f: impl FnMut(&Held, String, String, &SERVICE_STATUS_PROCESS)) {
    let Ok(m) = manager(SC_MANAGER_ENUMERATE_SERVICE) else { return };
    let (mut need, mut n, mut resume) = (0u32, 0u32, 0u32);
    let mut buffer = vec![0u64; 32 * 1024];
    loop {
        let bytes = unsafe { std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 8) };
        let done = unsafe { EnumServicesStatusExW(m.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, wanted, Some(bytes), &mut need, &mut n, Some(&mut resume), PCWSTR::null()) };
        let more = matches!(&done, Err(e) if e.code() == ERROR_MORE_DATA.to_hresult());
        if done.is_err() && !more {
            return;
        }
        for s in unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), n as usize) } {
            let (name, title) = unsafe { (s.lpServiceName.to_string(), s.lpDisplayName.to_string()) };
            f(&m, name.unwrap_or_default(), title.unwrap_or_default(), &s.ServiceStatusProcess);
        }
        if !more {
            return;
        }
    }
}

/// Services qui tournent dans chaque processus.
pub fn by_process() -> HashMap<u32, Vec<String>> {
    let mut out: HashMap<u32, Vec<String>> = HashMap::new();
    each(SERVICE_ACTIVE, |_, _, title, s| {
        if s.dwProcessId != 0 {
            out.entry(s.dwProcessId).or_default().push(title);
        }
    });
    out
}

/// Mode de démarrage et programme.
fn config(m: &Held, name: &str) -> (&'static str, String) {
    let Ok(h) = (unsafe { OpenServiceW(m.0, &HSTRING::from(name), SERVICE_QUERY_CONFIG) }).map(Held) else { return ("", String::new()) };
    let (mut buffer, mut need) = ([0u64; 1024], 0);
    let at = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    if unsafe { QueryServiceConfigW(h.0, Some(at), 8192, &mut need) }.is_err() {
        return ("", String::new());
    }
    let c = unsafe { &*at };
    let start = match c.dwStartType {
        SERVICE_AUTO_START => "Automatique",
        SERVICE_DEMAND_START => "À la demande",
        SERVICE_DISABLED => "Désactivé",
        _ => "",
    };
    (start, unsafe { c.lpBinaryPathName.to_string() }.unwrap_or_default())
}

/// « "C:\A\b.exe" -k x » → « C:\A\b.exe ».
fn program(command: &str) -> PathBuf {
    let c = crate::base::expand(command.trim().trim_start_matches(r"\??\"));
    let path = match c.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or("").to_owned(),
        None => c.to_lowercase().find(".exe").map_or(c.clone(), |i| c[..i + 4].to_owned()),
    };
    path.into()
}

pub fn list() -> Vec<Service> {
    let mut makers: HashMap<PathBuf, String> = HashMap::new();
    let mut out = Vec::new();
    let windows = crate::system::windows();
    each(SERVICE_STATE_ALL, |m, name, title, s| {
        let (start, command) = config(m, &name);
        let exe = program(&command);
        let maker = makers.entry(exe.clone()).or_insert_with_key(|p| version_info(p).1).clone();
        // Un service d'ailleurs peut se glisser dans le dossier de Windows : l'éditeur tranche.
        let ours = crate::system::below(&exe, &windows) && (maker.is_empty() || maker.contains("Microsoft"));
        out.push(Service {
            state: match s.dwCurrentState {
                SERVICE_RUNNING => State::On,
                SERVICE_STOPPED => State::Off,
                _ => State::Moving,
            },
            stops: s.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
            pid: s.dwProcessId,
            name,
            title,
            start,
            windows: ours || maker.contains("Microsoft"),
            maker,
        });
    });
    out.sort_by_cached_key(|s| s.title.to_lowercase());
    out
}

fn status(h: &Held) -> Option<SERVICE_STATUS_PROCESS> {
    let (mut s, mut need) = ([0u8; size_of::<SERVICE_STATUS_PROCESS>()], 0);
    unsafe {
        QueryServiceStatusEx(h.0, SC_STATUS_PROCESS_INFO, Some(&mut s), &mut need).ok()?;
        Some(std::ptr::read_unaligned(s.as_ptr().cast()))
    }
}

fn wait(h: &Held, state: SERVICE_STATUS_CURRENT_STATE) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if status(h).is_some_and(|s| s.dwCurrentState == state) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    Err("Le service met trop de temps à répondre.".into())
}

/// Côté administrateur : lance, arrête ou relance un service.
pub fn control(name: &str, order: &str) -> Result<(), String> {
    let text = |e: windows::core::Error| match WIN32_ERROR::from_error(&e) {
        Some(ERROR_DEPENDENT_SERVICES_RUNNING) => "D'autres services ouverts dépendent de lui.".to_owned(),
        Some(ERROR_SERVICE_DISABLED) => "Ce service est désactivé dans Windows.".into(),
        Some(ERROR_ACCESS_DENIED) => "Windows protège ce service.".into(),
        Some(ERROR_SERVICE_DOES_NOT_EXIST) => "Ce service n'existe plus.".into(),
        _ => e.message(),
    };
    let (stop, start) = match order {
        "arreter" => (true, false),
        "lancer" => (false, true),
        "relancer" => (true, true),
        _ => return Err("Ordre inconnu.".into()),
    };
    let m = manager(SC_MANAGER_CONNECT).map_err(text)?;
    let rights = SERVICE_QUERY_STATUS | if stop { SERVICE_STOP } else { 0 } | if start { SERVICE_START } else { 0 };
    let h = unsafe { OpenServiceW(m.0, &HSTRING::from(name), rights) }.map(Held).map_err(text)?;
    if stop && status(&h).is_some_and(|s| s.dwCurrentState != SERVICE_STOPPED) {
        let mut s = SERVICE_STATUS::default();
        unsafe { ControlService(h.0, SERVICE_CONTROL_STOP, &mut s) }.map_err(text)?;
        wait(&h, SERVICE_STOPPED)?;
    }
    if start {
        unsafe { StartServiceW(h.0, None) }.map_err(text)?;
        wait(&h, SERVICE_RUNNING)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_services() {
        let all = list();
        assert!(all.len() > 50);
        let log = all.iter().find(|s| s.name.eq_ignore_ascii_case("EventLog")).unwrap();
        assert!(log.state == State::On && log.windows && log.pid != 0 && log.start == "Automatique");
        assert!(by_process().values().map(Vec::len).sum::<usize>() > 20);
        assert_eq!(control("EventLog", "effacer"), Err("Ordre inconnu.".into()));
        assert_eq!(program(r#""C:\A b\c.exe" -k"#), PathBuf::from(r"C:\A b\c.exe"));
        assert_eq!(program(r"C:\w\svchost.exe -k net"), PathBuf::from(r"C:\w\svchost.exe"));
    }
}
