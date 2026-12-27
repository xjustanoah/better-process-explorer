//! Unveränderliche Angaben zu einem Prozess: Beschreibung, Pfad, Nutzer, Icon, Dienste.
//! Das Nachschlagen läuft in einem eigenen Thread, damit die Anzeige nie wartet.

use crate::lang::tr;
use crate::sampler::{Key, Shared};
use crate::win::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Programm-Icon als RGBA-Pixel. Windows liefert es passend zur Skalierung: 32×32 bei 100 %, 48×48 bei 150 %.
pub struct Icon {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct Info {
    pub path: Option<String>,
    /// Dateibeschreibung in der Sprache von Windows.
    pub title: Option<String>,
    /// Dateibeschreibung im Original, meist Englisch.
    pub title_en: Option<String>,
    pub company: Option<String>,
    pub user: Option<String>,
    pub command: Option<String>,
    /// Teil von Windows (liegt im Windows-Ordner oder hat keinen lesbaren Pfad).
    pub system: bool,
    /// Windows stürzt ab, wenn dieser Prozess endet.
    pub critical: bool,
}

#[derive(Default)]
pub struct Store {
    pub info: HashMap<Key, Arc<Info>>,
    /// Icon je Programmpfad.
    pub icons: HashMap<String, Arc<Icon>>,
    /// PID → Anzeigenamen der Windows-Dienste darin.
    pub services: HashMap<u32, Vec<String>>,
}

pub type SharedStore = Arc<Mutex<Store>>;

pub fn run(shared: Shared, store: SharedStore, notify: impl Fn()) {
    // Das Auslesen von Icons über die Shell braucht COM.
    unsafe {
        windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), 2);
    }
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase();
    let mut last_services: Option<Instant> = None;
    let mut versions: HashMap<String, [Option<String>; 3]> = HashMap::new();
    let mut seen = 0;
    loop {
        // Arc::strong_count == 1: Oberfläche und Messkern sind beendet.
        if Arc::strong_count(&store) == 1 {
            return;
        }
        let snap = shared.lock().unwrap().clone();
        let Some(snap) = snap.filter(|s| s.seq != seen) else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        seen = snap.seq;

        if last_services.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            last_services = Some(Instant::now());
            let s = services();
            store.lock().unwrap().services = s;
        }

        let todo: Vec<_> = {
            let mut st = store.lock().unwrap();
            let alive: std::collections::HashSet<Key> = snap.procs.iter().map(|p| p.key()).collect();
            st.info.retain(|k, _| alive.contains(k));
            // Programme mit Fenster zuerst, die sieht man am ehesten.
            let mut v: Vec<_> = snap.procs.iter().filter(|p| !st.info.contains_key(&p.key())).collect();
            v.sort_by_key(|p| p.window.is_none());
            v.into_iter().map(|p| p.key()).collect()
        };
        let changed = !todo.is_empty();
        for (i, key) in todo.into_iter().enumerate() {
            let mut info = lookup(key.pid);
            if let Some(path) = &info.path {
                let [title, title_en, company] = versions
                    .entry(path.clone())
                    .or_insert_with(|| {
                        let (title, company) = version_info(path, FILE_VER_GET_LOCALISED);
                        [title, version_info(path, FILE_VER_GET_NEUTRAL).0, company]
                    })
                    .clone();
                info.title = title;
                info.title_en = title_en;
                info.company = company;
                info.system = path.to_lowercase().starts_with(&windir);
                if !store.lock().unwrap().icons.contains_key(path)
                    && let Some(icon) = icon(path)
                {
                    store.lock().unwrap().icons.insert(path.clone(), Arc::new(icon));
                }
            } else {
                info.system = true;
            }
            store.lock().unwrap().info.insert(key, Arc::new(info));
            if i % 40 == 39 {
                notify();
            }
        }
        if changed {
            notify();
        }
    }
}

fn lookup(pid: u32) -> Info {
    let mut info = Info::default();
    let Some(h) = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }) else {
        return info;
    };
    unsafe {
        let mut buf = vec![0u16; 2048];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut len) != 0 {
            info.path = Some(String::from_utf16_lossy(&buf[..len as usize]));
        }
        let mut critical = 0;
        info.critical = IsProcessCritical(h.0, &mut critical) != 0 && critical != 0;
        info.user = user_name(h.0);
        info.command = command_line(h.0);
    }
    info
}

unsafe fn user_name(process: HANDLE) -> Option<String> {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = Handle(token);
        let mut buf = [0u64; 64];
        let mut len = 0;
        if GetTokenInformation(
            token.0,
            TokenUser,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut len,
        ) == 0
        {
            return None;
        }
        let sid = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut n, mut d, mut kind) = (256, 256, 0);
        let ok = LookupAccountSidW(
            std::ptr::null(),
            sid,
            name.as_mut_ptr(),
            &mut n,
            domain.as_mut_ptr(),
            &mut d,
            &mut kind,
        );
        (ok != 0).then(|| from_buf(&name))
    }
}

unsafe fn command_line(process: HANDLE) -> Option<String> {
    const PROCESS_COMMAND_LINE: u32 = 60;
    #[repr(C)]
    struct UnicodeString {
        len: u16,
        max: u16,
        buf: *const u16,
    }
    unsafe {
        let mut buf = vec![0u64; 8 * 1024 + 64];
        let mut len = 0;
        let r = NtQueryInformationProcess(
            process,
            PROCESS_COMMAND_LINE,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut len,
        );
        if r != 0 {
            return None;
        }
        let s = &*buf.as_ptr().cast::<UnicodeString>();
        if s.buf.is_null() || s.len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(s.buf, s.len as usize / 2)))
    }
}

/// (Beschreibung, Hersteller) aus den Versionsinfos der Datei.
fn version_info(path: &str, flags: u32) -> (Option<String>, Option<String>) {
    unsafe {
        let w = wide(path);
        let size = GetFileVersionInfoSizeExW(flags, w.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return (None, None);
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoExW(flags, w.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return (None, None);
        }
        let mut ptr = std::ptr::null_mut();
        let mut len = 0;
        let found = VerQueryValueW(
            data.as_ptr().cast(),
            wide(r"\VarFileInfo\Translation").as_ptr(),
            &mut ptr,
            &mut len,
        ) != 0
            && len >= 4;
        let lang = if found {
            let p = ptr.cast::<u16>();
            (p.read_unaligned(), p.add(1).read_unaligned())
        } else {
            (0x0409, 0x04B0)
        };
        let read = |field: &str| {
            let mut ptr = std::ptr::null_mut();
            let mut len = 0;
            let key = wide(&format!(r"\StringFileInfo\{:04x}{:04x}\{field}", lang.0, lang.1));
            if VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut ptr, &mut len) == 0 || len == 0 {
                return None;
            }
            let s = from_buf(std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize));
            let s = s.trim();
            (!s.is_empty()).then(|| s.to_owned())
        };
        (read("FileDescription"), read("CompanyName"))
    }
}

/// Programm-Icon in der Größe, die Windows für die aktuelle Skalierung vorsieht.
fn icon(path: &str) -> Option<Icon> {
    unsafe {
        let mut fi: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            wide(path).as_ptr(),
            0,
            &mut fi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || fi.hIcon.is_null() {
            return None;
        }
        let icon = icon_pixels(fi.hIcon);
        DestroyIcon(fi.hIcon);
        icon
    }
}

/// Liest ein Icon vollständig aus, egal wie groß es ist.
///
/// # Safety
/// `icon` muss ein gültiges Icon-Handle sein.
unsafe fn icon_pixels(icon: HICON) -> Option<Icon> {
    unsafe {
        let mut ii: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon, &mut ii) == 0 {
            return None;
        }
        let mut bm: BITMAP = std::mem::zeroed();
        let mut rgba = Vec::new();
        let mut lines = 0;
        if !ii.hbmColor.is_null()
            && GetObjectW(ii.hbmColor.cast(), size_of::<BITMAP>() as i32, (&raw mut bm).cast()) != 0
        {
            rgba = vec![0u8; bm.bmWidth as usize * bm.bmHeight as usize * 4];
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = bm.bmWidth;
            bmi.bmiHeader.biHeight = -bm.bmHeight;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            let dc = GetDC(std::ptr::null_mut());
            lines = GetDIBits(dc, ii.hbmColor, 0, bm.bmHeight as u32, rgba.as_mut_ptr().cast(), &mut bmi, 0);
            ReleaseDC(std::ptr::null_mut(), dc);
        }
        DeleteObject(ii.hbmColor.cast());
        DeleteObject(ii.hbmMask.cast());
        if lines == 0 {
            return None;
        }
        // Alte Icons haben keinen Alphakanal.
        let opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
            if opaque {
                p[3] = 255;
            }
        }
        Some(Icon { size: [bm.bmWidth as usize, bm.bmHeight as usize], rgba })
    }
}

fn services() -> HashMap<u32, Vec<String>> {
    let mut map: HashMap<u32, Vec<String>> = HashMap::new();
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ENUMERATE_SERVICE);
        if scm.is_null() {
            return map;
        }
        let mut buf = vec![0u64; 64 * 1024];
        let (mut need, mut count, mut resume) = (0, 0, 0);
        loop {
            let ok = EnumServicesStatusExW(
                scm,
                0,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                buf.as_mut_ptr().cast(),
                (buf.len() * 8) as u32,
                &mut need,
                &mut count,
                &mut resume,
                std::ptr::null(),
            );
            let more = ok == 0 && GetLastError() == ERROR_MORE_DATA;
            if ok == 0 && !more {
                break;
            }
            let items = std::slice::from_raw_parts(
                buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            );
            for s in items {
                map.entry(s.ServiceStatusProcess.dwProcessId).or_default().push(from_pwstr(s.lpDisplayName));
            }
            if !more || count == 0 {
                break;
            }
        }
        CloseServiceHandle(scm);
    }
    map
}

/// Kurze Erklärung für Prozesse, bei denen der Name allein nichts sagt.
pub fn explain(exe: &str) -> Option<&'static str> {
    Some(match exe.to_lowercase().as_str() {
        "system" => tr(
            "Der Windows-Kern selbst. Hier laufen Treiber und grundlegende Aufgaben.",
            "The Windows kernel itself. Drivers and basic tasks run here.",
        ),
        "registry" => tr(
            "Hält die Windows-Registrierung (Einstellungen von Windows und Programmen) im RAM.",
            "Keeps the Windows registry (settings of Windows and programs) in RAM.",
        ),
        "secure system" => tr(
            "Abgeschotteter Bereich, der Kennwörter und Schlüssel vor Schadsoftware schützt.",
            "Isolated area that protects passwords and keys from malware.",
        ),
        "smss.exe" => {
            tr("Startet die Windows-Sitzungen beim Hochfahren.", "Starts the Windows sessions at boot.")
        }
        "csrss.exe" => tr(
            "Grundbaustein von Windows für Fenster und Konsolen. Ohne ihn stürzt Windows ab.",
            "Core part of Windows for windows and consoles. Windows crashes without it.",
        ),
        "wininit.exe" => tr(
            "Startet beim Hochfahren die wichtigsten Windows-Dienste.",
            "Starts the most important Windows services at boot.",
        ),
        "winlogon.exe" => tr(
            "Kümmert sich um An- und Abmeldung und den Sperrbildschirm.",
            "Handles sign-in, sign-out and the lock screen.",
        ),
        "services.exe" => {
            tr("Startet und überwacht alle Windows-Dienste.", "Starts and monitors all Windows services.")
        }
        "lsass.exe" => tr(
            "Prüft Anmeldungen und verwaltet Sicherheitsrichtlinien.",
            "Verifies sign-ins and manages security policies.",
        ),
        "lsaiso.exe" => tr(
            "Schützt Anmeldedaten in einem abgeschotteten Bereich.",
            "Protects credentials in an isolated area.",
        ),
        "svchost.exe" => tr(
            "Sammelbehälter für Windows-Dienste. Welche Dienste darin laufen, steht unten.",
            "Host for Windows services. The services running in it are listed below.",
        ),
        "dwm.exe" => tr(
            "Zeichnet alle Fenster, Transparenz und Animationen auf den Bildschirm.",
            "Draws all windows, transparency and animations on the screen.",
        ),
        "explorer.exe" => tr(
            "Taskleiste, Startmenü, Desktop und die Ordnerfenster.",
            "Taskbar, Start menu, desktop and folder windows.",
        ),
        "fontdrvhost.exe" => tr(
            "Stellt Schriftarten sicher dar, getrennt vom Windows-Kern.",
            "Renders fonts safely, separate from the Windows kernel.",
        ),
        "sihost.exe" => tr(
            "Betreibt Teile der Oberfläche wie Infocenter und Teilen-Dialog.",
            "Runs parts of the interface such as the notification center and share dialog.",
        ),
        "taskhostw.exe" => tr(
            "Führt geplante Aufgaben aus Windows-Bibliotheken aus.",
            "Runs scheduled tasks from Windows libraries.",
        ),
        "ctfmon.exe" => tr(
            "Verantwortlich für Tastatursprachen, Handschrift und Texteingabe.",
            "Responsible for keyboard languages, handwriting and text input.",
        ),
        "runtimebroker.exe" => tr(
            "Überwacht, welche Rechte Store-Apps nutzen dürfen.",
            "Controls which permissions Store apps may use.",
        ),
        "applicationframehost.exe" => tr(
            "Stellt die Fensterrahmen für Store-Apps bereit.",
            "Provides the window frames for Store apps.",
        ),
        "searchindexer.exe" => tr(
            "Durchsucht Dateien im Voraus, damit die Windows-Suche schnell ist.",
            "Indexes files in advance so that Windows Search is fast.",
        ),
        "searchhost.exe" => tr("Die Suche im Startmenü.", "The search in the Start menu."),
        "startmenuexperiencehost.exe" => tr("Das Startmenü.", "The Start menu."),
        "shellexperiencehost.exe" => tr(
            "Teile der Taskleiste wie Uhr und Kalender.",
            "Parts of the taskbar such as clock and calendar.",
        ),
        "textinputhost.exe" => tr(
            "Emoji-Auswahl, Bildschirmtastatur und Zwischenablageverlauf.",
            "Emoji picker, touch keyboard and clipboard history.",
        ),
        "spoolsv.exe" => tr("Verwaltet Druckaufträge.", "Manages print jobs."),
        "audiodg.exe" => tr(
            "Verarbeitet den Ton aller Programme samt Klangeffekten.",
            "Processes the sound of all programs including audio effects.",
        ),
        "msmpeng.exe" => tr(
            "Microsoft Defender. Prüft Dateien auf Viren, braucht dabei zeitweise viel CPU und Datenträger.",
            "Microsoft Defender. Scans files for viruses and at times uses a lot of CPU and disk.",
        ),
        "nissrv.exe" => tr(
            "Microsoft Defender. Prüft den Netzwerkverkehr.",
            "Microsoft Defender. Inspects network traffic.",
        ),
        "smartscreen.exe" => tr(
            "Warnt vor unbekannten oder gefährlichen Programmen und Downloads.",
            "Warns about unknown or dangerous programs and downloads.",
        ),
        "securityhealthservice.exe" | "securityhealthsystray.exe" => tr(
            "Windows-Sicherheit: meldet den Schutzstatus deines PCs.",
            "Windows Security: reports the protection status of your PC.",
        ),
        "wmiprvse.exe" => tr(
            "Liefert Systeminformationen an andere Programme.",
            "Provides system information to other programs.",
        ),
        "conhost.exe" | "openconsole.exe" => tr(
            "Stellt das Fenster für Kommandozeilenprogramme bereit.",
            "Provides the window for command-line programs.",
        ),
        "dllhost.exe" => tr(
            "Führt Windows-Bausteine in einem eigenen Prozess aus, zum Beispiel Vorschaubilder.",
            "Runs Windows components in a separate process, for example thumbnails.",
        ),
        "msedgewebview2.exe" => tr(
            "Edge-Baustein, mit dem andere Programme Webinhalte anzeigen.",
            "Edge component that other programs use to show web content.",
        ),
        "tiworker.exe" | "trustedinstaller.exe" => {
            tr("Installiert Windows-Updates.", "Installs Windows updates.")
        }
        "wudfhost.exe" => tr(
            "Führt Treiber aus, die außerhalb des Windows-Kerns laufen.",
            "Runs drivers that live outside the Windows kernel.",
        ),
        "vmmem" | "vmmemwsl" | "vmmemws" => tr(
            "Speicher und CPU einer virtuellen Maschine, zum Beispiel WSL oder Docker.",
            "Memory and CPU of a virtual machine, for example WSL or Docker.",
        ),
        "nvcontainer.exe" | "nvdisplay.container.exe" => {
            tr("Dienste des NVIDIA-Grafiktreibers.", "Services of the NVIDIA graphics driver.")
        }
        "compattelrunner.exe" => tr(
            "Sammelt ab und zu Daten für Microsoft, ob dein PC zu kommenden Updates passt.",
            "Occasionally collects data for Microsoft on whether your PC is ready for upcoming updates.",
        ),
        "betterprocessexplorer.exe" => tr("Dieses Programm.", "This program."),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Größen, die Windows bei 100 bis 300 % Skalierung liefert.
    #[test]
    fn reads_whole_icon_at_every_scale() {
        let file = wide(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon.ico"));
        for size in [32, 40, 48, 56, 64, 72, 80, 96] {
            let icon = unsafe {
                let h =
                    LoadImageW(std::ptr::null_mut(), file.as_ptr(), IMAGE_ICON, size, size, LR_LOADFROMFILE);
                assert!(!h.is_null(), "{size}");
                let icon = icon_pixels(h).unwrap();
                DestroyIcon(h);
                icon
            };
            let n = size as usize;
            assert_eq!(icon.size, [n, n]);
            assert_eq!(icon.rgba.len(), n * n * 4);
            // Das Motiv ist punktsymmetrisch: Ist es rechts unten abgeschnitten, passen die Ränder nicht.
            let seen = |x: usize, y: usize| icon.rgba[(y * n + x) * 4 + 3] > 127;
            let filled: Vec<usize> = (0..n).filter(|&y| (0..n).any(|x| seen(x, y))).collect();
            let (top, bottom) = (filled[0], n - 1 - filled[filled.len() - 1]);
            assert!(top.abs_diff(bottom) <= 1, "{size}: oben {top}, unten {bottom}");
        }
    }
}
