//! Prendre la place du gestionnaire de Windows, et la lui rendre.
//!
//! Windows prévoit une clé pour cela : « Image File Execution Options ». Rien n'est
//! supprimé ni modifié : la clé retirée, tout revient comme avant. Le programme lancé à sa
//! place peut recevoir les droits d'administrateur ; il vit donc dans « Program Files », où
//! un programme ordinaire ne peut pas le modifier.

use std::io;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::Debug::{DebugActiveProcessStop, DebugSetProcessKillOnExit};
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PWSTR};
use winreg::RegKey;
use winreg::enums::*;

const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
const VALUE: &str = "Debugger";
const EXE: &str = "gestionnaire.exe";
const FRESH: &str = "gestionnaire.nouveau.exe";
const OLD: &str = "gestionnaire.old.exe";

/// Où la clé et la copie se trouvent. En essai, dans un coin à part.
pub struct Place {
    pub dir: PathBuf,
    root: winreg::HKEY,
    key: String,
}

impl Place {
    pub fn here() -> Place {
        if cfg!(debug_assertions)
            && let Some(root) = std::env::var_os("GESTIONNAIRE_RACINE")
        {
            return Place::under(Path::new(&root), "remplacement");
        }
        let files = std::env::var_os("ProgramFiles").map_or_else(|| r"C:\Program Files".into(), PathBuf::from);
        Place { dir: files.join("Gestionnaire"), root: HKEY_LOCAL_MACHINE, key: KEY.into() }
    }

    pub fn under(root: &Path, name: &str) -> Place {
        Place { dir: root.join(r"programmes\Gestionnaire"), root: HKEY_CURRENT_USER, key: format!(r"Software\Gestionnaire-essai\{name}\taskmgr.exe") }
    }

    fn exe(&self) -> PathBuf {
        self.dir.join(EXE)
    }

    fn value(&self) -> Option<String> {
        RegKey::predef(self.root).open_subkey_with_flags(&self.key, KEY_READ | KEY_WOW64_64KEY).ok()?.get_value(VALUE).ok()
    }

    /// Est-ce ce programme qui s'ouvre à la place de celui de Windows ?
    pub fn is_on(&self) -> bool {
        self.value().is_some_and(|v| v.to_lowercase().contains(&self.exe().display().to_string().to_lowercase()))
    }

    /// La copie qui s'ouvre à la place de celui de Windows n'est pas la version installée :
    /// une mise à jour est passée sans l'accord de Windows.
    pub fn is_old(&self, installed: &Path) -> bool {
        let read = |p: &Path| std::fs::read(p).ok();
        self.is_on() && read(installed).is_some_and(|new| read(&self.exe()).is_some_and(|old| old != new))
    }

    /// Un autre programme a-t-il déjà pris la place (Process Explorer, par exemple) ?
    pub fn other(&self) -> Option<String> {
        self.value().filter(|_| !self.is_on())
    }

    /// Côté administrateur. La copie d'abord, la clé ensuite : jamais une clé vers du vide.
    pub fn set(&self, on: bool, from: &Path) -> io::Result<()> {
        let root = RegKey::predef(self.root);
        if !on {
            if self.is_on() {
                root.open_subkey_with_flags(&self.key, KEY_SET_VALUE | KEY_WOW64_64KEY)?.delete_value(VALUE)?;
            }
            // Ouvert en ce moment, il ne peut pas s'effacer : il partira au redémarrage du PC.
            for name in [EXE, FRESH, OLD] {
                let file = self.dir.join(name);
                if file.is_file() && std::fs::remove_file(&file).is_err() {
                    erase_at_boot(&file);
                }
            }
            if std::fs::remove_dir(&self.dir).is_err() && self.dir.is_dir() {
                erase_at_boot(&self.dir);
            }
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir)?;
        let (exe, fresh, old) = (self.exe(), self.dir.join(FRESH), self.dir.join(OLD));
        if from.canonicalize().ok() != exe.canonicalize().ok() || !exe.is_file() {
            std::fs::copy(from, &fresh)?;
            let _ = std::fs::remove_file(self.dir.join(format!("{FRESH}:Zone.Identifier")));
            let _ = std::fs::remove_file(&old);
            if exe.is_file() {
                std::fs::rename(&exe, &old)?;
            }
            std::fs::rename(&fresh, &exe)?;
            let _ = std::fs::remove_file(&old);
        }
        root.create_subkey_with_flags(&self.key, KEY_SET_VALUE | KEY_WOW64_64KEY)?.0.set_value(VALUE, &format!("\"{}\" --remplace", exe.display()))
    }
}

fn erase_at_boot(path: &Path) {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
    unsafe {
        let _ = MoveFileExW(&HSTRING::from(path), windows::core::PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}

/// Ouvre celui de Windows, même remplacé : lancé comme par un débogueur, il échappe à la
/// clé ; on le lâche aussitôt.
pub fn open_original() -> Result<(), String> {
    start_around(&crate::system::windows().join(r"System32\taskmgr.exe"), "")
}

fn start_around(exe: &Path, args: &str) -> Result<(), String> {
    let mut line: Vec<u16> = format!("\"{}\" {args}\0", exe.display()).encode_utf16().collect();
    let info = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut made = PROCESS_INFORMATION::default();
    // Sans cela, Windows exigerait de passer administrateur. Il s'ouvre avec les mêmes
    // droits que ce programme.
    let mut env: Vec<u16> = Vec::new();
    for (k, v) in std::env::vars_os().filter(|(k, _)| !k.eq_ignore_ascii_case("__COMPAT_LAYER")) {
        env.extend(HSTRING::from(&k).iter());
        env.push('=' as u16);
        env.extend(HSTRING::from(&v).iter());
        env.push(0);
    }
    env.extend("__COMPAT_LAYER=RunAsInvoker\0\0".encode_utf16());
    unsafe {
        CreateProcessW(&HSTRING::from(exe), Some(PWSTR(line.as_mut_ptr())), None, None, false, DEBUG_ONLY_THIS_PROCESS | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW, Some(env.as_ptr().cast()), None, &info, &mut made).map_err(|e| e.message())?;
        let _ = DebugSetProcessKillOnExit(false);
        let _ = DebugActiveProcessStop(made.dwProcessId);
        let _ = CloseHandle(made.hThread);
        let _ = CloseHandle(made.hProcess);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_and_gives_back() {
        let name = format!("test-{}", std::process::id());
        let root = std::env::temp_dir().join(format!("gestionnaire-{name}"));
        std::fs::create_dir_all(&root).unwrap();
        let from = root.join("neuf.exe");
        std::fs::write(&from, "un").unwrap();
        let p = Place::under(&root, &name);
        assert!(!p.is_on() && p.other().is_none());
        p.set(true, &from).unwrap();
        assert!(p.is_on() && p.other().is_none());
        // Une mise à jour remplace la copie.
        assert!(!p.is_old(&from));
        std::fs::write(&from, "deux").unwrap();
        assert!(p.is_old(&from) && !p.is_old(&root.join("absent.exe")));
        p.set(true, &from).unwrap();
        assert!(!p.is_old(&from));
        assert_eq!(std::fs::read_to_string(p.exe()).unwrap(), "deux");
        p.set(false, &from).unwrap();
        assert!(!p.is_on() && !p.dir.exists() && from.is_file());
        // La place prise par un autre lui reste.
        RegKey::predef(HKEY_CURRENT_USER).create_subkey(&p.key).unwrap().0.set_value(VALUE, &r"C:\autre.exe").unwrap();
        p.set(false, &from).unwrap();
        assert_eq!(p.other().as_deref(), Some(r"C:\autre.exe"));
        RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(format!(r"Software\Gestionnaire-essai\{name}")).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn starts_and_lets_go() {
        // Un programme sans fenêtre, lancé comme le serait celui de Windows.
        let out = std::env::temp_dir().join(format!("gestionnaire-lance-{}.txt", std::process::id()));
        let cmd = crate::system::windows().join(r"System32\cmd.exe");
        start_around(&cmd, &format!("/c echo ok> \"{}\"", out.display())).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !out.is_file() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(std::fs::read_to_string(&out).unwrap().starts_with("ok"));
        std::fs::remove_file(out).unwrap();
    }
}
