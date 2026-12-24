//! Messkern: liest in einem eigenen Thread regelmäßig alle Werte aus.

use crate::lang::Text;
use crate::pdh::{Counter, Query};
use crate::trf;
use crate::win::*;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::System::ProcessStatus::*;

/// PID allein ist nicht eindeutig, Windows vergibt sie neu.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Key {
    pub pid: u32,
    pub created: i64,
}

#[derive(Clone, Default)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub created: i64,
    pub name: String,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    pub cpu: f32,
    pub cpu_time: i64,
    /// Arbeitsspeicher inklusive geteilter Seiten.
    pub working_set: u64,
    /// Nur diesem Prozess gehörender RAM (die Zahl im Task-Manager).
    pub ram: u64,
    /// Insgesamt reservierter privater Speicher (Commit).
    pub commit: u64,
    /// Kernel-Speicher (Paged + Nonpaged Pool), der auf den Prozess läuft.
    pub kernel: u64,
    pub read: f64,
    pub write: f64,
    pub gpu: f32,
    pub vram: u64,
    pub suspended: bool,
    pub window: Option<String>,
}

impl Proc {
    pub fn key(&self) -> Key {
        Key { pid: self.pid, created: self.created }
    }
    /// Reserviert, aber nicht im sichtbaren RAM-Wert: ausgelagert, komprimiert
    /// oder angefordert und noch nie benutzt.
    pub fn hidden(&self) -> u64 {
        self.commit.saturating_sub(self.ram)
    }
}

#[derive(Clone)]
pub struct HiddenPart {
    pub name: Text,
    pub hint: Text,
    pub bytes: u64,
}

#[derive(Clone, Default)]
pub struct Memory {
    pub installed: u64,
    pub total: u64,
    /// Belegt = alles, was nicht sofort verfügbar ist.
    pub used: u64,
    /// Summe des privaten RAMs aller Prozesse.
    pub programs: u64,
    /// Belegt, taucht aber bei keinem Prozess auf.
    pub hidden: u64,
    pub hidden_parts: Vec<HiddenPart>,
    pub standby: u64,
    pub free: u64,
    pub commit: u64,
    pub commit_limit: u64,
}

#[derive(Clone, Default)]
pub struct Cpu {
    pub total: f32,
    pub cores: Vec<f32>,
    pub mhz: f64,
}

#[derive(Clone, Default)]
pub struct Gpu {
    pub total: f32,
    pub engines: Vec<(String, f32)>,
    pub vram_used: u64,
    pub vram_total: u64,
    pub shared_used: u64,
}

#[derive(Clone, Default)]
pub struct Disk {
    pub name: String,
    pub active: f32,
    pub read: f64,
    pub write: f64,
}

#[derive(Clone, Default)]
pub struct Net {
    pub name: String,
    pub down: f64,
    pub up: f64,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub seq: u64,
    pub procs: Vec<Proc>,
    pub cpu: Cpu,
    pub mem: Memory,
    pub gpu: Gpu,
    pub disks: Vec<Disk>,
    pub nets: Vec<Net>,
    pub threads: u32,
    pub handles: u32,
    /// true: echte Datenträger-Bytes je Prozess.
    /// false (ältere Windows-Versionen): gesamte Ein-/Ausgabe je Prozess, auch Netzwerk und Pipes.
    pub disk_exact: bool,
}

pub enum Cmd {
    Interval(u64),
    Pause(bool),
}

pub type Shared = Arc<Mutex<Option<Arc<Snapshot>>>>;

/// Läuft, bis die Oberfläche den Kanal schließt.
pub fn run(shared: Shared, rx: Receiver<Cmd>, interval: u64, notify: impl Fn()) {
    let mut s = Sampler::new();
    s.sample();
    std::thread::sleep(Duration::from_millis(300));
    let mut interval = Duration::from_millis(interval);
    let mut paused = false;
    loop {
        let start = Instant::now();
        if !paused {
            *shared.lock().unwrap() = Some(Arc::new(s.sample()));
            notify();
        }
        loop {
            let wait =
                if paused { Duration::from_secs(3600) } else { interval.saturating_sub(start.elapsed()) };
            match rx.recv_timeout(wait) {
                Ok(Cmd::Interval(ms)) => interval = Duration::from_millis(ms),
                Ok(Cmd::Pause(p)) => paused = p,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

// --- Rohdaten aus NtQuerySystemInformation ---------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
struct RawProc {
    next: u32,
    threads: u32,
    ws_private: i64,
    _faults: u32,
    _thread_peak: u32,
    _cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name_len: u16,
    _name_max: u16,
    name: *const u16,
    _base_priority: i32,
    pid: usize,
    ppid: usize,
    handles: u32,
    session: u32,
    _key: usize,
    _virt_peak: usize,
    _virt: usize,
    _page_faults: u32,
    _ws_peak: usize,
    ws: usize,
    _paged_peak: usize,
    paged: usize,
    _nonpaged_peak: usize,
    nonpaged: usize,
    _pagefile: usize,
    _pagefile_peak: usize,
    private: usize,
    _read_ops: i64,
    _write_ops: i64,
    _other_ops: i64,
    read_bytes: i64,
    write_bytes: i64,
    _other_bytes: i64,
}
const _: () = assert!(size_of::<RawProc>() == 0x100);

/// Liest einen Wert an beliebiger Stelle. Windows richtet die Einträge nicht in jeder
/// Variante auf 8 Byte aus, ein direkter Zugriff wäre dann nicht erlaubt.
///
/// # Safety
/// `base + off` bis `base + off + size_of::<T>()` muss im gefüllten Puffer liegen.
unsafe fn peek<T: Copy>(base: *const u8, off: usize) -> T {
    unsafe { base.add(off).cast::<T>().read_unaligned() }
}

const THREAD: usize = 0x50;
const THREAD_EXT: usize = 0x88;
const CLASS_PROCESSES: u32 = 5;
/// Beide hängen hinter die Threads noch die echten Datenträgerwerte an. Klasse 57 geht
/// auf neueren Windows-Versionen ohne Adminrechte, Klasse 148 nur mit.
const CLASSES_WITH_DISK: [u32; 2] = [57, 148];
/// Mindestgröße dieses Anhangs (fünf Zähler zu je 8 Byte).
const DISK_EXT: usize = 40;
const CLASS_CORES: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RawCore {
    idle: i64,
    kernel: i64, // enthält idle
    user: i64,
    _dpc: i64,
    _interrupt: i64,
    _count: u32,
}

struct Prev {
    cpu_time: i64,
    read: u64,
    write: u64,
}

#[derive(Default)]
struct Counters {
    modified: Option<Counter>,
    standby: Vec<Counter>,
    nonpaged: Option<Counter>,
    paged: Option<Counter>,
    code: Option<Counter>,
    drivers: Option<Counter>,
    cache: Option<Counter>,
    perf: Option<Counter>,
    disk_read: Option<Counter>,
    disk_write: Option<Counter>,
    disk_idle: Option<Counter>,
    gpu_engine: Option<Counter>,
    gpu_proc_mem: Option<Counter>,
    gpu_mem: Option<Counter>,
    gpu_shared: Option<Counter>,
}

pub struct Sampler {
    seq: u64,
    last: Instant,
    buf: Vec<u64>,
    pdh_buf: Vec<u64>,
    class: u32,
    full: bool,
    prev: HashMap<Key, Prev>,
    prev_cores: Vec<RawCore>,
    prev_net: HashMap<u32, (u64, u64)>,
    query: Option<Query>,
    c: Counters,
    base_mhz: f64,
    installed: u64,
    vram_total: u64,
}

impl Sampler {
    pub fn new() -> Self {
        let query = Query::new();
        let mut c = Counters::default();
        if let Some(q) = &query {
            c = Counters {
                modified: q.add(r"\Memory\Modified Page List Bytes"),
                standby: [
                    r"\Memory\Standby Cache Normal Priority Bytes",
                    r"\Memory\Standby Cache Reserve Bytes",
                    r"\Memory\Standby Cache Core Bytes",
                ]
                .iter()
                .filter_map(|p| q.add(p))
                .collect(),
                nonpaged: q.add(r"\Memory\Pool Nonpaged Bytes"),
                paged: q.add(r"\Memory\Pool Paged Resident Bytes"),
                code: q.add(r"\Memory\System Code Resident Bytes"),
                drivers: q.add(r"\Memory\System Driver Resident Bytes"),
                cache: q.add(r"\Memory\System Cache Resident Bytes"),
                perf: q.add(r"\Processor Information(_Total)\% Processor Performance"),
                disk_read: q.add(r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
                disk_write: q.add(r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
                disk_idle: q.add(r"\PhysicalDisk(*)\% Idle Time"),
                gpu_engine: q.add(r"\GPU Engine(*)\Utilization Percentage"),
                gpu_proc_mem: q.add(r"\GPU Process Memory(*)\Dedicated Usage"),
                gpu_mem: q.add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
                gpu_shared: q.add(r"\GPU Adapter Memory(*)\Shared Usage"),
            };
        }
        let mut kb = 0u64;
        unsafe { windows_sys::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory(&mut kb) };
        let mut s = Self {
            seq: 0,
            last: Instant::now(),
            buf: vec![0; 128 * 1024],
            pdh_buf: Vec::new(),
            class: CLASS_PROCESSES,
            full: false,
            prev: HashMap::new(),
            prev_cores: Vec::new(),
            prev_net: HashMap::new(),
            query,
            c,
            base_mhz: reg_u32(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "~MHz").unwrap_or(0) as f64,
            installed: kb * 1024,
            vram_total: gpu_adapter().map_or(0, |g| g.1),
        };
        if let Some(class) = CLASSES_WITH_DISK.into_iter().find(|c| s.has_disk_values(*c)) {
            s.class = class;
            s.full = true;
        }
        s
    }

    /// Prüft, ob diese Windows-Version die Datenträgerwerte mitliefert: Dann liegt
    /// zwischen den Thread-Einträgen und dem Dateinamen der zusätzliche Anhang, und
    /// mindestens ein Prozess hat schon etwas gelesen oder geschrieben. Manche Windows-
    /// Server-Versionen liefern den Anhang, lassen die Zähler aber leer.
    fn has_disk_values(&mut self, class: u32) -> bool {
        if !self.query_processes(class) {
            return false;
        }
        let base = self.buf.as_ptr().cast::<u8>();
        let (mut off, mut named, mut any) = (0usize, 0, false);
        loop {
            // SAFETY: wie in `processes`.
            let raw = &unsafe { peek::<RawProc>(base, off) };
            if !raw.name.is_null() {
                let name_at = (raw.name as usize).wrapping_sub(base as usize + off);
                let threads_end = size_of::<RawProc>() + raw.threads as usize * THREAD_EXT;
                if name_at < threads_end + DISK_EXT || name_at > threads_end + 4096 {
                    return false;
                }
                // SAFETY: der Anhang liegt laut Prüfung davor vollständig im Eintrag.
                let disk = unsafe {
                    [peek::<u64>(base, off + threads_end), peek::<u64>(base, off + threads_end + 8)]
                };
                any |= disk[0] > 0 || disk[1] > 0;
                named += 1;
            }
            if raw.next == 0 {
                return named > 0 && any;
            }
            off += raw.next as usize;
        }
    }

    pub fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        let secs = now.duration_since(self.last).as_secs_f64().max(0.001);
        self.last = now;
        self.seq += 1;

        let cpu = self.cores();
        let mut procs = self.processes(secs, cpu.cores.len().max(1) as f64);
        if let Some(q) = &self.query {
            q.collect();
        }
        let gpu = self.gpu(&mut procs);
        let mem = self.memory(&mut procs);
        let windows = window_titles();
        for p in &mut procs {
            p.window = windows.get(&p.pid).cloned();
        }
        Snapshot {
            seq: self.seq,
            threads: procs.iter().map(|p| p.threads).sum(),
            handles: procs.iter().map(|p| p.handles).sum(),
            cpu: Cpu {
                mhz: self.base_mhz * self.c.perf.and_then(|c| c.value()).map_or(1.0, |p| p / 100.0),
                ..cpu
            },
            mem,
            gpu,
            disks: self.disks(),
            nets: self.nets(secs),
            procs,
            disk_exact: self.full,
        }
    }

    fn query_processes(&mut self, class: u32) -> bool {
        loop {
            let mut need = 0u32;
            let r = unsafe {
                NtQuerySystemInformation(
                    class,
                    self.buf.as_mut_ptr().cast(),
                    (self.buf.len() * 8) as u32,
                    &mut need,
                )
            };
            match r as u32 {
                0 => return true,
                // STATUS_INFO_LENGTH_MISMATCH / BUFFER_TOO_SMALL
                0xC000_0004 | 0xC000_0023 => {
                    let words = (need as usize / 8 + 16 * 1024).max(self.buf.len() * 5 / 4);
                    self.buf.resize(words, 0);
                }
                _ => return false,
            }
        }
    }

    fn processes(&mut self, secs: f64, cores: f64) -> Vec<Proc> {
        if !self.query_processes(self.class) {
            return Vec::new();
        }
        let thread_size = if self.full { THREAD_EXT } else { THREAD };
        let mut out = Vec::with_capacity(400);
        let mut prev = HashMap::with_capacity(400);
        let base = self.buf.as_ptr().cast::<u8>();
        let mut off = 0usize;
        loop {
            // SAFETY: Windows hat den Puffer gefüllt, `next` verkettet die Einträge.
            let raw = &unsafe { peek::<RawProc>(base, off) };
            let threads_at = off + size_of::<RawProc>();
            let ext_at = threads_at + raw.threads as usize * thread_size;

            // Eintrag 0 ist der Leerlauf, kein echter Prozess.
            if raw.pid != 0 {
                let (read, write) = if !self.full {
                    (raw.read_bytes as u64, raw.write_bytes as u64)
                } else if raw.next == 0 || ext_at + DISK_EXT <= off + raw.next as usize {
                    unsafe { (peek::<u64>(base, ext_at), peek::<u64>(base, ext_at + 8)) }
                } else {
                    (0, 0)
                };
                let cpu_time = raw.kernel + raw.user;
                let key = Key { pid: raw.pid as u32, created: raw.created };
                let (mut cpu, mut r, mut w) = (0.0, 0.0, 0.0);
                if let Some(p) = self.prev.get(&key) {
                    cpu = (cpu_time - p.cpu_time).max(0) as f64 / (secs * 1e7 * cores) * 100.0;
                    r = read.saturating_sub(p.read) as f64 / secs;
                    w = write.saturating_sub(p.write) as f64 / secs;
                }
                prev.insert(key, Prev { cpu_time, read, write });

                // Angehalten: jeder Thread wartet (5) aus dem Grund "Suspended" (5).
                let suspended = raw.threads > 0
                    && (0..raw.threads as usize).all(|i| unsafe {
                        let t = base.add(threads_at + i * thread_size);
                        peek::<u32>(t, 68) == 5 && peek::<u32>(t, 72) == 5
                    });
                let name = if raw.name.is_null() {
                    "System".to_owned()
                } else {
                    let chars = (0..raw.name_len as usize / 2)
                        .map(|i| unsafe { peek::<u16>(raw.name.cast(), i * 2) })
                        .collect::<Vec<_>>();
                    String::from_utf16_lossy(&chars)
                };
                out.push(Proc {
                    pid: key.pid,
                    ppid: raw.ppid as u32,
                    created: raw.created,
                    name,
                    threads: raw.threads,
                    handles: raw.handles,
                    session: raw.session,
                    cpu: cpu.min(100.0) as f32,
                    cpu_time,
                    working_set: raw.ws as u64,
                    ram: raw.ws_private.max(0) as u64,
                    commit: raw.private as u64,
                    kernel: (raw.paged + raw.nonpaged) as u64,
                    read: r,
                    write: w,
                    suspended,
                    ..Default::default()
                });
            }
            if raw.next == 0 {
                break;
            }
            off += raw.next as usize;
        }
        self.prev = prev;
        out
    }

    fn cores(&mut self) -> Cpu {
        let mut raw = vec![RawCore::default(); 256];
        let mut len = 0u32;
        let r = unsafe {
            NtQuerySystemInformation(
                CLASS_CORES,
                raw.as_mut_ptr().cast(),
                size_of_val(&raw[..]) as u32,
                &mut len,
            )
        };
        if r < 0 {
            return Cpu::default();
        }
        raw.truncate(len as usize / size_of::<RawCore>());
        let cores: Vec<f32> = raw
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let p = self.prev_cores.get(i).copied().unwrap_or(*n);
                let all = (n.kernel + n.user) - (p.kernel + p.user);
                let idle = n.idle - p.idle;
                if all <= 0 { 0.0 } else { ((all - idle) as f32 / all as f32 * 100.0).clamp(0.0, 100.0) }
            })
            .collect();
        self.prev_cores = raw;
        Cpu { total: cores.iter().sum::<f32>() / cores.len().max(1) as f32, cores, mhz: 0.0 }
    }

    /// Kern der Anzeige "Verstecktes RAM".
    ///
    /// Belegter RAM minus der Summe dessen, was die Prozessliste zeigt. Was Windows
    /// davon benennt, wird einzeln ausgewiesen, der Rest offen als Rest.
    fn memory(&mut self, procs: &mut Vec<Proc>) -> Memory {
        let mut pi: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
        pi.cb = size_of::<PERFORMANCE_INFORMATION>() as u32;
        if unsafe { GetPerformanceInfo(&mut pi, pi.cb) } == 0 {
            return Memory::default();
        }
        let page = pi.PageSize as u64;
        let total = pi.PhysicalTotal as u64 * page;
        let available = pi.PhysicalAvailable as u64 * page;
        let used = total.saturating_sub(available);

        // Der Kompressionsspeicher ist technisch ein Prozess, den der Task-Manager
        // ausblendet. Er gehört deshalb zum versteckten RAM.
        let mut compressed = 0;
        procs.retain(|p| {
            let is = p.name.eq_ignore_ascii_case("Memory Compression")
                || p.name.eq_ignore_ascii_case("MemCompression");
            if is {
                compressed += p.working_set;
            }
            !is
        });

        let programs: u64 = procs.iter().map(|p| p.ram).sum::<u64>().min(used);
        let hidden = used - programs;
        let get = |c: &Option<Counter>| c.and_then(|c| c.value()).unwrap_or(0.0).max(0.0) as u64;

        let mut rest = hidden;
        let mut parts = Vec::new();
        let mut take = |name, hint, bytes: u64| {
            let bytes = bytes.min(rest);
            rest -= bytes;
            parts.push(HiddenPart { name, hint, bytes });
        };
        take(
            Text("Komprimierter Speicher", "Compressed memory"),
            Text(
                "Windows presst selten genutzte Daten deiner Programme zusammen, statt sie auf die Festplatte auszulagern.",
                "Windows squeezes rarely used data of your programs together instead of paging it out to disk.",
            ),
            compressed,
        );
        take(
            Text("Kernel, fest im RAM", "Kernel, locked in RAM"),
            Text(
                "Nonpaged Pool: Daten von Windows und Treibern, die nie ausgelagert werden dürfen. Wächst dieser Wert dauerhaft, hat oft ein Treiber ein Speicherleck.",
                "Nonpaged pool: data of Windows and drivers that must never be paged out. If this value keeps growing, a driver often has a memory leak.",
            ),
            get(&self.c.nonpaged),
        );
        take(
            Text("Kernel, auslagerbar", "Kernel, pageable"),
            Text(
                "Paged Pool: Daten von Windows und Treibern, die gerade im RAM liegen, aber ausgelagert werden könnten.",
                "Paged pool: data of Windows and drivers that is in RAM right now but could be paged out.",
            ),
            get(&self.c.paged),
        );
        take(
            Text("Windows-Code und Treiber", "Windows code and drivers"),
            Text(
                "Der Programmcode des Windows-Kerns und der geladenen Treiber.",
                "The program code of the Windows kernel and the loaded drivers.",
            ),
            get(&self.c.code) + get(&self.c.drivers),
        );
        take(
            Text("Aktiver Dateicache", "Active file cache"),
            Text(
                "Dateiinhalte, mit denen Windows gerade arbeitet. Den ruhenden Cache zeigt die Leiste getrennt.",
                "File contents Windows is working with right now. The bar shows the idle cache separately.",
            ),
            get(&self.c.cache),
        );
        take(
            Text("Wartet aufs Speichern", "Waiting to be saved"),
            Text(
                "Geänderte Seiten, die Windows erst auf die Festplatte schreiben muss, bevor der RAM wieder frei wird.",
                "Modified pages that Windows must write to disk before the RAM becomes free again.",
            ),
            get(&self.c.modified),
        );
        parts.push(HiddenPart {
            name: Text("Geteilt, Treiber und Rest", "Shared, drivers and rest"),
            hint: Text("Gemeinsam genutzte Bibliotheken, von Treibern oder der Grafikkarte gesperrter RAM, virtuelle Maschinen und Seitentabellen. Windows verrät keine genauere Aufteilung.", "Shared libraries, RAM locked by drivers or the graphics card, virtual machines and page tables. Windows does not reveal a finer breakdown."),
            bytes: rest,
        });

        let standby = (self.c.standby.iter().filter_map(|c| c.value()).sum::<f64>() as u64).min(available);
        Memory {
            installed: self.installed,
            total,
            used,
            programs,
            hidden,
            hidden_parts: parts,
            standby,
            free: available - standby,
            commit: pi.CommitTotal as u64 * page,
            commit_limit: pi.CommitLimit as u64 * page,
        }
    }

    fn gpu(&mut self, procs: &mut [Proc]) -> Gpu {
        // Instanzname: pid_123_luid_0x0_0xABC_phys_0_eng_3_engtype_VideoDecode
        let mut per_proc: HashMap<(u32, String), f64> = HashMap::new();
        let mut per_engine: HashMap<String, f64> = HashMap::new();
        if let Some(c) = self.c.gpu_engine {
            c.each(&mut self.pdh_buf, |name, v| {
                if v <= 0.0 {
                    return;
                }
                if let Some((pid, engine)) = split_pid(name) {
                    *per_proc.entry((pid, engine.to_owned())).or_default() += v;
                    *per_engine.entry(engine.to_owned()).or_default() += v;
                }
            });
        }
        // Wie im Task-Manager zählt die am stärksten belastete Einheit.
        let mut gpu: HashMap<u32, f64> = HashMap::new();
        for ((pid, _), v) in per_proc {
            let e = gpu.entry(pid).or_default();
            *e = e.max(v);
        }
        let mut engines: HashMap<String, f32> = HashMap::new();
        for (engine, v) in per_engine {
            let kind = engine.rsplit("engtype_").next().unwrap_or("").to_owned();
            let e = engines.entry(kind).or_default();
            *e = e.max(v.min(100.0) as f32);
        }
        let mut vram: HashMap<u32, u64> = HashMap::new();
        if let Some(c) = self.c.gpu_proc_mem {
            c.each(&mut self.pdh_buf, |name, v| {
                if let Some((pid, _)) = split_pid(name) {
                    *vram.entry(pid).or_default() += v.max(0.0) as u64;
                }
            });
        }
        for p in procs.iter_mut() {
            p.gpu = gpu.get(&p.pid).map_or(0.0, |v| v.min(100.0) as f32);
            p.vram = vram.get(&p.pid).copied().unwrap_or(0);
        }
        let mut largest = |c: Option<Counter>| {
            let mut max = 0.0f64;
            if let Some(c) = c {
                c.each(&mut self.pdh_buf, |_, v| max = max.max(v));
            }
            max as u64
        };
        let vram_used = largest(self.c.gpu_mem);
        let shared_used = largest(self.c.gpu_shared);
        let mut engines: Vec<_> = engines.into_iter().collect();
        engines.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        Gpu {
            total: engines.first().map_or(0.0, |e| e.1),
            engines,
            vram_used,
            vram_total: self.vram_total,
            shared_used,
        }
    }

    fn disks(&mut self) -> Vec<Disk> {
        let mut map: HashMap<String, Disk> = HashMap::new();
        let mut fill = |c: Option<Counter>, set: fn(&mut Disk, f64)| {
            if let Some(c) = c {
                c.each(&mut self.pdh_buf, |name, v| {
                    if name != "_Total" {
                        let d = map.entry(name.to_owned()).or_default();
                        d.name = name.to_owned();
                        set(d, v);
                    }
                });
            }
        };
        fill(self.c.disk_read, |d, v| d.read = v);
        fill(self.c.disk_write, |d, v| d.write = v);
        fill(self.c.disk_idle, |d, v| d.active = (100.0 - v).clamp(0.0, 100.0) as f32);
        let mut v: Vec<_> = map.into_values().collect();
        for d in &mut v {
            // "0 C: D:" wird zu "C: D:", Datenträger ohne Buchstaben bleiben nummeriert.
            d.name = match d.name.split_once(' ') {
                Some((_, letters)) => letters.to_owned(),
                None => trf!("Datenträger {}", "Disk {}", d.name),
            };
        }
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    fn nets(&mut self, secs: f64) -> Vec<Net> {
        let mut out = Vec::new();
        unsafe {
            let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table) != 0 {
                return out;
            }
            let rows = std::slice::from_raw_parts(
                (&raw const (*table).Table).cast::<MIB_IF_ROW2>(),
                (*table).NumEntries as usize,
            );
            let mut seen = HashMap::new();
            for r in rows {
                // Nur echte Hardware (Bit 0), keine Filter (Bit 1), nur verbunden.
                let flags = r.InterfaceAndOperStatusFlags._bitfield;
                if flags & 0b11 != 0b01 || r.OperStatus != 1 {
                    continue;
                }
                let (down, up) = self.prev_net.get(&r.InterfaceIndex).map_or((0.0, 0.0), |p| {
                    (
                        r.InOctets.saturating_sub(p.0) as f64 / secs,
                        r.OutOctets.saturating_sub(p.1) as f64 / secs,
                    )
                });
                seen.insert(r.InterfaceIndex, (r.InOctets, r.OutOctets));
                out.push(Net { name: from_buf(&r.Alias), down, up });
            }
            self.prev_net = seen;
            FreeMibTable(table.cast());
        }
        out
    }
}

/// "pid_123_luid_…" wird zu (123, "luid_…").
fn split_pid(name: &str) -> Option<(u32, &str)> {
    let (pid, rest) = name.strip_prefix("pid_")?.split_once('_')?;
    Some((pid.parse().ok()?, rest))
}

/// Name und Speichergröße der Grafikkarte mit dem meisten eigenen Speicher.
pub fn gpu_adapter() -> Option<(String, u64)> {
    use windows::Win32::Graphics::Dxgi::*;
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut best: Option<(String, u64)> = None;
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else { break };
            let Ok(d) = adapter.GetDesc1() else { continue };
            let size = d.DedicatedVideoMemory as u64;
            if best.as_ref().is_none_or(|b| size > b.1) {
                best = Some((from_buf(&d.Description), size));
            }
        }
        best
    }
}

/// PID → Titel des ersten sichtbaren Hauptfensters.
fn window_titles() -> HashMap<u32, String> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" fn visit(hwnd: HWND, lp: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() {
                return 1;
            }
            // "Cloaked": existiert, wird aber nicht gezeigt (z. B. ruhende Store-Apps).
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(hwnd, 14, (&raw mut cloaked).cast(), 4);
            let mut buf = [0u16; 256];
            if cloaked != 0 || GetWindowTextW(hwnd, buf.as_mut_ptr(), 256) == 0 {
                return 1;
            }
            let title = from_buf(&buf);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if title != "Program Manager" {
                let map = &mut *(lp as *mut HashMap<u32, String>);
                map.entry(pid).or_insert(title);
            }
            1
        }
    }
    let mut map: HashMap<u32, String> = HashMap::new();
    unsafe { EnumWindows(Some(visit), (&raw mut map) as LPARAM) };
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_gpu_instance_names() {
        assert_eq!(
            split_pid("pid_123_luid_0x0_0xD1B2_phys_0_eng_3_engtype_VideoDecode"),
            Some((123, "luid_0x0_0xD1B2_phys_0_eng_3_engtype_VideoDecode"))
        );
        assert_eq!(split_pid("_Total"), None);
    }

    #[test]
    fn memory_adds_up() {
        let mut s = Sampler::new();
        s.sample();
        let m = s.sample().mem;
        assert!(m.total > 0 && m.used <= m.total);
        assert_eq!(m.programs + m.hidden, m.used);
        assert_eq!(m.hidden_parts.iter().map(|p| p.bytes).sum::<u64>(), m.hidden);
        assert_eq!(m.used + m.standby + m.free, m.total);
    }

    #[test]
    fn finds_itself() {
        let snap = Sampler::new().sample();
        let me = snap.procs.iter().find(|p| p.pid == std::process::id()).expect("eigener Prozess fehlt");
        assert!(me.ram > 0 && me.threads > 0 && me.created > 0);
    }

    /// Die Datenträgerwerte sind nicht dokumentiert. Schreibt dieser Test 32 MB auf
    /// die Platte, müssen sie auftauchen. Meist beim eigenen Prozess, manche Windows-
    /// Versionen rechnen sie aber dem Systemprozess zu, der den Cache wegschreibt.
    #[test]
    fn disk_counters_see_real_writes() {
        use std::io::Write;
        let mut s = Sampler::new();
        s.sample();
        if !s.full {
            return; // älteres Windows ohne diese Werte
        }
        let path = std::env::temp_dir().join("better-process-explorer-test.bin");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&vec![7u8; 32 << 20]).unwrap();
        f.sync_all().unwrap();
        let secs = s.last.elapsed().as_secs_f64();
        let snap = s.sample();
        drop(f);
        let _ = std::fs::remove_file(&path);
        let me = snap.procs.iter().find(|p| p.pid == std::process::id()).unwrap();
        let all: f64 = snap.procs.iter().map(|p| p.write).sum();
        let (mine, total) = (me.write * secs, all * secs);
        assert!(mine < 60e6, "eigener Prozess: {mine}");
        assert!(total >= 30e6, "eigener Prozess: {mine}, alle: {total}");
    }
}
