//! Mesures brutes du PC, sans interface et sans droits d'administrateur.
//!
//! Chaque lecture compare des compteurs à ceux de la fois d'avant. Une seule question à
//! Windows donne tous les processus : rien n'est ouvert un par un.

use std::collections::HashMap;
use std::ffi::c_void;
use std::thread::JoinHandle;
use windows::Wdk::Graphics::Direct3D::*;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::GetActiveProcessorCount;
use windows::core::{HSTRING, PCWSTR, w};
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

/// Valeurs au-delà de 100 % acceptées (« PDH_FMT_NOCAP100 »).
const NO_CAP: u32 = 0x8000;

const PROCESSES: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(5);
const CORES: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(8);
const IMAGE_NAME: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(88);

/// Un processus, tel que Windows le décrit. Les durées et les octets sont des totaux.
#[derive(Clone, Default, Debug)]
pub struct Raw {
    pub pid: u32,
    pub parent: u32,
    pub session: u32,
    pub created: i64,
    pub cpu: i64,
    pub memory: u64,
    pub io: u64,
    pub threads: u32,
    pub handles: u32,
    pub name: String,
    pub suspended: bool,
}

/// Début de chaque bloc rendu par Windows ; ses fils d'exécution suivent.
#[repr(C)]
struct Block {
    next: u32,
    threads: u32,
    private: i64,
    faults: u32,
    peak_threads: u32,
    cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name: UNICODE_STRING,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    sizes: [usize; 11],
    private_pages: usize,
    operations: [i64; 3],
    read: i64,
    written: i64,
    other: i64,
}

#[repr(C)]
struct Thread {
    times: [i64; 3],
    wait: u32,
    start: usize,
    ids: [usize; 2],
    priority: i32,
    base: i32,
    switches: u32,
    state: u32,
    reason: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Core {
    idle: i64,
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    count: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Memory {
    pub total: u64,
    pub used: u64,
    /// Fichiers gardés au cas où : Windows les lâche dès qu'il en a besoin.
    pub cached: u64,
    pub promised: u64,
    pub promise_limit: u64,
}

impl Memory {
    pub fn ratio(&self) -> f32 {
        self.used as f32 / self.total.max(1) as f32
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Disk {
    pub index: u32,
    pub model: String,
    pub letters: String,
    pub size: u64,
    /// Part du temps passée à travailler.
    pub busy: f32,
    pub read: f64,
    pub written: f64,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Net {
    pub id: u64,
    pub name: String,
    pub wifi: bool,
    pub down: f64,
    pub up: f64,
    /// Débit annoncé par la carte, en bits par seconde.
    pub speed: u64,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Gpu {
    pub id: u64,
    pub name: String,
    pub busy: f32,
    pub used: u64,
    pub total: u64,
    pub shared: u64,
    /// En degrés ; 0 si la carte ne le dit pas.
    pub heat: f32,
    pub engines: Vec<(String, f32)>,
}

#[derive(Default)]
pub struct Reading {
    pub cores: Vec<f32>,
    pub cpu: f32,
    pub mhz: f32,
    pub memory: Memory,
    pub disks: Vec<Disk>,
    pub nets: Vec<Net>,
    pub gpus: Vec<Gpu>,
    /// Part de la carte graphique prise par chaque processus.
    pub gpu_of: HashMap<u32, f32>,
}

struct Counters {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    shared: PDH_HCOUNTER,
    speed: PDH_HCOUNTER,
}

// Utilisé par un seul fil à la fois.
unsafe impl Send for Counters {}

struct Card {
    id: u64,
    name: String,
    total: u64,
}

pub struct Probe {
    buffer: Vec<u64>,
    cores: Vec<Core>,
    drives: Vec<Drive>,
    nets: HashMap<u64, (u64, u64)>,
    counters: Option<Counters>,
    cards: Vec<Card>,
    /// La première question sur la carte graphique prend une seconde : elle se pose à part.
    late: Option<JoinHandle<(Option<Counters>, Vec<Card>)>>,
    base_mhz: f32,
    items: Vec<u64>,
    /// Lire aussi la température : seulement quand quelqu'un la regarde.
    pub heat: bool,
}

unsafe impl Send for Probe {}

/// Un disque ouvert ; il se referme avec la sonde.
struct Drive {
    disk: Disk,
    handle: HANDLE,
    before: DISK_PERFORMANCE,
}

impl Drop for Drive {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

/// Remplit `buffer` ; rend le nombre d'octets utiles, 0 si Windows refuse.
fn ask(class: SYSTEM_INFORMATION_CLASS, buffer: &mut Vec<u64>, limit: usize) -> usize {
    if buffer.len() < 8192 {
        buffer.resize(64 * 1024, 0);
    }
    for _ in 0..8 {
        let mut need = 0u32;
        let size = (buffer.len() * 8).min(limit);
        let status = unsafe { NtQuerySystemInformation(class, buffer.as_mut_ptr().cast(), size as u32, &mut need) };
        if status.is_ok() {
            return (need as usize).min(size);
        }
        // Trop petit : des processus ont pu naître entre-temps, d'où la marge.
        if status.0 as u32 != 0xC000_0004 || size == limit {
            return 0;
        }
        buffer.resize((need as usize / 8).max(buffer.len()) + 16 * 1024, 0);
    }
    0
}

fn trimmed(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())]).trim().to_owned()
}

/// Rapport de deux écarts, entre 0 et 1.
fn share(part: i64, whole: i64) -> f32 {
    if whole <= 0 { 0.0 } else { (part as f64 / whole as f64).clamp(0.0, 1.0) as f32 }
}

impl Default for Probe {
    fn default() -> Self {
        Probe::new()
    }
}

impl Probe {
    /// Seulement de quoi lister les processus.
    pub fn quick() -> Probe {
        Probe { buffer: Vec::new(), cores: Vec::new(), drives: Vec::new(), nets: HashMap::new(), counters: None, cards: Vec::new(), late: None, base_mhz: 0.0, items: Vec::new(), heat: false }
    }

    /// Sans carte graphique ni réseau à préparer, pour le veilleur.
    pub fn light() -> Probe {
        Probe { drives: drives(), ..Probe::quick() }
    }

    pub fn new() -> Probe {
        let base = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_value::<u32, _>("~MHz")).unwrap_or(0);
        Probe { drives: drives(), late: Some(std::thread::spawn(|| (counters(), cards()))), base_mhz: base as f32, ..Probe::quick() }
    }

    /// Tous les processus, en une seule question.
    pub fn processes(&mut self) -> Vec<Raw> {
        let len = ask(PROCESSES, &mut self.buffer, usize::MAX);
        let (base, mut at, mut out) = (self.buffer.as_ptr().cast::<u8>(), 0usize, Vec::with_capacity(400));
        while at + size_of::<Block>() <= len {
            // Windows aligne chaque bloc sur 8 octets.
            let b = unsafe { &*base.add(at).cast::<Block>() };
            let name = if b.name.Buffer.is_null() { String::new() } else { unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(b.name.Buffer.0, b.name.Length as usize / 2)) } };
            let first = at + size_of::<Block>();
            let fits = first + b.threads as usize * size_of::<Thread>() <= len;
            let threads = if fits { unsafe { std::slice::from_raw_parts(base.add(first).cast::<Thread>(), b.threads as usize) } } else { &[] };
            out.push(Raw {
                pid: b.pid as u32,
                parent: b.parent as u32,
                session: b.session,
                created: b.created,
                cpu: b.user + b.kernel,
                memory: b.private.max(0) as u64,
                io: (b.read + b.written) as u64,
                threads: b.threads,
                handles: b.handles,
                name,
                // Tous ses fils attendent, et parce qu'on les a suspendus.
                suspended: !threads.is_empty() && threads.iter().all(|t| t.state == 5 && t.reason == 5),
            });
            if b.next == 0 {
                break;
            }
            at += b.next as usize;
        }
        out
    }

    /// Tout le reste. `seconds` : temps écoulé depuis la lecture précédente.
    pub fn read(&mut self, seconds: f64) -> Reading {
        let mut r = Reading { memory: memory(), ..Default::default() };
        self.read_cores(&mut r);
        self.read_disks(&mut r, seconds);
        self.read_nets(&mut r, seconds);
        self.read_counters(&mut r);
        r
    }

    fn read_cores(&mut self, r: &mut Reading) {
        // Windows veut ici la taille exacte.
        let count = unsafe { GetActiveProcessorCount(0) } as usize;
        let len = ask(CORES, &mut self.buffer, count * size_of::<Core>());
        let n = len / size_of::<Core>();
        let now = unsafe { std::slice::from_raw_parts(self.buffer.as_ptr().cast::<Core>(), n) }.to_vec();
        if self.cores.len() == n {
            // Le temps du noyau contient le temps de repos.
            let delta = |a: &Core, b: &Core| (b.kernel + b.user - a.kernel - a.user, b.idle - a.idle);
            let all: Vec<(i64, i64)> = self.cores.iter().zip(&now).map(|(a, b)| delta(a, b)).collect();
            r.cores = all.iter().map(|(whole, idle)| share(whole - idle, *whole)).collect();
            let (whole, idle) = all.iter().fold((0, 0), |s, d| (s.0 + d.0, s.1 + d.1));
            r.cpu = share(whole - idle, whole);
        }
        self.cores = now;
    }

    fn read_disks(&mut self, r: &mut Reading, seconds: f64) {
        for Drive { disk, handle, before } in &mut self.drives {
            let mut now = DISK_PERFORMANCE::default();
            let mut n = 0;
            let read = unsafe { DeviceIoControl(*handle, IOCTL_DISK_PERFORMANCE, None, 0, Some((&raw mut now).cast()), size_of::<DISK_PERFORMANCE>() as u32, Some(&mut n), None) };
            if read.is_err() {
                continue;
            }
            if before.QueryTime != 0 {
                let whole = now.QueryTime - before.QueryTime;
                disk.busy = if whole > 0 { 1.0 - share(now.IdleTime - before.IdleTime, whole) } else { 0.0 };
                disk.read = (now.BytesRead - before.BytesRead).max(0) as f64 / seconds.max(0.001);
                disk.written = (now.BytesWritten - before.BytesWritten).max(0) as f64 / seconds.max(0.001);
            }
            *before = now;
            r.disks.push(disk.clone());
        }
    }

    fn read_nets(&mut self, r: &mut Reading, seconds: f64) {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        unsafe {
            if GetIfTable2(&mut table).is_err() || table.is_null() {
                return;
            }
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            for row in rows {
                // Bit 0 : vraie carte ; bit 1 : couche de filtrage posée par-dessus.
                let flags = row.InterfaceAndOperStatusFlags._bitfield;
                if flags & 1 == 0 || flags & 2 != 0 || row.OperStatus != IfOperStatusUp || !matches!(row.Type, 6 | 71) {
                    continue;
                }
                let id = row.InterfaceLuid.Value;
                let before = self.nets.insert(id, (row.InOctets, row.OutOctets));
                let rate = |now: u64, old: u64| now.saturating_sub(old) as f64 / seconds.max(0.001);
                let (down, up) = before.map_or((0.0, 0.0), |b| (rate(row.InOctets, b.0), rate(row.OutOctets, b.1)));
                r.nets.push(Net { id, name: trimmed(&row.Alias), wifi: row.Type == 71, down, up, speed: row.ReceiveLinkSpeed });
            }
            FreeMibTable(table.cast());
        }
    }

    fn read_counters(&mut self, r: &mut Reading) {
        if let Some(late) = self.late.take_if(|l| l.is_finished()) {
            (self.counters, self.cards) = late.join().unwrap_or_default();
        }
        r.gpus = self.cards.iter().map(|c| Gpu { id: c.id, name: c.name.clone(), total: c.total, ..Default::default() }).collect();
        let Some(c) = &self.counters else { return };
        let (engines, memory, shared, speed) = (c.engines, c.memory, c.shared, c.speed);
        unsafe {
            if PdhCollectQueryData(c.query) != 0 {
                return;
            }
        }
        // Un moteur (3D, vidéo, copie…) par carte ; Windows retient le plus occupé, comme ici.
        let mut busy: HashMap<(u64, u32), (String, f32)> = HashMap::new();
        let mut mine: HashMap<(u32, u64, u32), f32> = HashMap::new();
        self.each(engines, |name, value| {
            let Some((pid, card, engine, kind)) = engine_name(name) else { return };
            let e = busy.entry((card, engine)).or_insert_with(|| (kind, 0.0));
            e.1 += value as f32 / 100.0;
            if value > 0.0 {
                *mine.entry((pid, card, engine)).or_default() += value as f32 / 100.0;
            }
        });
        for ((pid, _, _), v) in mine {
            let most = r.gpu_of.entry(pid).or_default();
            *most = most.max(v.min(1.0));
        }
        for g in &mut r.gpus {
            let mut kinds: HashMap<&str, f32> = HashMap::new();
            for (kind, v) in busy.iter().filter(|(k, _)| k.0 == g.id).map(|(_, v)| v) {
                let most = kinds.entry(kind.as_str()).or_default();
                *most = most.max(v.min(1.0));
            }
            g.engines = kinds.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
            g.engines.sort_by(|a, b| a.0.cmp(&b.0));
            g.busy = g.engines.iter().fold(0.0, |m, e| m.max(e.1));
        }
        // Un écran sans fil ou à distance ajoute une fausse carte, sans moteur.
        if r.gpus.iter().any(|g| !g.engines.is_empty()) {
            r.gpus.retain(|g| !g.engines.is_empty());
        }
        let mut sums: HashMap<u64, (u64, u64)> = HashMap::new();
        self.each(memory, |name, v| {
            if let Some(id) = card_of(name) {
                sums.entry(id).or_default().0 += v as u64;
            }
        });
        self.each(shared, |name, v| {
            if let Some(id) = card_of(name) {
                sums.entry(id).or_default().1 += v as u64;
            }
        });
        for g in &mut r.gpus {
            (g.used, g.shared) = sums.get(&g.id).copied().unwrap_or_default();
            if self.heat {
                g.heat = heat(g.id);
            }
        }
        let mut v = PDH_FMT_COUNTERVALUE::default();
        unsafe {
            if PdhGetFormattedCounterValue(speed, PDH_FMT(PDH_FMT_DOUBLE.0 | NO_CAP), None, &mut v) == 0 {
                r.mhz = self.base_mhz * v.Anonymous.doubleValue as f32 / 100.0;
            }
        }
    }

    /// Parcourt toutes les valeurs d'un compteur.
    fn each(&mut self, counter: PDH_HCOUNTER, mut f: impl FnMut(&[u16], f64)) {
        let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NO_CAP);
        unsafe {
            for _ in 0..3 {
                let (mut size, mut n) = ((self.items.len() * 8) as u32, 0);
                let at = if self.items.is_empty() { None } else { Some(self.items.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()) };
                match PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut n, at) {
                    0 if at.is_some() => {
                        let all = std::slice::from_raw_parts(self.items.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(), n as usize);
                        for i in all.iter().filter(|i| i.FmtValue.CStatus < 2) {
                            f(i.szName.as_wide(), i.FmtValue.Anonymous.doubleValue);
                        }
                        return;
                    }
                    PDH_MORE_DATA | 0 => self.items.resize(size as usize / 8 + 512, 0),
                    _ => return,
                }
            }
        }
    }
}

// ---------------------------------------------------------------- carte graphique

fn counters() -> Option<Counters> {
    unsafe {
        let mut query = PDH_HQUERY::default();
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
            return None;
        }
        let add = |path: PCWSTR| {
            let mut c = PDH_HCOUNTER::default();
            PdhAddEnglishCounterW(query, path, 0, &mut c);
            c
        };
        let c = Counters {
            query,
            engines: add(w!(r"\GPU Engine(*)\Utilization Percentage")),
            memory: add(w!(r"\GPU Adapter Memory(*)\Dedicated Usage")),
            shared: add(w!(r"\GPU Adapter Memory(*)\Shared Usage")),
            speed: add(w!(r"\Processor Information(_Total)\% Processor Performance")),
        };
        PdhCollectQueryData(query);
        Some(c)
    }
}

/// Nombre hexadécimal ou décimal placé juste après `label`.
fn number_after(name: &[u16], label: &str, radix: u32) -> Option<(u64, usize)> {
    let label: Vec<u16> = label.encode_utf16().collect();
    let at = name.windows(label.len()).position(|w| w == label)? + label.len();
    let (mut v, mut i) = (0u64, at);
    while let Some(d) = name.get(i).and_then(|&c| char::from_u32(c as u32)).and_then(|c| c.to_digit(radix)) {
        v = v * radix as u64 + d as u64;
        i += 1;
    }
    (i > at).then_some((v, i))
}

/// « luid_0x00000000_0x0000D3A1 » : l'identifiant de la carte.
fn card_of(name: &[u16]) -> Option<u64> {
    let (high, at) = number_after(name, "luid_0x", 16)?;
    let (low, _) = number_after(&name[at..], "_0x", 16)?;
    Some(high << 32 | low)
}

/// « pid_12_luid_…_eng_3_engtype_VideoDecode ».
fn engine_name(name: &[u16]) -> Option<(u32, u64, u32, String)> {
    let (pid, _) = number_after(name, "pid_", 10)?;
    let (engine, _) = number_after(name, "_eng_", 10)?;
    let tag: Vec<u16> = "engtype_".encode_utf16().collect();
    let at = name.windows(tag.len()).position(|w| w == tag)? + tag.len();
    Some((pid as u32, card_of(name)?, engine as u32, String::from_utf16_lossy(&name[at..])))
}

fn cards() -> Vec<Card> {
    let mut out: Vec<Card> = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        for i in 0.. {
            let Ok(d) = factory.EnumAdapters1(i).and_then(|a| a.GetDesc1()) else { break };
            let id = (d.AdapterLuid.HighPart as u32 as u64) << 32 | d.AdapterLuid.LowPart as u64;
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || out.iter().any(|c| c.id == id) {
                continue;
            }
            out.push(Card { id, name: trimmed(&d.Description), total: d.DedicatedVideoMemory as u64 });
        }
    }
    out
}

fn heat(id: u64) -> f32 {
    unsafe {
        let mut open = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: LUID { LowPart: id as u32, HighPart: (id >> 32) as i32 }, hAdapter: 0 };
        if D3DKMTOpenAdapterFromLuid(&mut open).is_err() {
            return 0.0;
        }
        let mut data = D3DKMT_ADAPTER_PERFDATA::default();
        let mut q = D3DKMT_QUERYADAPTERINFO {
            hAdapter: open.hAdapter,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: (&raw mut data).cast(),
            PrivateDriverDataSize: size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
        };
        let done = D3DKMTQueryAdapterInfo(&mut q);
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: open.hAdapter });
        let c = data.Temperature as f32 / 10.0;
        if done.is_ok() && (1.0..150.0).contains(&c) { c } else { 0.0 }
    }
}

// ---------------------------------------------------------------- mémoire et disques

pub fn memory() -> Memory {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let mut p = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut m);
        let _ = GetPerformanceInfo(&mut p, p.cb);
    }
    let page = p.PageSize as u64;
    Memory {
        total: m.ullTotalPhys,
        used: m.ullTotalPhys - m.ullAvailPhys,
        cached: p.SystemCache as u64 * page,
        promised: p.CommitTotal as u64 * page,
        promise_limit: p.CommitLimit as u64 * page,
    }
}

/// Ouvre un disque ou un volume sans demander à le lire : aucun droit n'est nécessaire.
fn open(path: &str) -> Option<HANDLE> {
    unsafe { CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok() }
}

fn control(h: HANDLE, code: u32, input: Option<(*const c_void, u32)>, out: &mut [u64]) -> bool {
    let mut n = 0;
    let (at, len) = input.map_or((None, 0), |(p, l)| (Some(p), l));
    unsafe { DeviceIoControl(h, code, at, len, Some(out.as_mut_ptr().cast()), size_of_val(out) as u32, Some(&mut n), None).is_ok() }
}

/// Numéro du disque qui porte chaque lettre.
fn letters() -> Vec<(char, u32)> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for letter in ('A'..='Z').filter(|c| mask >> (*c as u32 - 65) & 1 == 1) {
        // 3 : disque fixe, 2 : amovible. Un disque réseau pourrait faire attendre.
        if !matches!(unsafe { GetDriveTypeW(&HSTRING::from(format!(r"{letter}:\"))) }, 2 | 3) {
            continue;
        }
        let Some(h) = open(&format!(r"\\.\{letter}:")) else { continue };
        let mut n = [0u64; 2];
        if control(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, &mut n) {
            let n = unsafe { &*n.as_ptr().cast::<STORAGE_DEVICE_NUMBER>() };
            if n.DeviceType == FILE_DEVICE_DISK.0 {
                out.push((letter, n.DeviceNumber));
            }
        }
        unsafe {
            let _ = CloseHandle(h);
        }
    }
    out
}

fn drives() -> Vec<Drive> {
    let letters = letters();
    let mut out = Vec::new();
    for index in 0..32 {
        let Some(h) = open(&format!(r"\\.\PhysicalDrive{index}")) else { continue };
        let names: Vec<String> = letters.iter().filter(|l| l.1 == index).map(|l| format!("{}:", l.0)).collect();
        out.push(Drive { disk: Disk { index, model: model(h), letters: names.join(" "), size: disk_size(h), ..Default::default() }, handle: h, before: DISK_PERFORMANCE::default() });
    }
    out
}

fn disk_size(h: HANDLE) -> u64 {
    let mut g = [0u64; 8];
    if !control(h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, &mut g) {
        return 0;
    }
    unsafe { (*g.as_ptr().cast::<DISK_GEOMETRY_EX>()).DiskSize as u64 }
}

fn model(h: HANDLE) -> String {
    let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, ..Default::default() };
    let mut out = [0u64; 256];
    if !control(h, IOCTL_STORAGE_QUERY_PROPERTY, Some(((&raw const q).cast(), size_of_val(&q) as u32)), &mut out) {
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(out.as_ptr().cast::<u8>(), 2048) };
    let d = unsafe { &*out.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
    let text = |at: u32| match at as usize {
        0 | 2048.. => String::new(),
        at => bytes[at..].iter().take_while(|b| **b != 0).map(|&b| b as char).collect::<String>().trim().to_owned(),
    };
    format!("{} {}", text(d.VendorIdOffset), text(d.ProductIdOffset)).trim().to_owned()
}

/// Nom du processeur, sans les mentions commerciales.
pub fn processor() -> String {
    let name: String = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_value("ProcessorNameString")).unwrap_or_default();
    let name = name.replace("(R)", "").replace("(TM)", "").replace("CPU ", "");
    name.split(" @").next().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fichier d'un processus, même protégé : Windows le donne sans qu'on l'ouvre.
pub fn image(pid: u32) -> Option<String> {
    #[repr(C)]
    struct Ask {
        pid: usize,
        name: UNICODE_STRING,
    }
    let mut text = vec![0u16; 1024];
    let mut a = Ask { pid: pid as usize, name: UNICODE_STRING { Length: 0, MaximumLength: 2048, Buffer: windows::core::PWSTR(text.as_mut_ptr()) } };
    let done = unsafe { NtQuerySystemInformation(IMAGE_NAME, (&raw mut a).cast(), size_of::<Ask>() as u32, std::ptr::null_mut()) };
    (done.is_ok() && a.name.Length > 0).then(|| String::from_utf16_lossy(&text[..a.name.Length as usize / 2]))
}

/// « \Device\HarddiskVolume3 » → « C: ».
pub fn devices() -> Vec<(String, String)> {
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .filter(|c| mask >> (*c as u32 - 65) & 1 == 1)
        .filter_map(|c| {
            let mut to = [0u16; 512];
            let n = unsafe { QueryDosDeviceW(&HSTRING::from(format!("{c}:")), Some(&mut to)) };
            (n > 0).then(|| (trimmed(&to), format!("{c}:")))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_windows() {
        // Tailles attendues par Windows 64 bits.
        assert_eq!((size_of::<Block>(), size_of::<Thread>(), size_of::<Core>()), (256, 80, 48));
    }

    #[test]
    fn sees_itself_and_this_computer() {
        let mut p = Probe::new();
        let all = p.processes();
        let me = all.iter().find(|r| r.pid == std::process::id()).unwrap();
        assert!(me.memory > 0 && me.threads > 0 && me.handles > 0 && me.name.ends_with(".exe") && !me.suspended);
        assert!(all.iter().any(|r| r.name == "System") && all.len() > 20);
        p.read(1.0);
        std::thread::sleep(std::time::Duration::from_millis(120));
        let r = p.read(0.12);
        assert!(!r.cores.is_empty() && r.cores.iter().all(|c| (0.0..=1.0).contains(c)));
        assert!(r.memory.used < r.memory.total && !r.disks.is_empty());
        assert!(image(std::process::id()).unwrap().starts_with(r"\Device\"));
    }

    #[test]
    fn reads_engine_names() {
        let w: Vec<u16> = "pid_4321_luid_0x00000001_0x0000D3A1_phys_0_eng_3_engtype_VideoDecode".encode_utf16().collect();
        assert_eq!(engine_name(&w), Some((4321, 0x1_0000_D3A1, 3, "VideoDecode".into())));
        assert_eq!(card_of(&"luid_0x00000000_0x0000002a_phys_0".encode_utf16().collect::<Vec<_>>()), Some(0x2a));
        assert_eq!(engine_name(&[1, 2]), None);
    }
}
