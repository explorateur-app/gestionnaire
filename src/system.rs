//! Petites questions posées à Windows : nom d'un programme, droits, chemins.

use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::HSTRING;

/// Programme ouvert, vu par la page Démarrage.
#[derive(Clone, PartialEq, Debug)]
pub struct Process {
    pub path: PathBuf,
    pub memory: u64,
}

/// Mémoire prise par les programmes d'un même dossier.
pub fn memory_beside(all: &[Process], exe: &Path) -> u64 {
    let Some(dir) = exe.parent() else { return 0 };
    let shared = dir.to_string_lossy().to_lowercase().contains(r"\windows");
    all.iter().filter(|p| if shared { same(&p.path, exe) } else { below(&p.path, dir) }).map(|p| p.memory).sum()
}

pub fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

pub fn below(path: &Path, dir: &Path) -> bool {
    path.ancestors().skip(1).any(|a| same(a, dir))
}

/// Dossier de Windows.
pub fn windows() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from)
}

/// Ce programme a-t-il les droits d'administrateur ?
pub fn is_admin() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let (mut e, mut n) = (TOKEN_ELEVATION::default(), 0);
        let read = GetTokenInformation(token, TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n);
        let _ = CloseHandle(token);
        read.is_ok() && e.TokenIsElevated != 0
    }
}

/// Nom et éditeur écrits dans un programme.
pub fn version_info(exe: &Path) -> (String, String) {
    let name = HSTRING::from(exe);
    unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        if size == 0 {
            return Default::default();
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast()).is_err() {
            return Default::default();
        }
        let query = |path: &str| {
            let (mut at, mut len) = (std::ptr::null_mut(), 0u32);
            let found = VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(path), &mut at, &mut len).as_bool();
            (found && len > 0 && !at.is_null()).then_some((at, len))
        };
        let lang = query(r"\VarFileInfo\Translation").filter(|(_, l)| *l >= 4).map_or(0x0409_04B0, |(p, _)| {
            let p = p as *const u16;
            (*p as u32) << 16 | *p.add(1) as u32
        });
        let text = |field: &str| {
            query(&format!(r"\StringFileInfo\{lang:08x}\{field}")).map_or(String::new(), |(p, len)| {
                let s = std::slice::from_raw_parts(p as *const u16, len as usize);
                String::from_utf16_lossy(s).trim_end_matches('\0').trim().to_owned()
            })
        };
        (text("FileDescription"), text("CompanyName"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_compare_whole_names() {
        assert!(below(Path::new(r"C:\Jeux\a\b.exe"), Path::new(r"c:\jeux")));
        assert!(!below(Path::new(r"C:\Jeux2\b.exe"), Path::new(r"C:\Jeux")));
        assert!(!below(Path::new(r"C:\Jeux"), Path::new(r"C:\Jeux")));
    }
}
