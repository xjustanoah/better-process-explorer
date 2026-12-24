//! Deutsch und Englisch. Beide Fassungen stehen direkt nebeneinander im Code:
//! `tr("Beenden", "End")` oder `trf!("{n} Prozesse", "{n} processes")`.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn english() -> bool {
    ENGLISH.load(Relaxed)
}

pub fn set_english(on: bool) {
    ENGLISH.store(on, Relaxed);
}

/// Voreinstellung: Deutsch auf deutschem Windows, sonst Englisch.
pub fn system_is_english() -> bool {
    const LANG_GERMAN: u16 = 0x07;
    unsafe { crate::win::GetUserDefaultUILanguage() & 0x3FF != LANG_GERMAN }
}

pub fn tr(de: &'static str, en: &'static str) -> &'static str {
    if english() { en } else { de }
}

/// Text, der erst beim Anzeigen übersetzt wird.
#[derive(Clone, Copy)]
pub struct Text(pub &'static str, pub &'static str);

impl Text {
    pub fn get(self) -> &'static str {
        tr(self.0, self.1)
    }
}

/// Wie `format!`, mit einer Vorlage je Sprache.
#[macro_export]
macro_rules! trf {
    ($de:tt, $en:tt $(, $arg:expr)* $(,)?) => {
        if $crate::lang::english() { format!($en $(, $arg)*) } else { format!($de $(, $arg)*) }
    };
}
