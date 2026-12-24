//! Dünne Hülle um die Windows-Leistungsindikatoren (PDH).

use crate::win::{from_pwstr, wide};
use windows_sys::Win32::System::Performance::*;

const MORE_DATA: u32 = 0x8000_07D2;
const FORMAT: u32 = 0x200 | 0x8000; // DOUBLE | NOCAP100

pub struct Query(PDH_HQUERY);
#[derive(Clone, Copy)]
pub struct Counter(PDH_HCOUNTER);

impl Query {
    pub fn new() -> Option<Self> {
        let mut q = std::ptr::null_mut();
        (unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) } == 0).then_some(Self(q))
    }

    /// Englische Pfade funktionieren unabhängig von der Windows-Sprache.
    pub fn add(&self, path: &str) -> Option<Counter> {
        let mut c = std::ptr::null_mut();
        let r = unsafe { PdhAddEnglishCounterW(self.0, wide(path).as_ptr(), 0, &mut c) };
        (r == 0).then_some(Counter(c))
    }

    pub fn collect(&self) {
        unsafe { PdhCollectQueryData(self.0) };
    }
}

impl Counter {
    pub fn value(&self) -> Option<f64> {
        unsafe {
            let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
            let r = PdhGetFormattedCounterValue(self.0, FORMAT, std::ptr::null_mut(), &mut v);
            (r == 0 && v.CStatus <= 1).then_some(v.Anonymous.doubleValue)
        }
    }

    /// Alle Instanzen eines Platzhalter-Indikators.
    pub fn each(&self, buf: &mut Vec<u64>, mut f: impl FnMut(&str, f64)) {
        unsafe {
            for _ in 0..4 {
                let mut bytes = (buf.len() * 8) as u32;
                let mut count = 0u32;
                let ptr = if buf.is_empty() {
                    std::ptr::null_mut()
                } else {
                    buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()
                };
                match PdhGetFormattedCounterArrayW(self.0, FORMAT, &mut bytes, &mut count, ptr) {
                    0 if !ptr.is_null() => {
                        for item in std::slice::from_raw_parts(ptr, count as usize) {
                            if item.FmtValue.CStatus <= 1 {
                                f(&from_pwstr(item.szName), item.FmtValue.Anonymous.doubleValue);
                            }
                        }
                        return;
                    }
                    MORE_DATA => buf.resize(bytes as usize / 8 + 512, 0),
                    _ => return,
                }
            }
        }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}
