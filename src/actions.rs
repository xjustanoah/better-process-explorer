//! Alles, was in das System eingreift: beenden, anhalten, Priorität, Adminrechte.

use crate::lang::{Text, tr};
use crate::sampler::Key;
use crate::trf;
use crate::win::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;

pub const PRIORITIES: [(Text, u32); 5] = [
    (Text("Hoch", "High"), HIGH_PRIORITY_CLASS),
    (Text("Höher als normal", "Above normal"), ABOVE_NORMAL_PRIORITY_CLASS),
    (Text("Normal", "Normal"), NORMAL_PRIORITY_CLASS),
    (Text("Niedriger als normal", "Below normal"), BELOW_NORMAL_PRIORITY_CLASS),
    (Text("Niedrig", "Low"), IDLE_PRIORITY_CLASS),
];

/// Öffnet genau diesen Prozess. Hat Windows die PID inzwischen neu vergeben, schlägt es fehl.
fn open(key: Key, access: u32) -> Result<Handle, String> {
    let h = Handle::new(unsafe { OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION, 0, key.pid) })
        .ok_or_else(last_error)?;
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [created, exited, kernel, user] = &mut t;
    if unsafe { GetProcessTimes(h.0, created, exited, kernel, user) } == 0 {
        return Err(last_error());
    }
    let created = (created.dwHighDateTime as i64) << 32 | created.dwLowDateTime as i64;
    if created != key.created {
        return Err(tr("Prozess existiert nicht mehr", "Process no longer exists").into());
    }
    Ok(h)
}

pub fn kill(key: Key) -> Result<(), String> {
    let h = open(key, PROCESS_TERMINATE)?;
    let mut critical = 0;
    if unsafe { IsProcessCritical(h.0, &mut critical) } != 0 && critical != 0 {
        return Err(tr(
            "Windows braucht diesen Prozess und würde sofort abstürzen",
            "Windows needs this process and would crash immediately",
        )
        .into());
    }
    if unsafe { TerminateProcess(h.0, 1) } == 0 { Err(last_error()) } else { Ok(()) }
}

pub fn suspend(key: Key, on: bool) -> Result<(), String> {
    let h = open(key, PROCESS_SUSPEND_RESUME)?;
    let r = unsafe { if on { NtSuspendProcess(h.0) } else { NtResumeProcess(h.0) } };
    if r < 0 { Err(trf!("Windows-Fehler {r:#x}", "Windows error {r:#x}")) } else { Ok(()) }
}

pub fn priority(key: Key) -> Option<u32> {
    let h = open(key, 0).ok()?;
    match unsafe { GetPriorityClass(h.0) } {
        0 => None,
        p => Some(p),
    }
}

pub fn set_priority(key: Key, class: u32) -> Result<(), String> {
    let h = open(key, PROCESS_SET_INFORMATION)?;
    if unsafe { SetPriorityClass(h.0, class) } == 0 { Err(last_error()) } else { Ok(()) }
}

/// Öffnet den Ordner im Explorer und markiert die Datei.
pub fn reveal(path: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{path}\"")).spawn();
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Startet das Programm neu. Windows fragt selbst nach der Zustimmung.
pub fn restart_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("runas").as_ptr(),
            wide(&exe.to_string_lossy()).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    r as usize > 32
}

/// Mit Adminrechten: auch Prozesse anderer Nutzer und Dienste lesen dürfen.
pub fn enable_debug_privilege() {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) == 0 {
            return;
        }
        let token = Handle(token);
        let mut luid = LUID { LowPart: 0, HighPart: 0 };
        if LookupPrivilegeValueW(std::ptr::null(), wide("SeDebugPrivilege").as_ptr(), &mut luid) == 0 {
            return;
        }
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
        };
        AdjustTokenPrivileges(token.0, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
    }
}
