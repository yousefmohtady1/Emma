//! Rows of the settings window. Each row's key is a JSON pointer into `Config`.

use crate::config::{Config, PAGES};
use crate::Field;
use slint::{ModelRc, SharedString, VecModel};

pub const SECTIONS: &[&str] = &["General", "Appearance", "Pages", "Hotkeys", "Prayer", "AI", "Shelf & Clipboard", "Focus & Water", "Widgets", "Online"];

pub const SECTION_ICONS: &[&str] = &["\u{E713}", "\u{E790}", "\u{E8A9}", "\u{E765}", "\u{E708}", "\u{E8BD}", "\u{E7B8}", "\u{E916}", "\u{ECA5}", "\u{E774}"];

pub const THEMES: &[&str] = &["night", "light", "system", "blur", "liquid glass"];

pub const WIDGETS: &[&str] = &["Next prayer", "Weather", "World clock", "Moon", "Focus today", "Battery", "Countdown", "Week", "Water"];

fn row(kind: &str, key: &str, label: &str, value: String) -> Field {
    Field { kind: kind.into(), key: key.into(), label: label.into(), value: value.into(), ..Default::default() }
}

/// A slider between `min` and `max`.
fn number(cfg: &Config, key: &str, label: &str, min: i32, max: i32) -> Field {
    Field { min, max, ..row("number", key, label, cfg.get(key)) }
}

/// Ready-made swatches plus a box for any #rrggbb.
fn colors(cfg: &Config, key: &str, label: &str, swatches: &[&str]) -> Field {
    let options: Vec<SharedString> = swatches.iter().map(|s| (*s).into()).collect();
    let shades: Vec<slint::Color> = swatches
        .iter()
        .map(|s| {
            let v = u32::from_str_radix(&s[1..], 16).unwrap_or(0);
            slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
        })
        .collect();
    Field { options: ModelRc::new(VecModel::from(options)), shades: ModelRc::new(VecModel::from(shades)), ..row("color", key, label, cfg.get(key)) }
}

fn choice(cfg: &Config, key: &str, label: &str, options: Vec<String>) -> Field {
    let value = cfg.get(key);
    let mut options = options;
    let index = options.iter().position(|o| *o == value).unwrap_or_else(|| {
        options.insert(0, value.clone());
        0
    });
    let options: Vec<SharedString> = options.into_iter().map(Into::into).collect();
    Field { options: ModelRc::new(VecModel::from(options)), index: index as i32, ..row("choice", key, label, value) }
}

fn list(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

pub fn fields(cfg: &Config, section: usize, models: &[String]) -> Vec<Field> {
    let text = |key: &str, label: &str| row("text", key, label, cfg.get(key));
    let bool = |key: &str, label: &str| row("bool", key, label, cfg.get(key));
    let header = |label: &str| row("header", "", label, String::new());
    let button = |key: &str, label: &str| row("button", key, label, String::new());
    let secret = |name: &str, label: &str, stored: &str| {
        let label = if stored.is_empty() { label.to_string() } else { format!("{label} (saved, type to replace)") };
        row("secret", &format!("key:{name}"), &label, String::new())
    };

    match section {
        0 => vec![
            bool("/behaviour/start_with_windows", "Start with Windows"),
            bool("/behaviour/open_on_hover", "Open on hover (otherwise click)"),
            text("/behaviour/hover_delay_ms", "Open delay (ms)"),
            text("/behaviour/close_delay_ms", "Close delay (ms)"),
            bool("/behaviour/hide_in_fullscreen", "Hide over fullscreen apps"),
            bool("/behaviour/show_clock", "Show clock"),
            bool("/behaviour/show_date", "Show date"),
            bool("/behaviour/clock_24h", "24-hour clock"),
            bool("/behaviour/system_overlays", "Show volume, Caps Lock and language"),
            button("open-data", "Open data folder"),
        ],
        1 => vec![
            header("Style"),
            choice(cfg, "/appearance/theme", "Theme", list(THEMES)),
            colors(cfg, "/appearance/tint", "Glass tint", &["#2b3350", "#000000", "#ffffff", "#3b5bdb", "#7048e8", "#c2255c", "#e8590c", "#0ca678"]),
            number(cfg, "/appearance/tint_strength", "Tint strength", 0, 90),
            colors(cfg, "/appearance/accent", "Accent color", &["#8ab4ff", "#34d399", "#f472b6", "#fbbf24", "#a78bfa", "#f87171", "#22d3ee", "#ffffff"]),
            colors(cfg, "/appearance/background", "Night color", &["#000000", "#0b0d14", "#111318", "#14101c"]),
            header("Shape and size"),
            choice(cfg, "/appearance/style", "Shape", list(&["classic", "floating"])),
            number(cfg, "/appearance/radius", "Corner radius", 0, 40),
            number(cfg, "/appearance/small_width", "Resting width", 120, 420),
            number(cfg, "/appearance/small_height", "Resting height", 20, 60),
            number(cfg, "/appearance/big_width", "Open width", 440, 640),
            number(cfg, "/appearance/big_height", "Open height for lists", 220, 420),
            header("Behaviour"),
            choice(cfg, "/appearance/under_window", "Over other apps", list(&["line", "hide", "stay"])),
            bool("/appearance/eyes", "Eyes when resting"),
            number(cfg, "/appearance/eyes_after_s", "Eyes after (seconds)", 1, 60),
            number(cfg, "/appearance/animation_ms", "Animation time (ms)", 0, 800),
            bool("/appearance/bounce", "Springy animation"),
        ],
        2 => {
            let mut v = vec![header("Turn pages on or off and change their order.")];
            for (i, p) in cfg.pages.iter().enumerate() {
                let name = PAGES.iter().find(|x| x.0 == p.id).map_or("", |x| x.1);
                v.push(bool(&format!("/pages/{i}/enabled"), name));
                if i > 0 {
                    v.push(button(&format!("up:{i}"), &format!("Move {name} up")));
                }
            }
            v
        }
        3 => vec![
            header("Write them like ctrl+alt+space. A shortcut another program owns will not work."),
            text("/hotkeys/ask", "Ask AI"),
            text("/hotkeys/notes", "New note"),
            text("/hotkeys/ocr", "Copy text from screen"),
            text("/hotkeys/selected", "Use selected text"),
            text("/hotkeys/shelf", "Open shelf"),
        ],
        4 => vec![
            choice(cfg, "/prayer/city", "City", crate::prayer::CITIES.iter().map(|c| c.0.to_string()).collect()),
            text("/prayer/custom_lat", "Latitude (optional)"),
            text("/prayer/custom_lon", "Longitude (optional)"),
            bool("/prayer/hanafi_asr", "Hanafi Asr"),
            bool("/prayer/notify", "Prayer notifications"),
            text("/prayer/remind_before_min", "Remind before (minutes, 0 = off)"),
            text("/prayer/adhan_file", "Adhan sound file (mp3, wav, m4a or mp4)"),
            button("browse-adhan", "Browse for sound file"),
            button("test-sound", "Play sound"),
            button("stop-sound", "Stop sound"),
            bool("/prayer/pause_media", "Pause media at prayer time"),
            header("Corrections in minutes"),
            text("/prayer/fajr_offset", "Fajr"),
            text("/prayer/sunrise_offset", "Sunrise"),
            text("/prayer/dhuhr_offset", "Dhuhr"),
            text("/prayer/asr_offset", "Asr"),
            text("/prayer/maghrib_offset", "Maghrib"),
            text("/prayer/isha_offset", "Isha"),
        ],
        5 => {
            let mut v = vec![choice(cfg, "/ai/provider", "Provider", list(&["ollama", "gemini", "anthropic", "openai"]))];
            match cfg.ai.provider.as_str() {
                "gemini" => {
                    v.push(secret("gemini", "Gemini API key", &cfg.ai.gemini_key));
                    v.push(text("/ai/gemini_model", "Model"));
                }
                "anthropic" => {
                    v.push(secret("anthropic", "Anthropic API key", &cfg.ai.anthropic_key));
                    v.push(text("/ai/anthropic_model", "Model"));
                }
                "openai" => {
                    v.push(header("Any OpenAI-compatible service: OpenRouter, OpenAI, LM Studio and others."));
                    v.push(text("/ai/openai_url", "Base URL"));
                    v.push(secret("openai", "API key", &cfg.ai.openai_key));
                    v.push(text("/ai/openai_model", "Model"));
                }
                _ => {
                    v.push(text("/ai/ollama_url", "Ollama address"));
                    v.push(choice(cfg, "/ai/ollama_model", "Local model", models.to_vec()));
                    v.push(button("refresh-models", "Refresh models"));
                }
            }
            v.push(text("/ai/instructions", "Instructions"));
            v.push(text("/ai/translate_to", "Translate to"));
            v
        }
        6 => vec![
            bool("/shelf/keep_after_restart", "Keep shelf after restart"),
            bool("/shelf/clear_after_paste", "Clear shelf after Paste all"),
            text("/shelf/text_separator", "Between texts (\\n = new line)"),
            bool("/clipboard/enabled", "Record clipboard history"),
            text("/clipboard/limit", "Items to keep"),
            bool("/clipboard/keep_after_restart", "Keep history after restart"),
        ],
        7 => vec![
            text("/focus/focus_min", "Focus minutes"),
            text("/focus/short_break_min", "Short break minutes"),
            text("/focus/long_break_min", "Long break minutes"),
            text("/focus/rounds", "Rounds before long break"),
            text("/focus/water_goal_ml", "Water goal (ml)"),
            text("/focus/water_cup_ml", "Cup size (ml)"),
            text("/focus/water_remind_min", "Water reminder (minutes, 0 = off)"),
        ],
        8 => vec![
            choice(cfg, "/widgets/first", "First widget", list(WIDGETS)),
            choice(cfg, "/widgets/second", "Second widget", list(WIDGETS)),
            choice(cfg, "/widgets/third", "Third widget", list(WIDGETS)),
            text("/widgets/countdown_name", "Countdown name"),
            text("/widgets/countdown_date", "Countdown date (YYYY-MM-DD)"),
            text("/widgets/world_name", "World clock city"),
            text("/widgets/world_utc_offset", "World clock UTC offset (hours)"),
        ],
        _ => vec![
            bool("/online/weather", "Weather (Open-Meteo)"),
            bool("/online/lyrics", "Synced lyrics (LRCLIB)"),
            header("Google Calendar: Settings > your calendar > Secret address in iCal format."),
            text("/online/calendar_ical_url", "Secret iCal link"),
            button("refresh-online", "Refresh now"),
        ],
    }
}
