//! Kleine Hilfen rund um die Windows-API.

use crate::lang::tr;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Registry::*;

#[link(name = "ntdll")]
unsafe extern "system" {
    pub fn NtQuerySystemInformation(class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    pub fn NtQueryInformationProcess(
        process: HANDLE,
        class: u32,
        buf: *mut c_void,
        len: u32,
        ret: *mut u32,
    ) -> i32;
    pub fn NtSuspendProcess(process: HANDLE) -> i32;
    pub fn NtResumeProcess(process: HANDLE) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetUserDefaultUILanguage() -> u16;
    pub fn FileTimeToSystemTime(file: *const FILETIME, system: *mut c_void) -> i32;
}

/// Schließt das Handle automatisch beim Verlassen des Gültigkeitsbereichs.
pub struct Handle(pub HANDLE);

impl Handle {
    pub fn new(h: HANDLE) -> Option<Self> {
        (!h.is_null() && h != INVALID_HANDLE_VALUE).then_some(Self(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Liest einen nullterminierten UTF-16-String.
///
/// # Safety
/// `p` muss null sein oder auf einen nullterminierten String zeigen.
pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

pub fn from_buf(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

pub fn reg_string(key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut len = size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    (r == 0).then(|| from_buf(&buf).trim().to_owned())
}

pub fn reg_u32(key: &str, value: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut v).cast(),
            &mut len,
        )
    };
    (r == 0).then_some(v)
}

/// Lesbarer Text zum letzten Windows-Fehler.
pub fn last_error() -> String {
    match unsafe { GetLastError() } {
        ERROR_ACCESS_DENIED => tr(
            "Zugriff verweigert (Adminrechte nötig oder Prozess geschützt)",
            "Access denied (admin rights needed or process is protected)",
        )
        .into(),
        ERROR_INVALID_PARAMETER => tr("Prozess existiert nicht mehr", "Process no longer exists").into(),
        code => std::io::Error::from_raw_os_error(code as i32).to_string(),
    }
}
