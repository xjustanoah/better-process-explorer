//! Einstellungen als einfache Textdatei unter %LOCALAPPDATA%\BetterProcessExplorer.

use std::path::PathBuf;

pub struct Settings {
    /// Messabstand in Millisekunden.
    pub interval: u64,
    /// Deckkraft des Hintergrunds, 0.2 bis 1.
    pub tint: f32,
    pub show_hidden: bool,
    pub english: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { interval: 1000, tint: 0.66, show_hidden: true, english: crate::lang::system_is_english() }
    }
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("BetterProcessExplorer").join("settings.txt"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        let text = file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "interval" => s.interval = value.parse().unwrap_or(s.interval).clamp(250, 60_000),
                "tint" => s.tint = value.parse().unwrap_or(s.tint).clamp(0.2, 1.0),
                "show_hidden" => s.show_hidden = value == "true",
                "language" => s.english = value == "en",
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(f) = file() else { return };
        let text = format!(
            "interval={}\ntint={}\nshow_hidden={}\nlanguage={}\n",
            self.interval,
            self.tint,
            self.show_hidden,
            if self.english { "en" } else { "de" }
        );
        let _ = f.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(f, text);
    }
}
