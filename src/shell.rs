//! Échanges avec Windows : ouvrir, mettre à la corbeille, icônes.

use crate::gfx::{Gfx, Image, Pixels};
use crate::wake::Waker;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::Foundation::{HWND, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GetSystemMetrics, HICON, IMAGE_ICON, LR_SHARED, LoadImageW, SM_CXICON, SM_CXSMICON, SW_HIDE, SW_SHOWNORMAL};
use windows::core::{HRESULT, HSTRING, PCWSTR, w};

pub fn start_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// Lance un programme avec l'accord de Windows s'il le demande.
pub fn run(file: &str, args: &str) -> std::result::Result<(), String> {
    start_com();
    let code = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(file), &HSTRING::from(args), None, SW_SHOWNORMAL) }.0 as isize;
    match code {
        33.. => Ok(()),
        5 => Err("Windows a refusé l'autorisation.".into()),
        2 | 3 => Err("Le fichier n'existe plus.".into()),
        c => Err(format!("Windows n'a pas pu l'ouvrir (code {c}).")),
    }
}

/// Montre un fichier dans son dossier.
pub fn reveal(path: &Path) {
    // Le programme de l'utilisateur ouvre le dossier ; à défaut, l'Explorateur Windows y va tout droit.
    let args = format!("/select,\"{}\"", path.display());
    if let Err(e) = run("explorer.exe", &args) {
        crate::log(&format!("montrer un fichier : {e}"));
    }
}

// ---------------------------------------------------------------- icônes

unsafe fn read_bitmap(bitmap: HBITMAP) -> Option<Pixels> {
    unsafe {
        let mut info = BITMAP::default();
        let read = GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut info).cast::<c_void>()));
        let (w, h) = (info.bmWidth, info.bmHeight.abs());
        if read == 0 || w <= 0 || h <= 0 {
            return None;
        }
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let mut data = vec![0u8; w as usize * h as usize * 4];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(data.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if lines == 0 {
            return None;
        }
        if data.chunks_exact(4).all(|p| p[3] == 0) {
            data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        } else if data.chunks_exact(4).any(|p| p[..3].iter().any(|c| *c > p[3])) {
            // Transparence non prémultipliée : elle ferait un liseré clair.
            for p in data.chunks_exact_mut(4) {
                let a = p[3] as u32;
                p[..3].iter_mut().for_each(|c| *c = ((*c as u32 * a + 127) / 255) as u8);
            }
        }
        Some(Pixels { w: w as u32, h: h as u32, data })
    }
}

/// Icône donnée par Windows, sans jamais lire le contenu du fichier.
fn load(path: &Path, px: u32) -> Option<Pixels> {
    const NOT_READY: HRESULT = HRESULT(0x8000_000A_u32 as i32);
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(HSTRING::from(path).as_ptr()), None).ok()?;
        for _ in 0..8 {
            match item.GetImage(SIZE { cx: px as i32, cy: px as i32 }, SIIGBF_RESIZETOFIT | SIIGBF_ICONONLY) {
                Err(e) if e.code() == NOT_READY => std::thread::sleep(std::time::Duration::from_millis(60)),
                Err(_) => return None,
                Ok(bitmap) => {
                    let p = read_bitmap(bitmap);
                    let _ = DeleteObject(bitmap.into());
                    return p;
                }
            }
        }
        None
    }
}

type Made = (PathBuf, Option<Pixels>);

pub struct Icons {
    ask: Sender<(PathBuf, u32)>,
    made: Receiver<Made>,
    /// Prêtes, à transformer en images au prochain dessin.
    fresh: Vec<Made>,
    ready: HashMap<PathBuf, Option<Image>>,
}

impl Icons {
    pub fn new(wake: &Waker) -> Icons {
        let (ask, jobs) = channel::<(PathBuf, u32)>();
        let (tx, made) = channel();
        let wake = wake.clone();
        std::thread::spawn(move || {
            start_com();
            for (path, px) in jobs {
                let p = load(&path, px);
                if tx.send((path, p)).is_err() {
                    return;
                }
                wake.wake();
            }
        });
        Icons { ask, made, fresh: Vec::new(), ready: HashMap::new() }
    }

    /// `true` si de nouvelles icônes attendent d'être dessinées.
    pub fn arrived(&mut self) -> bool {
        let before = self.fresh.len();
        self.fresh.extend(self.made.try_iter());
        self.fresh.len() > before
    }

    pub fn poll(&mut self, g: &Gfx) {
        self.arrived();
        for (path, p) in self.fresh.drain(..) {
            self.ready.insert(path, p.and_then(|p| g.image(&p)));
        }
    }

    pub fn get(&mut self, path: &Path, px: u32) -> Option<&Image> {
        if !self.ready.contains_key(path) {
            self.ready.insert(path.into(), None);
            let _ = self.ask.send((path.into(), px));
        }
        self.ready.get(path)?.as_ref()
    }

    /// La surface de dessin a changé : tout est à refaire.
    pub fn reset(&mut self) {
        self.ready.clear();
    }
}

// ---------------------------------------------------------------- notifications

fn bell(owner: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: owner, uID: 1, ..Default::default() }
}

/// Notification de Windows, avec son bruit habituel ; le bouton de la barre des tâches clignote.
pub fn notify(owner: HWND, title: &str, text: &str) {
    if owner.is_invalid() || crate::window::quiet() {
        return println!("notification : {title} · {text}");
    }
    let mut n = bell(owner);
    n.uFlags = NIF_ICON | NIF_INFO | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = crate::window::WM_BELL;
    n.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
    // Toujours un zéro à la fin, et jamais la moitié d'une lettre.
    let put = |to: &mut [u16], s: &str| {
        let mut at = 0;
        for c in s.chars() {
            if at + c.len_utf16() >= to.len() {
                break;
            }
            at += c.encode_utf16(&mut to[at..]).len();
        }
    };
    let (mut head, mut body, mut tip) = ([0u16; 64], [0u16; 256], [0u16; 128]);
    put(&mut head, title);
    put(&mut body, text);
    put(&mut tip, "Gestionnaire");
    (n.szInfoTitle, n.szInfo, n.szTip) = (head, body, tip);
    unsafe {
        let module = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let icon = |px| LoadImageW(Some(module.into()), PCWSTR(1 as *const u16), IMAGE_ICON, px, px, LR_SHARED).map_or(HICON::default(), |i| HICON(i.0));
        (n.hIcon, n.hBalloonIcon) = (icon(GetSystemMetrics(SM_CXSMICON)), icon(GetSystemMetrics(SM_CXICON)));
        if !Shell_NotifyIconW(NIM_ADD, &n).as_bool() {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
        }
        let _ = FlashWindowEx(&FLASHWINFO { cbSize: size_of::<FLASHWINFO>() as u32, hwnd: owner, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 5, dwTimeout: 0 });
    }
}

/// Retire l'icône posée par `notify`.
pub fn hush(owner: HWND) {
    if !owner.is_invalid() && !crate::window::quiet() {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &bell(owner));
        }
    }
}

// ---------------------------------------------------------------- administrateur

/// Lance ce programme, ou une autre version de lui, en administrateur et attend sa fin. `Ok(false)` : refusé.
pub fn elevated(exe: &Path, args: &str) -> std::result::Result<bool, String> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
    use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    start_com();
    let exe = HSTRING::from(exe);
    let args = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return if e.code() == ERROR_CANCELLED.to_hresult() { Ok(false) } else { Err(e.message()) };
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let _ = CloseHandle(info.hProcess);
    }
    Ok(true)
}

/// Relance ce programme avec les droits ordinaires du Bureau, et attend sa réponse.
/// Sert quand ce programme-ci est administrateur et doit ouvrir autre chose.
pub fn as_user(args: &str) -> std::result::Result<u32, String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{DuplicateTokenEx, SecurityImpersonation, TOKEN_ACCESS_MASK, TOKEN_DUPLICATE, TokenPrimary};
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    use windows::core::PWSTR;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut line: Vec<u16> = format!("\"{}\" {args}\0", exe.display()).encode_utf16().collect();
    let info = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut made = PROCESS_INFORMATION::default();
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        // Le Bureau porte les droits ordinaires de l'utilisateur.
        let (mut token, mut copy) = (HANDLE::default(), HANDLE::default());
        let started = (|| {
            let desk = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
            let opened = OpenProcessToken(desk, TOKEN_DUPLICATE, &mut token);
            let _ = CloseHandle(desk);
            opened?;
            // 0x18B : demander, dupliquer, attribuer, ajuster la session et les valeurs de départ.
            DuplicateTokenEx(token, TOKEN_ACCESS_MASK(0x18B), None, SecurityImpersonation, TokenPrimary, &mut copy)?;
            CreateProcessWithTokenW(copy, CREATE_PROCESS_LOGON_FLAGS(0), &HSTRING::from(exe.as_path()), Some(PWSTR(line.as_mut_ptr())), PROCESS_CREATION_FLAGS(0), None, None, &info, &mut made)
        })();
        for h in [token, copy].into_iter().filter(|h| !h.is_invalid()) {
            let _ = CloseHandle(h);
        }
        started.map_err(|e: windows::core::Error| e.message())?;
        WaitForSingleObject(made.hProcess, 15_000);
        let mut code = 0;
        let _ = GetExitCodeProcess(made.hProcess, &mut code);
        let _ = CloseHandle(made.hThread);
        let _ = CloseHandle(made.hProcess);
        // 259 : encore en route, donc rien de cassé.
        Ok(if code == 259 { 0 } else { code })
    }
}

/// Relance ce programme en administrateur, sans attendre sa fin. `Ok(false)` : refusé.
/// Le nouveau venu ferme l'ancien.
pub fn relaunch_raised() -> std::result::Result<bool, String> {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    start_com();
    let exe = HSTRING::from(std::env::current_exe().map_err(|e| e.to_string())?.as_path());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: w!("--releve"),
        nShow: 1,
        ..Default::default()
    };
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => Ok(true),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(false),
        Err(e) => Err(e.message()),
    }
}

// ---------------------------------------------------------------- presse-papiers

/// Le presse-papiers, ouvert ; il se referme tout seul.
struct Board;

impl Board {
    fn open(owner: HWND) -> Option<Board> {
        use windows::Win32::System::DataExchange::OpenClipboard;
        // Un autre programme peut le tenir un instant.
        for _ in 0..10 {
            if unsafe { OpenClipboard((!owner.is_invalid()).then_some(owner)) }.is_ok() {
                return Some(Board);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        None
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::DataExchange::CloseClipboard();
        }
    }
}

const UNICODE_TEXT: u32 = 13;

pub fn copy_text(owner: HWND, text: &str) -> std::result::Result<(), String> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    let _board = Board::open(owner).ok_or("Un autre programme occupe le presse-papiers.")?;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = EmptyClipboard();
        let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).map_err(|e| e.message())?;
        let at = GlobalLock(mem).cast::<u16>();
        if !at.is_null() {
            at.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
            let _ = GlobalUnlock(mem);
        }
        // Accepté, le bloc appartient à Windows ; refusé, il est à rendre.
        SetClipboardData(UNICODE_TEXT, Some(HANDLE(mem.0))).map(drop).map_err(|e| {
            let _ = GlobalFree(Some(mem));
            e.message()
        })
    }
}

pub fn paste_text(owner: HWND) -> Option<String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::GetClipboardData;
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    let _board = Board::open(owner)?;
    unsafe {
        let mem = HGLOBAL(GetClipboardData(UNICODE_TEXT).ok()?.0);
        let at = GlobalLock(mem).cast::<u16>();
        if at.is_null() {
            return None;
        }
        let all = std::slice::from_raw_parts(at, GlobalSize(mem) / 2);
        let text = String::from_utf16_lossy(&all[..all.iter().position(|&c| c == 0).unwrap_or(all.len())]);
        let _ = GlobalUnlock(mem);
        Some(text)
    }
}
