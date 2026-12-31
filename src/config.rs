//! Settings (config.json) and user data (data.json), stored under %APPDATA%\HilalNotch.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::PathBuf;

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("Emma");
    if !d.exists() {
        // The first builds were called Hilal Notch; copy what the user had.
        let old = base.join("HilalNotch");
        let _ = std::fs::create_dir_all(d.join("clips"));
        for name in ["config.json", "data.json"] {
            let _ = std::fs::copy(old.join(name), d.join(name));
        }
        if let Ok(files) = std::fs::read_dir(old.join("clips")) {
            for f in files.flatten() {
                let _ = std::fs::copy(f.path(), d.join("clips").join(f.file_name()));
            }
        }
    }
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Points saved clipboard pictures at the new folder.
pub fn move_old_paths(items: &mut [Item]) {
    let new = dir().join("clips");
    let Some(old) = dir().parent().map(|p| p.join("HilalNotch").join("clips")) else { return };
    for item in items {
        if let Item::File(p) = item {
            if let Ok(rest) = p.strip_prefix(&old) {
                *p = new.join(rest);
            }
        }
    }
}

pub fn load<T: DeserializeOwned + Default>(name: &str) -> T {
    let path = dir().join(name);
    let Ok(text) = std::fs::read_to_string(&path) else { return T::default() };
    serde_json::from_str(&text).unwrap_or_else(|_| {
        // Keep the unreadable file so nothing the user wrote is lost.
        let _ = std::fs::copy(&path, path.with_extension("bad.json"));
        T::default()
    })
}

pub fn save<T: Serialize>(name: &str, value: &T) {
    if let Ok(text) = serde_json::to_string_pretty(value) {
        let tmp = dir().join(format!("{name}.tmp"));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, dir().join(name));
        }
    }
}

macro_rules! section {
    ($name:ident { $($field:ident : $ty:ty = $def:expr),* $(,)? }) => {
        #[derive(Serialize, Deserialize, Clone, PartialEq)]
        #[serde(default)]
        pub struct $name { $(pub $field: $ty),* }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $def),* } }
        }
    };
}

section!(Appearance {
    style: String = "classic".into(),
    theme: String = "night".into(),
    tint: String = "#2b3350".into(),
    tint_strength: u32 = 45,
    accent: String = "#8ab4ff".into(),
    background: String = "#000000".into(),
    small_width: u32 = 200,
    small_height: u32 = 32,
    big_width: u32 = 520,
    big_height: u32 = 290,
    radius: u32 = 28,
    animation_ms: u32 = 380,
    bounce: bool = false,
    eyes: bool = true,
    eyes_after_s: u32 = 6,
    under_window: String = "line".into(),
});

section!(Behaviour {
    open_on_hover: bool = true,
    hover_delay_ms: u32 = 120,
    close_delay_ms: u32 = 500,
    show_clock: bool = true,
    show_date: bool = true,
    clock_24h: bool = false,
    hide_in_fullscreen: bool = true,
    start_with_windows: bool = false,
    system_overlays: bool = true,
});

section!(Hotkeys {
    ask: String = "ctrl+alt+space".into(),
    notes: String = "ctrl+alt+n".into(),
    ocr: String = "ctrl+alt+t".into(),
    selected: String = "ctrl+alt+s".into(),
    shelf: String = "ctrl+alt+h".into(),
});

section!(Prayer {
    city: String = "Cairo".into(),
    custom_lat: String = String::new(),
    custom_lon: String = String::new(),
    fajr_offset: i32 = 0,
    sunrise_offset: i32 = 0,
    dhuhr_offset: i32 = 0,
    asr_offset: i32 = 0,
    maghrib_offset: i32 = 0,
    isha_offset: i32 = 0,
    hanafi_asr: bool = false,
    notify: bool = true,
    remind_before_min: u32 = 10,
    adhan_file: String = String::new(),
    pause_media: bool = true,
});

section!(Ai {
    provider: String = "ollama".into(),
    ollama_url: String = "http://127.0.0.1:11434".into(),
    ollama_model: String = "gemma2:2b".into(),
    gemini_model: String = "gemini-flash-latest".into(),
    anthropic_model: String = "claude-haiku-5-5".into(),
    openai_url: String = "https://openrouter.ai/api/v1".into(),
    openai_model: String = String::new(),
    // API keys, encrypted with Windows DPAPI.
    gemini_key: String = String::new(),
    anthropic_key: String = String::new(),
    openai_key: String = String::new(),
    instructions: String = "You are a concise assistant inside a small desktop notch. Answer briefly, in the language of the question, in plain text.".into(),
    translate_to: String = "Arabic".into(),
});

section!(Shelf {
    keep_after_restart: bool = true,
    clear_after_paste: bool = false,
    text_separator: String = "\\n".into(),
});

section!(Clipboard {
    enabled: bool = true,
    limit: u32 = 100,
    keep_after_restart: bool = true,
});

section!(Focus {
    focus_min: u32 = 25,
    short_break_min: u32 = 5,
    long_break_min: u32 = 15,
    rounds: u32 = 4,
    water_goal_ml: u32 = 2000,
    water_cup_ml: u32 = 250,
    water_remind_min: u32 = 60,
});

section!(Widgets {
    first: String = "Next prayer".into(),
    second: String = "Weather".into(),
    third: String = "Battery".into(),
    countdown_name: String = "New Year".into(),
    countdown_date: String = "2027-01-01".into(),
    world_name: String = "Riyadh".into(),
    world_utc_offset: i32 = 3,
});

section!(Online {
    weather: bool = true,
    lyrics: bool = true,
    calendar_ical_url: String = String::new(),
});

pub const PAGES: &[(&str, &str, &str)] = &[
    ("home", "Home", "\u{E80F}"),
    ("prayer", "Prayer", "\u{E708}"),
    ("shelf", "Shelf", "\u{E7B8}"),
    ("ai", "Ask AI", "\u{E8BD}"),
    ("music", "Music", "\u{E8D6}"),
    ("tasks", "To-do", "\u{E73A}"),
    ("calendar", "Calendar", "\u{E787}"),
    ("notes", "Notes", "\u{E70B}"),
    ("clipboard", "Clipboard", "\u{E77F}"),
    ("focus", "Focus", "\u{E916}"),
    ("water", "Water", "\u{EB42}"),
    ("today", "Today", "\u{EA8F}"),
];

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Page {
    pub id: String,
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Config {
    pub appearance: Appearance,
    pub behaviour: Behaviour,
    pub hotkeys: Hotkeys,
    pub prayer: Prayer,
    pub ai: Ai,
    pub shelf: Shelf,
    pub clipboard: Clipboard,
    pub focus: Focus,
    pub widgets: Widgets,
    pub online: Online,
    pub pages: Vec<Page>,
    pub version: u32,
}

impl Config {
    pub fn load() -> Self {
        let mut c: Config = load("config.json");
        // The first design was much bigger; take the new sizes and colors once.
        if c.version < 2 {
            c.appearance = Appearance::default();
            c.version = 2;
        }
        if c.version < 3 {
            if c.appearance.style == "glass" {
                c.appearance.style = "classic".into();
                c.appearance.theme = "blur".into();
            }
            if c.appearance.animation_ms == 300 {
                c.appearance.animation_ms = 380;
            }
            c.version = 3;
        }
        c.pages.retain(|p| PAGES.iter().any(|(id, ..)| *id == p.id));
        for (id, ..) in PAGES {
            if !c.pages.iter().any(|p| p.id == *id) {
                c.pages.push(Page { id: id.to_string(), enabled: true });
            }
        }
        c
    }

    pub fn save(&self) {
        save("config.json", self);
    }

    pub fn get(&self, pointer: &str) -> String {
        let v = serde_json::to_value(self).unwrap_or_default();
        match v.pointer(pointer) {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => String::new(),
        }
    }

    /// Sets one value by JSON pointer, keeping its type. Returns false if the text does not fit.
    pub fn set(&mut self, pointer: &str, text: &str) -> bool {
        use serde_json::Value;
        let Ok(mut v) = serde_json::to_value(&*self) else { return false };
        let Some(slot) = v.pointer_mut(pointer) else { return false };
        *slot = match slot {
            Value::Bool(_) => Value::Bool(text == "true"),
            Value::Number(_) => match text.trim().parse::<i64>() {
                Ok(n) => n.into(),
                Err(_) => return false,
            },
            _ => Value::String(text.to_string()),
        };
        match serde_json::from_value(v) {
            Ok(c) => {
                *self = c;
                true
            }
            Err(_) => false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Task {
    pub title: String,
    pub done: bool,
    pub due: Option<chrono::NaiveDateTime>,
    pub reminded: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub enum Item {
    Text(String),
    File(PathBuf),
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Turn {
    /// "user", "assistant" or "error" (shown, never sent to the model).
    pub role: String,
    pub shown: String,
    pub sent: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Data {
    pub chat: Vec<Turn>,
    pub tasks: Vec<Task>,
    pub notes: Vec<String>,
    pub shelf: Vec<Item>,
    pub clips: Vec<Item>,
    pub day: Option<chrono::NaiveDate>,
    pub water_ml: u32,
    pub focus_min_today: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_keeps_types() {
        let mut c = Config::default();
        assert!(c.set("/behaviour/clock_24h", "true"));
        assert!(c.behaviour.clock_24h);
        assert!(c.set("/appearance/radius", "10"));
        assert_eq!(c.appearance.radius, 10);
        assert!(!c.set("/appearance/radius", "abc"));
        assert!(!c.set("/appearance/radius", "-4"));
        assert_eq!(c.get("/prayer/city"), "Cairo");
    }
}
