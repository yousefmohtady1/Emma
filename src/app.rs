//! App state and behaviour. Everything here runs on the UI thread.

use crate::config::{self, Config, Data, Item, PAGES};
use crate::system::{self, MediaCmd, Notice, Track};
use crate::{ai, backdrop, clipboard, dnd, online, prayer, settings, win};
use crate::{Act, Bubble, Card, Day, Lyrics, Notch, Row, Settings, Slot, Tab, Theme};
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, Timelike};
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder};
use windows::Win32::Foundation::HWND;

const WINDOW_W: f32 = 660.0;
const SLIM: (f32, f32) = (110.0, 5.0);
const TICK: Duration = Duration::from_millis(50);

pub enum Msg {
    Ai(u64, String),
    AiDone(u64, Result<(), String>),
    TaskParsed(String, String),
    Currency(u64, Result<String, String>),
    Dropped(Vec<Item>),
    DragOver,
    Media(Option<Track>),
    Lyrics(String, Vec<(f64, String)>),
    Weather(String, String),
    Calendar(Result<Vec<online::Event>, String>),
    Ocr(Result<String, String>),
    Notices(Result<Vec<Notice>, String>),
    Models(Vec<String>),
    SoundPicked(String),
}

#[derive(Default)]
struct Pomodoro {
    running: bool,
    /// 0 focus, 1 short break, 2 long break.
    phase: u8,
    left: u32,
    round: u32,
}

pub type Shared = Rc<RefCell<App>>;

pub struct App {
    me: std::rc::Weak<RefCell<App>>,
    ui: Notch,
    lyrics_ui: Lyrics,
    settings_ui: Option<Settings>,
    section: usize,
    cfg: Config,
    data: Data,
    dirty: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    hwnd: Option<HWND>,
    hotkeys: Option<GlobalHotKeyManager>,
    registered: Vec<(HotKey, &'static str)>,
    _tray: Option<TrayIcon>,

    tick: u64,
    open: bool,
    pinned: bool,
    hover_since: Option<Instant>,
    leave_since: Option<Instant>,
    shrink_at: Option<Instant>,
    previous_focus: Option<HWND>,
    focusable: bool,
    /// The user asked for the notch (hotkey or click), so it may take the keyboard.
    wants_keys: bool,
    was_mouse_down: bool,
    hidden: bool,
    slim: bool,
    eyes: bool,
    rest_since: Instant,
    /// Icon and end time of the volume or brightness bar.
    osd: Option<Instant>,
    last_brightness: Option<u32>,
    repaint: i32,
    repaint_for: u8,
    system_light: bool,
    /// Hash of the glass picture on screen, to skip identical ones.
    backdrop_hash: u64,
    backdrop_light: bool,
    settings_hash: u64,
    /// Last seen position of the settings window, to redraw its glass after a move.
    settings_at: (i32, i32),

    clip_seq: u32,
    awaiting_ocr: Option<Instant>,

    /// Which chat turn the running request writes into.
    generation: u64,
    busy: bool,
    /// Text taken from another app or a note, waiting for an action.
    subject: Option<String>,
    subject_from_app: bool,
    models: Vec<String>,

    editing: Option<usize>,
    month: i32,

    media_tx: Sender<MediaCmd>,
    track: Option<Track>,
    lines: Vec<(f64, String)>,
    lines_for: String,
    floating: bool,

    weather: Option<(String, String)>,
    events: Vec<online::Event>,
    calendar_error: String,
    notices: Vec<Notice>,
    notice_error: String,
    last_notice: u32,

    pomodoro: Pomodoro,
    volume: system::Volume,
    last_volume: Option<(u32, bool)>,
    last_caps: bool,
    last_language: &'static str,
    flash: Option<(String, Instant)>,
    fired: Vec<(NaiveDate, usize, bool)>,
    last_water: Instant,
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn color(hex: &str, fallback: u32) -> slint::Color {
    let v = u32::from_str_radix(hex.trim().trim_start_matches('#'), 16).ok().filter(|_| hex.trim().len() == 7).unwrap_or(fallback);
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn fingerprint(pixels: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    pixels.hash(&mut hasher);
    hasher.finish()
}

fn image_from(img: image::DynamicImage, max: u32) -> slint::Image {
    let img = img.thumbnail(max, max).to_rgba8();
    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(img.as_raw(), img.width(), img.height());
    slint::Image::from_rgba8(buf)
}

fn row(id: usize, icon: &str, title: impl Into<String>, sub: impl Into<String>, on: bool) -> Row {
    Row { id: id as i32, icon: icon.into(), title: title.into().into(), sub: sub.into().into(), on, ..Default::default() }
}

fn item_row(id: usize, item: &Item) -> Row {
    match item {
        Item::Text(t) => {
            let line: String = t.trim().lines().next().unwrap_or("").chars().take(90).collect();
            row(id, "\u{E8A5}", line, format!("{} characters", t.chars().count()), false)
        }
        Item::File(p) => {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
            let folder = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
            let mut r = row(id, if p.is_dir() { "\u{E8B7}" } else { "\u{E7C3}" }, name, folder, false);
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            let small = std::fs::metadata(p).map(|m| m.len() < 12_000_000).unwrap_or(false);
            if small && ["png", "jpg", "jpeg"].contains(&ext.as_str()) {
                if let Ok(img) = image::open(p) {
                    r.thumb = image_from(img, 80);
                    r.has_thumb = true;
                }
            }
            r
        }
    }
}

fn acts(list: &[(&str, &str)]) -> Vec<Act> {
    list.iter().map(|(cmd, label)| Act { cmd: (*cmd).into(), label: (*label).into() }).collect()
}

fn tray() -> Option<TrayIcon> {
    let logo = image::load_from_memory(include_bytes!("../assets/emma.png")).ok()?.to_rgba8();
    let (w, h) = logo.dimensions();
    let menu = Menu::new();
    menu.append(&MenuItem::with_id("settings", "Settings", true, None)).ok()?;
    menu.append(&MenuItem::with_id("open", "Open Emma", true, None)).ok()?;
    menu.append(&MenuItem::with_id("quit", "Quit", true, None)).ok()?;
    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Emma")
        .with_icon(tray_icon::Icon::from_rgba(logo.into_raw(), w, h).ok()?)
        .build()
        .ok()
}

pub fn start() -> Result<Shared, Box<dyn std::error::Error>> {
    let ui = Notch::new()?;
    let lyrics_ui = Lyrics::new()?;
    let cfg = Config::load();
    let mut data: Data = config::load("data.json");
    config::move_old_paths(&mut data.shelf);
    config::move_old_paths(&mut data.clips);
    if !cfg.shelf.keep_after_restart {
        data.shelf.clear();
    }
    if !cfg.clipboard.keep_after_restart {
        data.clips.clear();
    }
    let (tx, rx) = channel();
    let media_tx = system::spawn_media(tx.clone());
    system::spawn_notices(tx.clone());

    let app = Rc::new(RefCell::new(App {
        me: Default::default(),
        ui: ui.clone_strong(),
        lyrics_ui: lyrics_ui.clone_strong(),
        settings_ui: None,
        section: 0,
        cfg,
        data,
        dirty: false,
        tx,
        rx,
        hwnd: None,
        hotkeys: GlobalHotKeyManager::new().ok(),
        registered: Vec::new(),
        _tray: tray(),
        tick: 0,
        open: false,
        pinned: false,
        hover_since: None,
        leave_since: None,
        shrink_at: None,
        previous_focus: None,
        focusable: false,
        wants_keys: false,
        was_mouse_down: false,
        hidden: false,
        slim: false,
        eyes: false,
        rest_since: Instant::now(),
        osd: None,
        last_brightness: win::brightness(),
        repaint: 0,
        repaint_for: 0,
        system_light: win::light_theme(),
        backdrop_hash: 0,
        backdrop_light: false,
        settings_hash: 0,
        settings_at: (0, 0),
        clip_seq: clipboard::sequence(),
        awaiting_ocr: None,
        generation: 0,
        busy: false,
        subject: None,
        subject_from_app: false,
        models: Vec::new(),
        editing: None,
        month: 0,
        media_tx,
        track: None,
        lines: Vec::new(),
        lines_for: String::new(),
        floating: false,
        weather: None,
        events: Vec::new(),
        calendar_error: String::new(),
        notices: Vec::new(),
        notice_error: String::new(),
        last_notice: u32::MAX,
        pomodoro: Pomodoro::default(),
        volume: system::Volume::new(),
        last_volume: None,
        last_caps: system::caps_lock(),
        last_language: system::keyboard_language(),
        flash: None,
        fired: Vec::new(),
        last_water: Instant::now(),
    }));
    app.borrow_mut().me = Rc::downgrade(&app);

    let weak = Rc::downgrade(&app);
    ui.on_cmd(move |name, id| {
        if let Some(a) = weak.upgrade() {
            if let Ok(mut a) = a.try_borrow_mut() {
                a.command(&name, id);
            }
        }
    });
    let weak = Rc::downgrade(&app);
    ui.on_submit(move |text| {
        if let Some(a) = weak.upgrade() {
            if let Ok(mut a) = a.try_borrow_mut() {
                a.submit(text.trim());
            }
        }
    });
    let weak = Rc::downgrade(&app);
    lyrics_ui.on_drag(move || {
        let weak = weak.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            let Some(a) = weak.upgrade() else { return };
            let handle = a.try_borrow().ok().and_then(|a| win::hwnd(a.lyrics_ui.window()));
            if let Some(h) = handle {
                win::drag_window(h);
            }
        });
    });

    {
        let mut a = app.borrow_mut();
        a.register_hotkeys();
        a.apply_appearance();
        a.set_page("home");
        a.fetch_online();
        a.load_models();
    }
    ui.show()?;

    let timer = Box::leak(Box::new(slint::Timer::default()));
    let weak = Rc::downgrade(&app);
    timer.start(slint::TimerMode::Repeated, TICK, move || {
        if let Some(a) = weak.upgrade() {
            // Drag and drop runs its own loop, which can call back in while borrowed.
            if let Ok(mut a) = a.try_borrow_mut() {
                a.on_tick();
            }
        }
    });
    #[cfg(debug_assertions)]
    if let Some(folder) = std::env::var_os("EMMA_SNAPSHOT") {
        snapshots(&app, PathBuf::from(folder));
    }
    Ok(app)
}

/// Debug builds only: opens every page, saves a picture of the app's own windows, quits.
#[cfg(debug_assertions)]
fn snapshots(app: &Shared, folder: PathBuf) {
    fn shot(window: &slint::Window, path: PathBuf) {
        match window.take_snapshot() {
            Ok(b) => drop(image::save_buffer(path, b.as_bytes(), b.width(), b.height(), image::ColorType::Rgba8)),
            Err(e) => eprintln!("snapshot: {e}"),
        }
    }
    let pages: Vec<&str> = std::iter::once("closed").chain(PAGES.iter().map(|p| p.0)).collect();
    let count = pages.len() as u64;
    for (i, page) in pages.into_iter().enumerate() {
        let (a, out) = (Rc::downgrade(app), folder.join(format!("{page}.png")));
        later(2000 + 1400 * i as u64, move || {
            let Some(a) = a.upgrade() else { return };
            if page != "closed" {
                a.borrow_mut().open_notch(Some(page), true);
                later(1100, move || shot(a.borrow().ui.window(), out));
            } else {
                {
                    let mut a = a.borrow_mut();
                    a.cfg.appearance.under_window = "stay".into();
                    a.cfg.appearance.eyes_after_s = 0;
                    a.track = None;
                    a.flash = None;
                }
                later(350, move || shot(a.borrow().ui.window(), out));
            }
        });
    }
    for section in 0..settings::SECTIONS.len() {
        let (a, out) = (Rc::downgrade(app), folder.join(format!("settings-{section}.png")));
        later(2500 + 1400 * count + 900 * section as u64, move || {
            let Some(a) = a.upgrade() else { return };
            {
                let mut a = a.borrow_mut();
                a.section = section;
                a.show_settings();
            }
            later(700, move || {
                if let Some(s) = &a.borrow().settings_ui {
                    shot(s.window(), out);
                }
            });
        });
    }
    let end = 3500 + 1400 * count + 900 * settings::SECTIONS.len() as u64;
    // Two real messages to the configured model, to see the conversation.
    for (i, text) in ["اسمي أحمد. رد بجملة قصيرة", "What is my name? One short sentence."].into_iter().enumerate() {
        let a = Rc::downgrade(app);
        later(end + 25_000 * i as u64, move || {
            let Some(a) = a.upgrade() else { return };
            let mut a = a.borrow_mut();
            a.open_notch(Some("ai"), true);
            a.submit(text);
        });
    }
    let (a, out) = (Rc::downgrade(app), folder.join("chat.png"));
    later(end + 50_000, move || {
        if let Some(a) = a.upgrade() {
            shot(a.borrow().ui.window(), out);
        }
        drop(slint::quit_event_loop());
    });
}

impl App {
    pub fn save(&mut self) {
        self.keep_note();
        config::save("data.json", &self.data);
        self.cfg.save();
        self.dirty = false;
    }

    // ---------- window ----------

    fn gap(&self) -> f32 {
        if self.cfg.appearance.style == "floating" { 8.0 } else { 0.0 }
    }

    /// (resting, open) sizes. The open height follows the page.
    fn sizes(&self) -> ((f32, f32), (f32, f32)) {
        let a = &self.cfg.appearance;
        let lists = a.big_height.clamp(220, 420) as f32;
        let height = match self.ui.get_page().as_str() {
            "home" => if self.last_brightness.is_some() { 236.0 } else { 204.0 },
            "prayer" => 138.0,
            "music" => 190.0,
            "focus" => 190.0,
            "water" => 190.0,
            "calendar" => 244.0,
            _ => lists,
        };
        let small = if self.slim { SLIM } else { (a.small_width.clamp(120, 420) as f32, a.small_height.clamp(20, 60) as f32) };
        (small, (a.big_width.clamp(440, 640) as f32, height))
    }

    /// Rectangle of the notch on screen (x, y, w, h) in physical pixels.
    fn rect_of(&self, size: (f32, f32)) -> (i32, i32, i32, i32) {
        let s = self.ui.window().scale_factor();
        let (left, top, width) = win::monitor();
        let w = (size.0 * s) as i32;
        (left + (width - w) / 2, top, w, ((size.1 + self.gap()) * s) as i32)
    }

    fn rect(&self, open: bool) -> (i32, i32, i32, i32) {
        let s = self.ui.window().scale_factor();
        let (left, top, width) = win::monitor();
        let (small, big) = self.sizes();
        let (w, h) = if open { big } else { small };
        let w = (w * s) as i32;
        // A thin line is hard to hit, so it listens a little below itself.
        let extra = if !open && self.slim { 4.0 } else { 0.0 };
        (left + (width - w) / 2, top, w, ((h + self.gap() + extra) * s) as i32)
    }

    fn region(&mut self, open: bool) {
        let Some(hwnd) = self.hwnd else { return };
        self.repaint_for = 3;
        if self.hidden {
            win::set_region(hwnd, 0, 0, 0, 0);
            return;
        }
        let s = self.ui.window().scale_factor();
        let (small, big) = self.sizes();
        let (w, h) = if open { big } else { small };
        // Room for the springy overshoot while open.
        let margin = if open && self.cfg.appearance.bounce { 20.0 } else { 0.0 };
        let x = (WINDOW_W - w) / 2.0 - margin;
        let extra = if !open && self.slim { 4.0 } else { 0.0 };
        win::set_region(hwnd, (x * s).floor() as i32, 0, ((w + margin * 2.0) * s).ceil() as i32, ((h + self.gap() + margin + extra) * s).ceil() as i32);
    }

    fn init_window(&mut self) {
        let Some(hwnd) = win::hwnd(self.ui.window()) else { return };
        self.hwnd = Some(hwnd);
        win::make_overlay(hwnd);
        dnd::register(hwnd, self.tx.clone());
        self.reposition();
    }

    fn reposition(&mut self) {
        let Some(hwnd) = self.hwnd else { return };
        let s = self.ui.window().scale_factor();
        let (left, top, width) = win::monitor();
        win::place(hwnd, left + (width - (WINDOW_W * s) as i32) / 2, top);
        self.region(self.open);
    }

    fn open_notch(&mut self, page: Option<&str>, pinned: bool) {
        self.pinned = pinned;
        self.wants_keys |= pinned;
        self.leave_since = None;
        self.shrink_at = None;
        let page = page.map(str::to_string).unwrap_or_else(|| self.ui.get_page().to_string());
        if !self.open {
            self.open = true;
            win::smooth_timers(true);
            self.ui.set_page(page.as_str().into());
            self.ui.set_big_h(self.sizes().1 .1);
            // Picture what is behind before the notch grows over it.
            self.glass();
            self.region(true);
        }
        self.ui.set_expanded(true);
        self.set_page(&page);
    }

    fn close_notch(&mut self) {
        if !self.open {
            return;
        }
        self.keep_note();
        self.open = false;
        self.pinned = false;
        self.wants_keys = false;
        self.hover_since = None;
        self.ui.set_expanded(false);
        self.shrink_at = Some(Instant::now() + Duration::from_millis(self.cfg.appearance.animation_ms as u64 + 80));
        self.rest_since = Instant::now();
        self.focus(false);
    }

    /// Takes the keyboard for pages with a text field and hands it back afterwards.
    fn focus(&mut self, wanted: bool) {
        let Some(hwnd) = self.hwnd else { return };
        if wanted == self.focusable {
            return;
        }
        self.focusable = wanted;
        if wanted {
            let current = win::foreground();
            if current != hwnd {
                self.previous_focus = Some(current);
            }
            win::set_focusable(hwnd, true);
        } else {
            let had_focus = win::foreground() == hwnd;
            win::set_focusable(hwnd, false);
            if let (true, Some(p)) = (had_focus, self.previous_focus.take()) {
                win::give_focus(p);
            }
        }
    }

    // ---------- tick ----------

    fn on_tick(&mut self) {
        self.tick += 1;
        if self.hwnd.is_none() {
            self.init_window();
        }
        while let Ok(msg) = self.rx.try_recv() {
            self.on_msg(msg);
        }
        self.events_from_system();
        self.mouse();
        if self.repaint_for > 0 {
            self.repaint_for -= 1;
            self.repaint = (self.repaint + 1) % 1000;
            self.ui.set_repaint(self.repaint);
        }
        let moving = self.shrink_at.is_some();
        let due = if self.open { self.tick % 16 == 0 } else { self.tick % 40 == 0 };
        if due && !moving && !self.hidden && !self.slim {
            self.glass();
        }
        if self.tick % 4 == 0 {
            let at = self.settings_ui.as_ref().map_or((0, 0), |s| (s.window().position().x, s.window().position().y));
            if at != self.settings_at || self.tick % 20 == 0 {
                self.settings_at = at;
                self.settings_glass();
            }
        }
        if !self.open && self.tick % 2 == 0 {
            self.rest();
        }
        if self.tick % 4 == 0 {
            self.levels();
            self.lyrics_tick();
            self.overlays();
        }
        if self.tick % 8 == 0 {
            self.watch_clipboard();
        }
        if self.tick % 20 == 0 {
            self.every_second();
        }
        if self.tick % (20 * 60 * 30) == 0 {
            self.fetch_online();
        }
        if self.dirty && self.tick % 40 == 0 {
            config::save("data.json", &self.data);
            self.dirty = false;
        }
    }

    fn mouse(&mut self) {
        if self.hidden || self.hwnd.is_none() || cfg!(debug_assertions) && std::env::var_os("EMMA_SNAPSHOT").is_some() {
            return;
        }
        let (px, py) = win::cursor();
        let inside = |r: (i32, i32, i32, i32)| px >= r.0 && px < r.0 + r.2 && py >= r.1 && py < r.1 + r.3;
        let down = win::mouse_down();
        let clicked = down && !self.was_mouse_down;
        self.was_mouse_down = down;
        let now = Instant::now();

        if let Some(at) = self.shrink_at {
            if now >= at {
                self.shrink_at = None;
                win::smooth_timers(false);
                self.region(self.open);
            }
        }

        if !self.open {
            if inside(self.rect(false)) {
                if clicked {
                    self.open_notch(None, false);
                } else if self.cfg.behaviour.open_on_hover && !down {
                    let since = *self.hover_since.get_or_insert(now);
                    if now - since >= Duration::from_millis(self.cfg.behaviour.hover_delay_ms as u64) {
                        self.open_notch(None, false);
                    }
                }
            } else {
                self.hover_since = None;
            }
            return;
        }

        if inside(self.rect(true)) {
            self.leave_since = None;
            self.pinned = false;
            if clicked {
                self.wants_keys = true;
                self.take_keys();
            }
            return;
        }
        let typing = self.focusable && (!self.ui.get_input().is_empty() || self.editing.is_some() || self.busy);
        if clicked {
            self.close_notch();
        } else if !self.pinned && !typing && !down {
            let since = *self.leave_since.get_or_insert(now);
            if now - since >= Duration::from_millis(self.cfg.behaviour.close_delay_ms as u64) {
                self.close_notch();
            }
        }
    }

    /// Resting behaviour: shrink to a line over other apps, and look around when idle.
    fn rest(&mut self) {
        let mode = self.cfg.appearance.under_window.clone();
        let busy_pill = self.flash.is_some() || self.osd.is_some();
        let full = self.rect_of((self.cfg.appearance.small_width.clamp(120, 420) as f32, self.cfg.appearance.small_height.clamp(20, 60) as f32));
        let under = mode != "stay" && !busy_pill && win::window_under(full);
        let slim = under && mode == "line";
        if slim != self.slim {
            self.slim = slim;
            if slim {
                // Shrink the clickable area only after the animation.
                self.shrink_at = Some(Instant::now() + Duration::from_millis(self.cfg.appearance.animation_ms as u64 + 80));
                win::smooth_timers(true);
            } else {
                self.region(false);
            }
            self.ui.set_slim(slim);
        }
        let hide = under && mode == "hide";
        if hide != self.hidden && !(self.cfg.behaviour.hide_in_fullscreen && win::fullscreen_app()) {
            self.hidden = hide;
            self.ui.set_visible_notch(!hide);
            self.region(false);
        }

        let idle = self.rest_since.elapsed() >= Duration::from_secs(self.cfg.appearance.eyes_after_s as u64);
        let playing = self.track.as_ref().is_some_and(|t| t.playing);
        let eyes = self.cfg.appearance.eyes && idle && !busy_pill && !playing && !self.pomodoro.running && !slim;
        if eyes != self.eyes {
            self.eyes = eyes;
            self.ui.set_eyes(eyes);
        }
        if eyes {
            let (px, py) = win::cursor();
            let (left, top, width) = win::monitor();
            let half = (width / 2).max(1) as f32;
            let x = (((px - left) as f32 - half) / half).clamp(-1.0, 1.0);
            let y = ((py - top) as f32 / half).clamp(0.0, 1.0);
            // Whole pixels, so a still mouse costs nothing to draw.
            self.ui.set_eye_x((x * 8.0).round());
            self.ui.set_eye_y((y * 4.0).round());
            self.ui.set_blink(self.tick % 90 < 3);
        }
    }

    fn theme(&self) -> &str {
        match self.cfg.appearance.theme.as_str() {
            "system" if self.system_light => "light",
            "system" => "night",
            "light" => "light",
            "blur" => "blur",
            "liquid glass" => "liquid glass",
            _ => "night",
        }
    }

    fn is_glass(&self) -> bool {
        matches!(self.theme(), "blur" | "liquid glass")
    }

    /// Text and surface colors for a light or a dark background.
    fn paint_theme(&self, light: bool) {
        self.paint(self.ui.global::<Theme>(), light);
    }

    fn paint(&self, t: Theme, light: bool) {
        let rgba = slint::Color::from_argb_u8;
        let ink = if light { 0u8 } else { 255 };
        let glass = self.is_glass();
        t.set_fg(if light { rgba(255, 20, 20, 24) } else { rgba(255, 245, 245, 247) });
        t.set_muted(if glass { rgba(205, ink, ink, ink) } else if light { rgba(255, 110, 110, 120) } else { rgba(255, 125, 125, 134) });
        t.set_surface(rgba(if glass { 34 } else if light { 14 } else { 16 }, ink, ink, ink));
        t.set_hover(rgba(if glass { 58 } else { 34 }, ink, ink, ink));
        t.set_track(rgba(if glass { 60 } else { 32 }, ink, ink, ink));
        let accent = color(&self.cfg.appearance.accent, 0x8ab4ff);
        let luma = accent.red() as u32 * 30 + accent.green() as u32 * 59 + accent.blue() as u32 * 11;
        t.set_on_accent(if luma > 12_000 { rgba(255, 0, 0, 0) } else { rgba(255, 255, 255, 255) });
    }

    /// The flat background of the current theme, also used when the screen cannot be pictured.
    fn fill(&self) -> slint::Color {
        match self.theme() {
            "light" => slint::Color::from_rgb_u8(245, 245, 247),
            "night" => color(&self.cfg.appearance.background, 0x000000),
            _ => color(&self.cfg.appearance.tint, 0x2b3350),
        }
    }

    /// Gives the settings window the same theme as the notch.
    fn style_settings(&mut self) {
        let Some(s) = self.settings_ui.as_ref().map(|s| s.clone_strong()) else { return };
        // Night is pure black in the notch; a whole window of it reads better slightly lifted.
        let fill = match self.theme() {
            "night" if self.cfg.appearance.background == "#000000" => slint::Color::from_rgb_u8(16, 16, 20),
            _ => self.fill(),
        };
        s.set_fill(fill);
        s.set_accent(color(&self.cfg.appearance.accent, 0x8ab4ff));
        self.settings_hash = 0;
        self.paint(s.global::<Theme>(), self.theme() == "light");
        self.settings_glass();
    }

    fn settings_glass(&mut self) {
        let Some(s) = self.settings_ui.as_ref().filter(|s| s.window().is_visible()).map(|s| s.clone_strong()) else { return };
        if !self.is_glass() {
            s.set_has_backdrop(false);
            return;
        }
        if s.window().is_minimized() {
            return;
        }
        let Some(hwnd) = win::hwnd(s.window()) else { return };
        let (at, size) = (s.window().position(), s.window().size());
        let (w, h) = (size.width as i32, size.height as i32);
        let Some(shot) = backdrop::capture(hwnd, at.x, at.y, w, h) else {
            s.set_has_backdrop(false);
            return;
        };
        let look = self.look(18.0 * s.window().scale_factor(), true, 0.6);
        let (pixels, light) = backdrop::render(shot, w as usize, h as usize, &look);
        let hash = fingerprint(&pixels);
        if hash != self.settings_hash {
            self.settings_hash = hash;
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&pixels, size.width, size.height);
            s.set_backdrop(slint::Image::from_rgba8(buffer));
        }
        s.set_has_backdrop(true);
        self.paint(s.global::<Theme>(), light > 150.0);
    }

    fn look(&self, radius: f32, round_top: bool, least_tint: f32) -> backdrop::Look {
        let a = &self.cfg.appearance;
        let tint = color(&a.tint, 0x2b3350);
        backdrop::Look {
            liquid: self.theme() == "liquid glass",
            tint: [tint.red(), tint.green(), tint.blue()],
            strength: (a.tint_strength.min(90) as f32 / 100.0).max(least_tint),
            radius,
            round_top,
        }
    }

    /// Refreshes the blur or liquid glass picture behind the notch.
    fn glass(&mut self) {
        if !self.is_glass() {
            if self.ui.get_has_backdrop() {
                self.ui.set_has_backdrop(false);
                self.backdrop_hash = 0;
            }
            return;
        }
        let Some(hwnd) = self.hwnd else { return };
        let s = self.ui.window().scale_factor();
        let (small, big) = self.sizes();
        let (w, h) = if self.open { big } else { small };
        let (w, h) = ((w * s).round() as i32, (h * s).round() as i32);
        let (left, top, width) = win::monitor();
        let Some(shot) = backdrop::capture(hwnd, left + (width - w) / 2, top + (self.gap() * s) as i32, w, h) else {
            self.ui.set_has_backdrop(false);
            return;
        };
        let look = self.look(self.cfg.appearance.radius.min(40) as f32 * s, self.gap() > 0.0, 0.0);
        let (pixels, light) = backdrop::render(shot, w as usize, h as usize, &look);
        let hash = fingerprint(&pixels);
        if hash != self.backdrop_hash {
            self.backdrop_hash = hash;
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&pixels, w as u32, h as u32);
            self.ui.set_backdrop(slint::Image::from_rgba8(buffer));
        }
        self.ui.set_has_backdrop(true);
        // A little hysteresis, so text does not flicker between black and white.
        let is_light = if self.backdrop_light { light > 135.0 } else { light > 155.0 };
        self.backdrop_light = is_light;
        self.paint_theme(is_light);
    }

    /// Shows the volume or brightness bar in the resting notch.
    fn show_level(&mut self, icon: &str, percent: u32) {
        self.osd = Some(Instant::now() + Duration::from_millis(1600));
        self.ui.set_osd(icon.into());
        self.ui.set_osd_value(percent.min(100) as f32 / 100.0);
    }

    fn levels(&mut self) {
        if self.osd.is_some_and(|until| until < Instant::now()) {
            self.osd = None;
            self.ui.set_osd("".into());
            self.rest_since = Instant::now();
        }
        let volume = self.volume.read();
        if volume != self.last_volume {
            if let (Some((v, muted)), Some(_)) = (volume, self.last_volume) {
                if self.cfg.behaviour.system_overlays {
                    self.show_level(if muted { "\u{E74F}" } else { "\u{E767}" }, if muted { 0 } else { v });
                }
            }
            self.last_volume = volume;
        }
        let brightness = win::brightness();
        if brightness != self.last_brightness {
            if let (Some(b), Some(_)) = (brightness, self.last_brightness) {
                if self.cfg.behaviour.system_overlays {
                    self.show_level("\u{E706}", b);
                }
            }
            self.last_brightness = brightness;
        }
        if let Some((v, muted)) = self.last_volume {
            self.ui.set_volume(if muted { 0.0 } else { v as f32 / 100.0 });
        }
        self.ui.set_has_brightness(self.last_brightness.is_some());
        self.ui.set_brightness(self.last_brightness.unwrap_or(0) as f32 / 100.0);
    }

    fn events_from_system(&mut self) {
        while let Ok(e) = GlobalHotKeyEvent::receiver().try_recv() {
            if e.state != HotKeyState::Pressed {
                continue;
            }
            let Some(name) = self.registered.iter().find(|(k, _)| k.id() == e.id).map(|(_, n)| *n) else { continue };
            self.hotkey(name);
        }
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            match e.id.0.as_str() {
                "settings" => self.show_settings(),
                "open" => self.open_notch(Some("home"), true),
                "quit" => {
                    self.save();
                    let _ = slint::quit_event_loop();
                }
                _ => {}
            }
        }
    }

    fn register_hotkeys(&mut self) {
        let Some(manager) = &self.hotkeys else { return };
        for (key, _) in self.registered.drain(..) {
            let _ = manager.unregister(key);
        }
        let h = &self.cfg.hotkeys;
        for (text, name) in [(&h.ask, "ask"), (&h.notes, "notes"), (&h.ocr, "ocr"), (&h.selected, "selected"), (&h.shelf, "shelf")] {
            if let Ok(key) = text.trim().parse::<HotKey>() {
                if manager.register(key).is_ok() {
                    self.registered.push((key, name));
                }
            }
        }
    }

    fn hotkey(&mut self, name: &str) {
        match name {
            "ask" if self.open && self.ui.get_page() == "ai" => self.close_notch(),
            "ask" => {
                self.subject = None;
                self.open_notch(Some("ai"), true);
            }
            "shelf" if self.open && self.ui.get_page() == "shelf" => self.close_notch(),
            "shelf" => self.open_notch(Some("shelf"), true),
            "notes" => {
                self.open_notch(Some("notes"), true);
                self.command("note-new", 0);
            }
            "ocr" => {
                self.close_notch();
                self.clip_seq = clipboard::sequence();
                self.awaiting_ocr = Some(Instant::now());
                win::open("ms-screenclip:");
            }
            "selected" => self.grab_selection(),
            _ => {}
        }
    }

    /// Copies the selection from the app in front, then restores the clipboard text.
    fn grab_selection(&mut self) {
        let me = self.me.clone();
        later(120, move || {
            let Some(a) = me.upgrade() else { return };
            if !win::modifiers_up() {
                if let Ok(mut a) = a.try_borrow_mut() {
                    a.grab_selection();
                }
                return;
            }
            let before_text = clipboard::read_text();
            let before_seq = clipboard::sequence();
            win::send_ctrl(b'C');
            let me = Rc::downgrade(&a);
            later(200, move || {
                let Some(a) = me.upgrade() else { return };
                let Ok(mut a) = a.try_borrow_mut() else { return };
                let selected = (clipboard::sequence() != before_seq).then(clipboard::read_text).flatten();
                if let Some(t) = &before_text {
                    clipboard::write_text(t);
                }
                a.clip_seq = clipboard::sequence();
                a.subject_from_app = true;
                a.subject = selected;
                if a.subject.is_none() {
                    a.flash("No text is selected");
                }
                a.open_notch(Some("ai"), true);
            });
        });
    }

    // ---------- pages ----------

    fn set_page(&mut self, page: &str) {
        if page != "notes" {
            self.keep_note();
            self.editing = None;
        }
        if self.ui.get_page() != page {
            self.ui.set_input("".into());
        }
        self.ui.set_page(page.into());
        self.fit();
        self.take_keys();
        self.refresh();
    }

    /// Follows the height of the page while open.
    fn fit(&mut self) {
        let height = self.sizes().1 .1;
        if !self.open || self.ui.get_big_h() == height {
            return;
        }
        let growing = height > self.ui.get_big_h();
        win::smooth_timers(true);
        self.ui.set_big_h(height);
        self.glass();
        if growing {
            self.region(true);
        }
        self.shrink_at = Some(Instant::now() + Duration::from_millis(self.cfg.appearance.animation_ms as u64 + 80));
    }

    /// Focus only on pages with a text field, and never just because the mouse passed by.
    fn take_keys(&mut self) {
        let page = self.ui.get_page();
        let needs = page == "ai" || page == "tasks" || (page == "notes" && self.editing.is_some());
        self.focus(needs && self.open && self.wants_keys);
    }

    fn refresh(&mut self) {
        let page = self.ui.get_page().to_string();
        let now = Local::now().naive_local();
        let h24 = self.cfg.behaviour.clock_24h;
        let mut rows = Vec::new();
        let mut actions = Vec::new();
        let mut empty = String::new();
        let mut placeholder = "";
        let mut heading = String::new();

        match page.as_str() {
            "home" => {
                let cards = [&self.cfg.widgets.first, &self.cfg.widgets.second, &self.cfg.widgets.third]
                    .map(|name| self.widget(name, now));
                self.ui.set_cards(model(cards.to_vec()));
                self.ui.set_big_time(prayer::clock(now, h24).into());
                self.ui.set_big_sub(now.format("%A, %-d %B").to_string().into());
            }
            "prayer" => {
                let (next, at) = prayer::next(now, &self.cfg.prayer);
                let left = (at - now).num_minutes().max(0);
                heading = format!("{} in {}h {}m  \u{00B7}  {}", prayer::NAMES[next], left / 60, left % 60, self.cfg.prayer.city);
                let slots: Vec<Slot> = prayer::times(now.date(), &self.cfg.prayer)
                    .iter()
                    .enumerate()
                    .map(|(i, t)| Slot { name: prayer::NAMES[i].into(), time: prayer::clock(*t, h24).replace(" AM", "").replace(" PM", "").into(), next: i == next })
                    .collect();
                self.ui.set_prayers(model(slots));
            }
            "shelf" => {
                rows = self.data.shelf.iter().enumerate().map(|(i, x)| item_row(i, x)).collect();
                empty = "Drop files or text here, then drag them out one by one or all at once.".into();
                actions = acts(&[("paste-all", "Paste all"), ("shelf-add", "Add clipboard"), ("shelf-clear", "Clear")]);
            }
            "clipboard" => {
                rows = self.data.clips.iter().enumerate().map(|(i, x)| item_row(i, x)).collect();
                empty = "Things you copy appear here. Click to copy again.".into();
                actions = acts(&[("clips-clear", "Clear history")]);
            }
            "ai" => {
                placeholder = "Ask anything, or a sum like 100 usd to egp";
                let provider = self.cfg.ai.provider.as_str();
                let model_name = match provider {
                    "gemini" => &self.cfg.ai.gemini_model,
                    "anthropic" => &self.cfg.ai.anthropic_model,
                    "openai" => &self.cfg.ai.openai_model,
                    _ => &self.cfg.ai.ollama_model,
                };
                heading = if self.busy { format!("Thinking... \u{00B7} {model_name}") } else { model_name.clone() };
                empty = "Ask a question, or press the selected-text shortcut in any app.".into();
                if let Some(s) = &self.subject {
                    let preview: String = s.chars().take(60).collect::<String>().replace(['\r', '\n'], " ");
                    heading = format!("Selected: {preview}");
                    actions = acts(&[("do:summarize", "Summarize"), ("do:fix", "Fix"), ("do:translate", "Translate"), ("do:reply", "Reply"), ("do:checklist", "Checklist")]);
                } else {
                    actions = acts(&[("do:translate", "Translate input")]);
                }
                if self.last_answer().is_some() && !self.busy {
                    actions.extend(acts(&[("copy-answer", "Copy"), ("answer-note", "Save")]));
                    if self.subject_from_app {
                        actions.extend(acts(&[("replace", "Replace")]));
                    }
                }
                actions.extend(acts(&[("new-chat", "New chat")]));
                self.show_chat();
            }
            "music" => {
                if self.track.is_none() {
                    heading = "Nothing is playing".into();
                }
            }
            "tasks" => {
                for (i, t) in self.data.tasks.iter().enumerate() {
                    let due = t.due.map(|d| format!("{} {}", d.format("%a %d %b"), prayer::clock(d, h24))).unwrap_or_default();
                    rows.push(row(i, if t.done { "\u{E73A}" } else { "\u{E739}" }, t.title.clone(), due, !t.done && t.due.is_some_and(|d| d <= now)));
                }
                empty = "No tasks. Type one below, with @18:30 for a reminder.".into();
                placeholder = "New task";
                actions = acts(&[("task-ai", "Add with AI"), ("tasks-clear", "Clear done")]);
            }
            "calendar" => {
                let first = now.date().with_day(1).unwrap();
                let shown = if self.month >= 0 {
                    first.checked_add_months(chrono::Months::new(self.month as u32))
                } else {
                    first.checked_sub_months(chrono::Months::new((-self.month) as u32))
                }
                .unwrap_or(first);
                // The week starts on Saturday.
                let lead = (shown.weekday().num_days_from_sunday() + 1) % 7;
                let start = shown - chrono::Duration::days(lead as i64);
                let days = (0..42)
                    .map(|i| {
                        let d = start + chrono::Duration::days(i);
                        Day {
                            text: if d.month() == shown.month() { d.day().to_string().into() } else { "".into() },
                            today: d == now.date(),
                            marked: d.month() == shown.month() && self.events.iter().any(|e| e.start.date() == d),
                        }
                    })
                    .collect();
                self.ui.set_days(model(days));
                self.ui.set_month(shown.format("%B %Y").to_string().into());
                rows = self.event_rows(now, 120);
                empty = if !self.calendar_error.is_empty() {
                    self.calendar_error.clone()
                } else if self.cfg.online.calendar_ical_url.is_empty() {
                    "Add your calendar link in Settings > Online.".into()
                } else {
                    "No upcoming events.".into()
                };
            }
            "notes" => {
                if self.editing.is_some() {
                    actions = acts(&[("note-back", "Back"), ("note-ai", "Ask AI about it"), ("note-delete", "Delete")]);
                } else {
                    for (i, n) in self.data.notes.iter().enumerate() {
                        let title: String = n.trim().lines().next().unwrap_or("Empty note").chars().take(80).collect();
                        rows.push(row(i, "\u{E70B}", title, "", false));
                    }
                    empty = "No notes yet.".into();
                    actions = acts(&[("note-new", "New note")]);
                }
            }
            "focus" => {
                let p = &self.pomodoro;
                let total = [self.cfg.focus.focus_min, self.cfg.focus.short_break_min, self.cfg.focus.long_break_min][p.phase as usize].max(1) * 60;
                let left = if p.left == 0 { total } else { p.left };
                let phase = ["Focus", "Short break", "Long break"][p.phase as usize];
                let rounds = self.cfg.focus.rounds.max(1);
                self.ui.set_big_time(format!("{:02}:{:02}", left / 60, left % 60).into());
                self.ui.set_big_sub(format!("{phase}  \u{00B7}  round {} of {rounds}  \u{00B7}  {} min today", p.round % rounds + 1, self.data.focus_min_today).into());
                self.ui.set_ratio((1.0 - left as f32 / total as f32).clamp(0.0, 1.0));
                actions = acts(&[("focus-toggle", if p.running { "Pause" } else { "Start" }), ("focus-skip", "Skip"), ("focus-reset", "Reset")]);
            }
            "water" => {
                let goal = self.cfg.focus.water_goal_ml.max(1);
                self.ui.set_big_time(format!("{:.2} L", self.data.water_ml as f32 / 1000.0).into());
                self.ui.set_big_sub(format!("of {:.2} L today", goal as f32 / 1000.0).into());
                self.ui.set_ratio((self.data.water_ml as f32 / goal as f32).min(1.0));
                actions = acts(&[("water-add", "+ 1 cup"), ("water-remove", "- 1 cup")]);
            }
            "today" => {
                for (i, n) in self.notices.iter().enumerate() {
                    rows.push(row(i, "\u{EA8F}", n.text.clone(), n.app.clone(), false));
                }
                rows.extend(self.event_rows(now, 7));
                empty = if self.notice_error.is_empty() { "Nothing for today.".into() } else { self.notice_error.clone() };
            }
            _ => {}
        }

        self.ui.set_heading(heading.into());
        // Replacing a list redraws it, so only do it when something changed.
        if !self.ui.get_rows().iter().eq(rows.iter().cloned()) {
            self.ui.set_rows(model(rows));
        }
        if !self.ui.get_actions().iter().eq(actions.iter().cloned()) {
            self.ui.set_actions(model(actions));
        }
        self.ui.set_empty(empty.into());
        self.ui.set_editing(page == "notes" && self.editing.is_some());
        self.ui.set_has_input(page == "ai" || page == "tasks");
        self.ui.set_placeholder(placeholder.into());
        self.ui.set_busy(self.busy);
    }

    fn show_chat(&mut self) {
        let from = self.data.chat.len().saturating_sub(40);
        let bubbles: Vec<Bubble> = self.data.chat[from..]
            .iter()
            .map(|t| Bubble { mine: t.role == "user", text: if t.shown.trim().is_empty() { "...".into() } else { t.shown.trim().into() } })
            .collect();
        if !self.ui.get_chat().iter().eq(bubbles.iter().cloned()) {
            self.ui.set_chat(model(bubbles));
        }
    }

    fn last_answer(&self) -> Option<&str> {
        self.data.chat.last().filter(|t| t.role == "assistant" && !t.shown.is_empty()).map(|t| t.shown.as_str())
    }

    fn say(&mut self, role: &str, shown: &str, sent: &str) {
        self.data.chat.push(config::Turn { role: role.into(), shown: shown.into(), sent: sent.into() });
        let extra = self.data.chat.len().saturating_sub(60);
        self.data.chat.drain(..extra);
        self.dirty = true;
    }

    /// Writes into the reply being streamed.
    fn reply(&mut self, role: &str, text: &str, append: bool) {
        if let Some(t) = self.data.chat.last_mut() {
            t.role = role.into();
            if append {
                t.shown.push_str(text);
            } else {
                t.shown = text.into();
            }
            t.sent = t.shown.clone();
            self.dirty = true;
        }
    }

    fn event_rows(&self, now: NaiveDateTime, days: i64) -> Vec<Row> {
        let end = now.date() + chrono::Duration::days(days);
        self.events
            .iter()
            .filter(|e| e.start.date() >= now.date() && e.start.date() < end)
            .take(30)
            .enumerate()
            .map(|(i, e)| {
                let mut when = e.start.format("%a %d %b").to_string();
                if !e.all_day {
                    when = format!("{when} {}", prayer::clock(e.start, self.cfg.behaviour.clock_24h));
                }
                row(1000 + i, "\u{E787}", e.title.clone(), when, e.start.date() == now.date())
            })
            .collect()
    }

    fn widget(&self, name: &str, now: NaiveDateTime) -> Card {
        let h24 = self.cfg.behaviour.clock_24h;
        let w = &self.cfg.widgets;
        let (value, sub) = match name {
            "Next prayer" => {
                let (i, at) = prayer::next(now, &self.cfg.prayer);
                (prayer::NAMES[i].to_string(), prayer::clock(at, h24))
            }
            "Weather" => self.weather.clone().unwrap_or(("--".into(), "No data".into())),
            "World clock" => {
                let t = chrono::Utc::now().naive_utc() + chrono::Duration::hours(w.world_utc_offset.clamp(-12, 14) as i64);
                (prayer::clock(t, h24), w.world_name.clone())
            }
            "Moon" => {
                let (phase, lit) = online::moon(now.date());
                (format!("{lit}%"), phase.to_string())
            }
            "Focus today" => (format!("{}m", self.data.focus_min_today), "focused".into()),
            "Battery" => match win::battery() {
                Some((p, plugged)) => (format!("{p}%"), if plugged { "Plugged in" } else { "On battery" }.into()),
                None => ("--".into(), "No battery".into()),
            },
            "Countdown" => match NaiveDate::parse_from_str(w.countdown_date.trim(), "%Y-%m-%d") {
                Ok(d) => (format!("{}d", (d - now.date()).num_days()), w.countdown_name.clone()),
                Err(_) => ("--".into(), "Set a date".into()),
            },
            "Week" => (format!("W{}", now.iso_week().week()), now.format("%A").to_string()),
            "Water" => (format!("{:.1}L", self.data.water_ml as f32 / 1000.0), "today".into()),
            _ => (String::new(), String::new()),
        };
        Card { title: name.into(), value: value.into(), sub: sub.into() }
    }

    // ---------- commands ----------

    fn command(&mut self, name: &str, id: i32) {
        let page = self.ui.get_page().to_string();
        let i = id.max(0) as usize;
        if let Some(tab) = name.strip_prefix("tab:") {
            self.wants_keys = true;
            self.set_page(tab);
            return;
        }
        if let Some(task) = name.strip_prefix("do:") {
            self.act(task);
            return;
        }
        match name {
            "volume" => {
                self.volume.set(id.clamp(0, 100) as u32);
                self.last_volume = self.volume.read();
                self.ui.set_volume(id as f32 / 100.0);
                return;
            }
            "brightness" => {
                if win::set_brightness(id.clamp(0, 100) as u32) {
                    self.last_brightness = win::brightness();
                    self.ui.set_brightness(id as f32 / 100.0);
                }
                return;
            }
            "theme" => {
                let themes = settings::THEMES;
                let now = themes.iter().position(|t| *t == self.cfg.appearance.theme).unwrap_or(0);
                self.cfg.appearance.theme = themes[(now + 1) % themes.len()].into();
                self.cfg.save();
                self.apply_appearance();
                let name = self.cfg.appearance.theme.clone();
                self.flash(&format!("Theme: {name}"));
                self.show_fields();
            }
            "settings" => self.show_settings(),
            "close" => self.close_notch(),
            "activate" => match page.as_str() {
                "shelf" => {
                    if let Some(item) = self.data.shelf.get(i).cloned() {
                        self.paste(vec![item]);
                    }
                }
                "clipboard" => {
                    if let Some(item) = self.data.clips.get(i).cloned() {
                        self.copy(&item);
                        self.flash("Copied");
                    }
                }
                "tasks" => {
                    if let Some(t) = self.data.tasks.get_mut(i) {
                        t.done = !t.done;
                        self.dirty = true;
                    }
                }
                "notes" => {
                    if let Some(n) = self.data.notes.get(i) {
                        self.ui.set_editor(n.clone().into());
                        self.editing = Some(i);
                        self.focus(true);
                    }
                }
                _ => {}
            },
            "remove" => {
                match page.as_str() {
                    // Only the reference is removed; files on disk stay.
                    "shelf" if i < self.data.shelf.len() => drop(self.data.shelf.remove(i)),
                    "clipboard" if i < self.data.clips.len() => {
                        let gone = self.data.clips.remove(i);
                        self.discard_clip(&gone);
                    }
                    "tasks" if i < self.data.tasks.len() => drop(self.data.tasks.remove(i)),
                    "notes" if i < self.data.notes.len() => drop(self.data.notes.remove(i)),
                    _ => {}
                }
                self.dirty = true;
            }
            "extra" => match page.as_str() {
                "shelf" => {
                    if let Some(item) = self.data.shelf.get(i).cloned() {
                        self.copy(&item);
                        self.flash("Copied");
                    }
                }
                "clipboard" => {
                    if let Some(item) = self.data.clips.get(i).cloned() {
                        self.add_to_shelf(vec![item]);
                        self.flash("Added to shelf");
                    }
                }
                _ => {}
            },
            "drag" | "drag-all" => {
                let list = if page == "clipboard" { &self.data.clips } else { &self.data.shelf };
                let items: Vec<Item> = if name == "drag" { list.get(i).cloned().into_iter().collect() } else { list.clone() };
                self.drag(items);
                return;
            }
            "paste-all" => self.paste(self.data.shelf.clone()),
            "shelf-add" => {
                let files = clipboard::read_files();
                let items = if !files.is_empty() {
                    files.into_iter().map(Item::File).collect()
                } else if let Some(t) = clipboard::read_text() {
                    vec![Item::Text(t)]
                } else {
                    self.save_clip_image().into_iter().collect()
                };
                self.add_to_shelf(items);
            }
            "shelf-clear" => {
                self.data.shelf.clear();
                self.dirty = true;
            }
            "clips-clear" => {
                for c in std::mem::take(&mut self.data.clips) {
                    self.discard_clip(&c);
                }
                self.dirty = true;
            }
            "tasks-clear" => {
                self.data.tasks.retain(|t| !t.done);
                self.dirty = true;
            }
            "task-ai" => self.task_with_ai(),
            "note-new" => {
                self.keep_note();
                self.data.notes.insert(0, String::new());
                self.editing = Some(0);
                self.ui.set_editor("".into());
                self.focus(true);
                self.dirty = true;
            }
            "note-back" => {
                self.keep_note();
                self.editing = None;
                self.data.notes.retain(|n| !n.trim().is_empty());
                self.focus(false);
            }
            "note-delete" => {
                if let Some(i) = self.editing.take() {
                    if i < self.data.notes.len() {
                        self.data.notes.remove(i);
                        self.dirty = true;
                    }
                }
                self.focus(false);
            }
            "note-ai" => {
                let text = self.ui.get_editor().to_string();
                if !text.trim().is_empty() {
                    self.subject = Some(text);
                    self.subject_from_app = false;
                    self.set_page("ai");
                    return;
                }
            }
            "new-chat" => {
                self.generation += 1;
                self.busy = false;
                self.data.chat.clear();
                self.subject = None;
                self.dirty = true;
            }
            "copy-answer" => {
                if let Some(text) = self.last_answer() {
                    clipboard::write_text(text);
                    self.flash("Copied");
                }
            }
            "answer-note" => {
                if let Some(text) = self.last_answer().map(str::to_string) {
                    self.data.notes.insert(0, text);
                    self.dirty = true;
                    self.flash("Saved to notes");
                }
            }
            "replace" => {
                if let Some(text) = self.last_answer().map(str::to_string) {
                    self.close_notch();
                    self.paste(vec![Item::Text(text)]);
                }
            }
            "focus-toggle" => {
                if self.pomodoro.left == 0 {
                    self.pomodoro.left = self.cfg.focus.focus_min.max(1) * 60;
                }
                self.pomodoro.running = !self.pomodoro.running;
            }
            "focus-skip" => self.next_phase(),
            "focus-reset" => self.pomodoro = Pomodoro::default(),
            "water-add" => {
                self.data.water_ml += self.cfg.focus.water_cup_ml;
                self.last_water = Instant::now();
                self.dirty = true;
            }
            "water-remove" => {
                self.data.water_ml = self.data.water_ml.saturating_sub(self.cfg.focus.water_cup_ml);
                self.dirty = true;
            }
            "month" => self.month = (self.month + id).clamp(-24, 24),
            "media-toggle" => drop(self.media_tx.send(MediaCmd::Toggle)),
            "media-next" => drop(self.media_tx.send(MediaCmd::Next)),
            "media-prev" => drop(self.media_tx.send(MediaCmd::Prev)),
            "floating" => {
                self.floating = !self.floating;
                if self.floating {
                    let _ = self.lyrics_ui.show();
                } else {
                    let _ = self.lyrics_ui.hide();
                }
            }
            _ => {}
        }
        self.refresh();
    }

    fn submit(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.ui.get_page().as_str() {
            "tasks" => {
                let (title, due) = split_due(text, Local::now().naive_local());
                self.data.tasks.push(config::Task { title, done: false, due, reminded: false });
                self.ui.set_input("".into());
                self.dirty = true;
                self.refresh();
            }
            "ai" => {
                if self.busy {
                    return;
                }
                self.ui.set_input("".into());
                if let Some((amount, from, to)) = online::currency_query(text) {
                    self.generation += 1;
                    let (id, tx) = (self.generation, self.tx.clone());
                    self.busy = true;
                    self.say("user", text, text);
                    self.say("assistant", "", "");
                    std::thread::spawn(move || drop(tx.send(Msg::Currency(id, online::convert(amount, &from, &to)))));
                } else if let Some(v) = online::sum(text.trim_end_matches('=')).filter(|_| text.contains(['+', '-', '*', '/'])) {
                    let answer = format!("{} = {v}", text.trim_end_matches('=').trim());
                    self.say("user", text, text);
                    self.say("assistant", &answer, &answer);
                } else {
                    let prompt = match self.subject.take() {
                        Some(s) => format!("{text}\n\n---\n{s}"),
                        None => text.to_string(),
                    };
                    self.ask(text.to_string(), prompt);
                }
                self.refresh();
            }
            _ => {}
        }
    }

    /// Runs a writing action on the selected text, or on what is typed.
    fn act(&mut self, action: &str) {
        let typed = self.ui.get_input().to_string();
        let text = self.subject.clone().unwrap_or(typed);
        if text.trim().is_empty() {
            return;
        }
        let order = match action {
            "summarize" => "Summarize this in a few lines.".to_string(),
            "fix" => "Fix the spelling and grammar. Reply with the corrected text only.".to_string(),
            "translate" => format!("Translate this to {}. If it is already in {0}, translate it to English. Reply with the translation only.", self.cfg.ai.translate_to),
            "reply" => "Write a short, polite reply to this message. Reply with the text only.".to_string(),
            "checklist" => "Turn this into a short checklist, one item per line.".to_string(),
            _ => return,
        };
        self.ui.set_input("".into());
        let preview: String = text.chars().take(120).collect();
        self.ask(format!("{}: {preview}", action[..1].to_uppercase() + &action[1..]), format!("{order}\n\n{text}"));
        self.refresh();
    }

    fn system_prompt(&self) -> String {
        format!("{}\nNow: {}.", self.cfg.ai.instructions, Local::now().format("%A %Y-%m-%d %H:%M, UTC%:z"))
    }

    fn ask(&mut self, shown: String, prompt: String) {
        if self.busy {
            return;
        }
        self.generation += 1;
        self.busy = true;
        self.say("user", &shown, &prompt);
        // The last turns, so the model remembers the conversation.
        let mut history: ai::History = self.data.chat.iter().filter(|t| t.role != "error").map(|t| (t.role.clone(), t.sent.clone())).collect();
        history.drain(..history.len().saturating_sub(20));
        if history.first().is_some_and(|h| h.0 == "assistant") {
            history.remove(0);
        }
        self.say("assistant", "", "");
        let (id, tx, cfg, system) = (self.generation, self.tx.clone(), self.cfg.ai.clone(), self.system_prompt());
        std::thread::spawn(move || {
            let out = tx.clone();
            let result = ai::chat(&cfg, &system, &history, |t| drop(out.send(Msg::Ai(id, t.to_string()))));
            let _ = tx.send(Msg::AiDone(id, result));
        });
    }

    fn task_with_ai(&mut self) {
        let sentence = self.ui.get_input().to_string();
        if sentence.trim().is_empty() {
            self.flash("Type a sentence first");
            return;
        }
        self.ui.set_input("".into());
        self.flash("Creating task...");
        let (tx, cfg) = (self.tx.clone(), self.cfg.ai.clone());
        let system = format!(
            "Turn the sentence into a task. Now is {}. Reply with JSON only: {{\"title\": \"...\", \"due\": \"YYYY-MM-DDTHH:MM\" or null}}",
            Local::now().format("%A %Y-%m-%dT%H:%M")
        );
        std::thread::spawn(move || {
            let mut out = String::new();
            let history = vec![("user".to_string(), sentence.clone())];
            let _ = ai::chat(&cfg, &system, &history, |t| out.push_str(t));
            let _ = tx.send(Msg::TaskParsed(sentence, out));
        });
    }

    fn load_models(&self) {
        let (tx, url) = (self.tx.clone(), self.cfg.ai.ollama_url.clone());
        std::thread::spawn(move || drop(tx.send(Msg::Models(ai::ollama_models(&url)))));
    }

    fn fetch_online(&mut self) {
        if self.cfg.online.weather {
            let p = &self.cfg.prayer;
            let city = prayer::CITIES.iter().find(|c| c.0 == p.city).unwrap_or(&prayer::CITIES[0]);
            let lat = p.custom_lat.trim().parse().unwrap_or(city.1);
            let lon = p.custom_lon.trim().parse().unwrap_or(city.2);
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                if let Some((t, s)) = online::fetch_weather(lat, lon) {
                    let _ = tx.send(Msg::Weather(t, s));
                }
            });
        } else {
            self.weather = None;
        }
        let url = self.cfg.online.calendar_ical_url.trim().to_string();
        if url.starts_with("https://") {
            let tx = self.tx.clone();
            std::thread::spawn(move || drop(tx.send(Msg::Calendar(online::fetch_calendar(&url, Local::now().date_naive())))));
        } else {
            self.events.clear();
            self.calendar_error.clear();
        }
    }

    // ---------- messages ----------

    fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Ai(id, text) if id == self.generation => {
                self.reply("assistant", &text, true);
                if self.open && self.ui.get_page() == "ai" {
                    self.show_chat();
                }
                return;
            }
            Msg::AiDone(id, result) if id == self.generation => {
                self.busy = false;
                if let Err(e) = result {
                    self.reply("error", &e, false);
                }
            }
            Msg::Currency(id, result) if id == self.generation => {
                self.busy = false;
                match result {
                    Ok(answer) => self.reply("assistant", &answer, false),
                    Err(e) => self.reply("error", &e, false),
                }
            }
            Msg::TaskParsed(sentence, reply) => {
                let json = reply.find('{').zip(reply.rfind('}')).and_then(|(a, b)| reply.get(a..=b));
                let value: Option<serde_json::Value> = json.and_then(|j| serde_json::from_str(j).ok());
                let title = value.as_ref().and_then(|v| v["title"].as_str()).filter(|t| !t.is_empty()).map(str::to_string);
                let due = value.as_ref().and_then(|v| v["due"].as_str()).and_then(|d| NaiveDateTime::parse_from_str(d, "%Y-%m-%dT%H:%M").ok());
                let understood = title.is_some();
                self.data.tasks.push(config::Task { title: title.unwrap_or(sentence), done: false, due, reminded: false });
                self.dirty = true;
                self.flash(if understood { "Task added" } else { "Added as plain task" });
            }
            Msg::Dropped(items) => {
                self.add_to_shelf(items);
                self.open_notch(Some("shelf"), true);
            }
            Msg::DragOver => {
                if !self.open || self.ui.get_page() != "shelf" {
                    self.open_notch(Some("shelf"), false);
                }
                return;
            }
            Msg::Media(track) => {
                self.on_track(track);
                return;
            }
            Msg::Lyrics(key, lines) => {
                if key == self.lines_for {
                    self.lines = lines;
                }
                return;
            }
            Msg::Weather(t, s) => self.weather = Some((t, s)),
            Msg::Calendar(result) => match result {
                Ok(events) => {
                    self.events = events;
                    self.calendar_error.clear();
                }
                Err(e) => self.calendar_error = e,
            },
            Msg::Ocr(result) => match result {
                Ok(text) if !text.trim().is_empty() => {
                    clipboard::write_text(&text);
                    self.flash("Text copied");
                }
                Ok(_) => self.flash("No text found"),
                Err(e) => self.flash(&e),
            },
            Msg::Notices(result) => match result {
                Ok(list) => {
                    let newest = list.first().map_or(0, |n| n.id);
                    if self.last_notice != u32::MAX && newest > self.last_notice {
                        let n = &list[0];
                        self.flash(&format!("{}: {}", n.app, n.text.chars().take(60).collect::<String>()));
                    }
                    let same = list.len() == self.notices.len() && newest == self.last_notice;
                    self.last_notice = newest;
                    self.notices = list;
                    if same {
                        return;
                    }
                }
                Err(e) => self.notice_error = e,
            },
            Msg::SoundPicked(path) => {
                self.setting("/prayer/adhan_file", &path);
                self.show_fields();
            }
            Msg::Models(models) => {
                self.models = models;
                self.show_fields();
                return;
            }
            _ => return,
        }
        if self.open && self.editing.is_none() {
            self.refresh();
        }
    }

    fn on_track(&mut self, track: Option<Track>) {
        match &track {
            Some(t) => {
                let key = format!("{}\n{}", t.title, t.artist);
                if key != self.lines_for {
                    self.lines_for = key.clone();
                    self.lines.clear();
                    self.ui.set_has_art(false);
                    if self.cfg.online.lyrics {
                        let (tx, title, artist) = (self.tx.clone(), t.title.clone(), t.artist.clone());
                        std::thread::spawn(move || drop(tx.send(Msg::Lyrics(key, online::fetch_lyrics(&title, &artist)))));
                    }
                }
                if let Some(img) = t.art.as_ref().and_then(|b| image::load_from_memory(b).ok()) {
                    self.ui.set_art(image_from(img, 192));
                    self.ui.set_has_art(true);
                }
                self.ui.set_track(t.title.clone().into());
                self.ui.set_artist(t.artist.clone().into());
                self.ui.set_playing(t.playing);
                let p = if t.duration > 0.0 { (t.position / t.duration).clamp(0.0, 1.0) } else { 0.0 };
                self.ui.set_progress(p as f32);
            }
            None => {
                self.lines.clear();
                self.lines_for.clear();
                self.ui.set_track("".into());
                self.ui.set_artist("".into());
                self.ui.set_playing(false);
                self.ui.set_has_art(false);
                self.ui.set_progress(0.0);
            }
        }
        self.track = track;
    }

    fn lyrics_tick(&mut self) {
        let position = self.track.as_ref().map_or(0.0, |t| t.position);
        let next = self.lines.iter().position(|l| l.0 > position).unwrap_or(self.lines.len());
        let current = next.checked_sub(1).map_or("", |i| self.lines[i].1.as_str());
        let after = self.lines.get(next).map_or("", |l| l.1.as_str());
        if self.ui.get_lyric() != current {
            self.ui.set_lyric(current.into());
            self.lyrics_ui.set_line(current.into());
        }
        if self.ui.get_lyric_next() != after {
            self.ui.set_lyric_next(after.into());
        }
    }

    // ---------- shelf and clipboard ----------

    fn add_to_shelf(&mut self, items: Vec<Item>) {
        self.data.shelf.extend(items);
        self.dirty = true;
    }

    fn copy(&mut self, item: &Item) {
        match item {
            Item::Text(t) => {
                clipboard::write_text(t);
            }
            Item::File(p) if p.starts_with(config::dir().join("clips")) => {
                clipboard::write_image(p);
            }
            Item::File(p) => {
                clipboard::write_files(std::slice::from_ref(p));
            }
        }
        self.clip_seq = clipboard::sequence();
    }

    /// Puts items into the app in front: the texts joined first, then the files.
    fn paste(&mut self, items: Vec<Item>) {
        let separator = self.cfg.shelf.text_separator.replace("\\n", "\r\n");
        let (files, texts) = split(&items);
        if files.is_empty() && texts.is_empty() {
            return;
        }
        let text = (!texts.is_empty()).then(|| texts.join(&separator));
        // The notch must not hold the keyboard, or it would receive its own paste.
        self.focus(false);
        if self.cfg.shelf.clear_after_paste && self.ui.get_page() == "shelf" && items.len() > 1 {
            self.data.shelf.clear();
            self.dirty = true;
        }
        let me = self.me.clone();
        later(150, move || {
            let had_text = text.is_some();
            if let Some(t) = &text {
                clipboard::write_text(t);
                win::send_ctrl(b'V');
            }
            let me2 = me.clone();
            later(if had_text { 400 } else { 0 }, move || {
                if !files.is_empty() && clipboard::write_files(&files) {
                    win::send_ctrl(b'V');
                }
                if let Some(a) = me2.upgrade() {
                    if let Ok(mut a) = a.try_borrow_mut() {
                        a.clip_seq = clipboard::sequence();
                    }
                }
            });
        });
    }

    fn drag(&mut self, items: Vec<Item>) {
        let separator = self.cfg.shelf.text_separator.replace("\\n", "\r\n");
        let (files, texts) = split(&items);
        let text = (!texts.is_empty()).then(|| texts.join(&separator));
        // Run outside this borrow: the drag loop keeps delivering events.
        later(0, move || {
            if win::mouse_down() {
                dnd::drag(files, text);
            }
        });
    }

    fn save_clip_image(&mut self) -> Option<Item> {
        let (w, h, rgba) = clipboard::read_image()?;
        let folder = config::dir().join("clips");
        std::fs::create_dir_all(&folder).ok()?;
        let path: PathBuf = folder.join(format!("image-{}.png", Local::now().format("%Y%m%d-%H%M%S-%3f")));
        image::save_buffer(&path, &rgba, w, h, image::ColorType::Rgba8).ok()?;
        Some(Item::File(path))
    }

    /// Deletes the picture behind a history entry, only if it is ours and unused.
    fn discard_clip(&self, item: &Item) {
        let Item::File(p) = item else { return };
        let used = |list: &[Item]| list.iter().any(|x| matches!(x, Item::File(q) if q == p));
        if p.parent() == Some(Path::new(&config::dir().join("clips"))) && !used(&self.data.shelf) && !used(&self.data.clips) {
            let _ = std::fs::remove_file(p);
        }
    }

    fn watch_clipboard(&mut self) {
        if self.awaiting_ocr.is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
            self.awaiting_ocr = None;
        }
        let seq = clipboard::sequence();
        if seq == self.clip_seq {
            return;
        }
        self.clip_seq = seq;
        if self.awaiting_ocr.is_some() {
            if let Some((w, h, rgba)) = clipboard::read_image() {
                self.awaiting_ocr = None;
                let tx = self.tx.clone();
                std::thread::spawn(move || drop(tx.send(Msg::Ocr(system::ocr(w, h, &rgba)))));
                return;
            }
        }
        if !self.cfg.clipboard.enabled || clipboard::is_private() {
            return;
        }
        let files = clipboard::read_files();
        let new: Vec<Item> = if !files.is_empty() {
            files.into_iter().map(Item::File).collect()
        } else if let Some(t) = clipboard::read_text() {
            if t.len() > 100_000 {
                return;
            }
            self.data.clips.retain(|c| !matches!(c, Item::Text(x) if *x == t));
            vec![Item::Text(t)]
        } else {
            self.save_clip_image().into_iter().collect()
        };
        if new.is_empty() {
            return;
        }
        for item in new.into_iter().rev() {
            self.data.clips.insert(0, item);
        }
        let limit = self.cfg.clipboard.limit.clamp(1, 1000) as usize;
        while self.data.clips.len() > limit {
            if let Some(old) = self.data.clips.pop() {
                self.discard_clip(&old);
            }
        }
        self.dirty = true;
        if self.open && self.ui.get_page() == "clipboard" {
            self.refresh();
        }
    }

    // ---------- time ----------

    fn flash(&mut self, text: &str) {
        self.flash = Some((text.to_string(), Instant::now() + Duration::from_secs(4)));
        self.update_pill();
    }

    fn overlays(&mut self) {
        if !self.cfg.behaviour.system_overlays {
            return;
        }
        let caps = system::caps_lock();
        if caps != self.last_caps {
            self.last_caps = caps;
            self.flash(if caps { "Caps Lock on" } else { "Caps Lock off" });
        }
        let language = system::keyboard_language();
        if !language.is_empty() && language != self.last_language {
            self.last_language = language;
            self.flash(language);
        }
    }

    fn update_pill(&mut self) {
        let now = Local::now().naive_local();
        let b = &self.cfg.behaviour;
        if self.flash.as_ref().is_some_and(|f| f.1 < Instant::now()) {
            self.flash = None;
        }
        let right = match &self.flash {
            Some((text, _)) => text.clone(),
            None if self.pomodoro.running => format!("{:02}:{:02}", self.pomodoro.left / 60, self.pomodoro.left % 60),
            None => {
                let (i, at) = prayer::next(now, &self.cfg.prayer);
                format!("{} {}", prayer::NAMES[i], prayer::clock(at, b.clock_24h))
            }
        };
        let mut left = Vec::new();
        match &self.track {
            Some(t) if t.playing => left.push(t.title.chars().take(24).collect::<String>()),
            _ => {
                if b.show_clock {
                    left.push(prayer::clock(now, b.clock_24h));
                }
                if b.show_date {
                    left.push(now.format("%a %-d %b").to_string());
                }
            }
        }
        // A long message takes the whole bar.
        let left = if right.chars().count() > 22 { String::new() } else { left.join("  ") };
        self.ui.set_pill(right.into());
        self.ui.set_left_pill(left.into());
    }

    fn next_phase(&mut self) {
        let f = &self.cfg.focus;
        let p = &mut self.pomodoro;
        if p.phase == 0 {
            p.round += 1;
            p.phase = if p.round % f.rounds.max(1) == 0 { 2 } else { 1 };
        } else {
            p.phase = 0;
        }
        p.left = [f.focus_min, f.short_break_min, f.long_break_min][p.phase as usize].max(1) * 60;
    }

    fn every_second(&mut self) {
        let now = Local::now().naive_local();
        let today = now.date();

        if self.data.day != Some(today) {
            self.data.day = Some(today);
            self.data.water_ml = 0;
            self.data.focus_min_today = 0;
            self.fired.clear();
            self.dirty = true;
        }

        if self.pomodoro.running {
            self.pomodoro.left = self.pomodoro.left.saturating_sub(1);
            if self.pomodoro.phase == 0 && self.pomodoro.left % 60 == 0 {
                self.data.focus_min_today += 1;
                self.dirty = true;
            }
            if self.pomodoro.left == 0 {
                self.next_phase();
                win::play_sound("");
                self.flash(if self.pomodoro.phase == 0 { "Back to focus" } else { "Time for a break" });
            }
        }

        let light = win::light_theme();
        if light != self.system_light {
            self.system_light = light;
            self.apply_appearance();
        }

        self.prayer_alerts(now);

        let due: Vec<String> = self
            .data
            .tasks
            .iter_mut()
            .filter(|t| !t.done && !t.reminded && t.due.is_some_and(|d| d <= now))
            .map(|t| {
                t.reminded = true;
                t.title.clone()
            })
            .collect();
        if let Some(title) = due.first() {
            self.dirty = true;
            win::play_sound("");
            self.flash(&format!("Reminder: {title}"));
        }

        if let Some(title) = self
            .events
            .iter()
            .find(|e| !e.all_day && (e.start - now).num_seconds() == 600)
            .map(|e| e.title.clone())
        {
            win::play_sound("");
            self.flash(&format!("In 10 minutes: {title}"));
        }

        let every = self.cfg.focus.water_remind_min as u64 * 60;
        if every > 0 && self.data.water_ml < self.cfg.focus.water_goal_ml && self.last_water.elapsed().as_secs() >= every {
            self.last_water = Instant::now();
            self.flash("Time to drink water");
        }

        let fullscreen = self.cfg.behaviour.hide_in_fullscreen && !self.open && win::fullscreen_app();
        let hide = fullscreen || (self.cfg.appearance.under_window == "hide" && self.hidden && !self.open);
        if let Some(hwnd) = self.hwnd {
            win::strip_frame(hwnd);
        }
        if hide != self.hidden {
            self.hidden = hide;
            self.ui.set_visible_notch(!hide);
            self.region(self.open);
        }
        // Follows resolution or scaling changes.
        if !self.open && self.shrink_at.is_none() && self.tick % 200 == 0 {
            self.reposition();
        }

        self.update_pill();
        if self.open && matches!(self.ui.get_page().as_str(), "home" | "focus" | "prayer") {
            self.refresh();
        }
    }

    fn prayer_alerts(&mut self, now: NaiveDateTime) {
        if !self.cfg.prayer.notify {
            return;
        }
        let times = prayer::times(now.date(), &self.cfg.prayer);
        let before = chrono::Duration::minutes(self.cfg.prayer.remind_before_min.min(120) as i64);
        for (i, &at) in times.iter().enumerate() {
            if i == 1 {
                continue;
            }
            let window = chrono::Duration::seconds(60);
            let key = (now.date(), i, false);
            if now >= at && now < at + window && !self.fired.contains(&key) {
                self.fired.push(key);
                self.flash(&format!("Time for {}", prayer::NAMES[i]));
                if !win::play_sound(&self.cfg.prayer.adhan_file) {
                    self.flash("Cannot play the adhan file");
                }
                if self.cfg.prayer.pause_media && self.track.as_ref().is_some_and(|t| t.playing) {
                    let _ = self.media_tx.send(MediaCmd::Pause);
                }
            }
            let key = (now.date(), i, true);
            if !before.is_zero() && now >= at - before && now < at - before + window && !self.fired.contains(&key) {
                self.fired.push(key);
                self.flash(&format!("{} in {} min", prayer::NAMES[i], before.num_minutes()));
                win::play_sound("");
            }
        }
    }

    fn keep_note(&mut self) {
        if let Some(i) = self.editing {
            let text = self.ui.get_editor().to_string();
            if let Some(n) = self.data.notes.get_mut(i) {
                if *n != text {
                    *n = text;
                    self.dirty = true;
                }
            }
        }
    }

    // ---------- settings ----------

    fn apply_appearance(&mut self) {
        let a = &self.cfg.appearance;
        let (small, big) = self.sizes();
        if !self.slim {
            self.ui.set_small_w(small.0);
        }
        self.ui.set_small_h(small.1);
        self.ui.set_big_w(big.0);
        self.ui.set_big_h(big.1);
        self.ui.set_radius(a.radius.min(40) as f32);
        self.ui.set_top_gap(self.gap());
        self.ui.set_accent(color(&a.accent, 0x8ab4ff));
        let light = self.theme() == "light";
        self.ui.set_fill(self.fill());
        self.backdrop_hash = 0;
        self.paint_theme(light);
        self.ui.set_speed(a.animation_ms.min(2000) as i64);
        self.ui.set_bounce(a.bounce);
        let tabs = self
            .cfg
            .pages
            .iter()
            .filter(|p| p.enabled)
            .filter_map(|p| PAGES.iter().find(|x| x.0 == p.id))
            .map(|p| Tab { id: p.0.into(), icon: p.2.into() })
            .collect();
        self.ui.set_tabs(model(tabs));
        self.region(self.open);
        self.glass();
        self.style_settings();
        self.update_pill();
    }

    fn show_settings(&mut self) {
        // The settings window takes the focus, so do not hand it back to the previous app.
        self.previous_focus = None;
        self.close_notch();
        if self.settings_ui.is_none() {
            let Ok(s) = Settings::new() else { return };
            let me = self.me.clone();
            s.on_pick(move |i| {
                if let Some(a) = me.upgrade() {
                    if let Ok(mut a) = a.try_borrow_mut() {
                        a.section = i.max(0) as usize;
                        a.show_fields();
                    }
                }
            });
            let me = self.me.clone();
            s.on_changed(move |key, value| {
                if let Some(a) = me.upgrade() {
                    if let Ok(mut a) = a.try_borrow_mut() {
                        a.setting(&key, &value);
                    }
                }
            });
            s.set_sections(model(settings::SECTIONS.iter().map(|s| (*s).into()).collect()));
            s.set_section_icons(model(settings::SECTION_ICONS.iter().map(|s| (*s).into()).collect()));
            let weak = s.as_weak();
            s.on_minimize(move || {
                if let Some(s) = weak.upgrade() {
                    s.window().set_minimized(true);
                }
            });
            let weak = s.as_weak();
            s.on_close_window(move || {
                if let Some(s) = weak.upgrade() {
                    let _ = s.hide();
                }
            });
            let weak = s.as_weak();
            s.on_drag(move || {
                let weak = weak.clone();
                later(0, move || {
                    if let Some(h) = weak.upgrade().and_then(|s| win::hwnd(s.window())) {
                        win::drag_window(h);
                    }
                });
            });
            self.settings_ui = Some(s);
        }
        self.load_models();
        self.show_fields();
        if let Some(s) = &self.settings_ui {
            let _ = s.show();
            s.window().set_minimized(false);
            let weak = s.as_weak();
            later(120, move || {
                if let Some(h) = weak.upgrade().and_then(|s| win::hwnd(s.window())) {
                    win::set_icon(h);
                    win::bring_to_front(h);
                }
            });
        }
        self.style_settings();
    }

    fn show_fields(&mut self) {
        if let Some(s) = &self.settings_ui {
            s.set_section(self.section as i32);
            s.set_status("".into());
            s.set_fields(model(settings::fields(&self.cfg, self.section, &self.models)));
        }
    }

    fn setting(&mut self, key: &str, value: &str) {
        let mut rebuild = false;
        let mut status = "Saved";
        if let Some(provider) = key.strip_prefix("key:") {
            let secret = win::protect(value.trim());
            let ai = &mut self.cfg.ai;
            match provider {
                "gemini" => ai.gemini_key = secret,
                "anthropic" => ai.anthropic_key = secret,
                _ => ai.openai_key = secret,
            }
        } else if let Some(i) = key.strip_prefix("up:").and_then(|i| i.parse::<usize>().ok()) {
            if i > 0 && i < self.cfg.pages.len() {
                self.cfg.pages.swap(i - 1, i);
            }
            rebuild = true;
        } else {
            match key {
                "open-data" => win::open(&config::dir().to_string_lossy()),
                "test-sound" => {
                    if !win::play_sound(&self.cfg.prayer.adhan_file) {
                        status = "Cannot play that file";
                    }
                }
                "stop-sound" => win::stop_sound(),
                "browse-adhan" => {
                    // The dialog has its own message loop, so it must not run while the app is borrowed.
                    let tx = self.tx.clone();
                    let owner = self.settings_ui.as_ref().and_then(|s| win::hwnd(s.window())).map_or(0, |h| h.0 as isize);
                    std::thread::spawn(move || {
                        if let Some(path) = win::pick_sound(owner) {
                            let _ = tx.send(Msg::SoundPicked(path));
                        }
                    });
                    status = "Choose a file";
                }
                "refresh-models" => self.load_models(),
                "refresh-online" => self.fetch_online(),
                _ => {
                    if !self.cfg.set(key, value) {
                        status = "That value is not valid";
                    } else if key.starts_with("/hotkeys") {
                        self.register_hotkeys();
                        if self.registered.len() < 5 {
                            status = "Saved, but at least one shortcut is invalid or taken";
                        }
                    } else if key == "/behaviour/start_with_windows" {
                        if !win::set_autostart(self.cfg.behaviour.start_with_windows) {
                            status = "Windows refused the change";
                        }
                    } else if key == "/ai/provider" || key == "/appearance/tint" || key == "/appearance/accent" || key == "/appearance/background" {
                        rebuild = true;
                    } else if key == "/prayer/city" || key.starts_with("/online") {
                        self.fetch_online();
                    }
                }
            }
        }
        self.cfg.save();
        self.apply_appearance();
        if rebuild {
            // Rebuild after this callback returns, since it replaces the row that called it.
            let me = self.me.clone();
            later(0, move || {
                if let Some(a) = me.upgrade() {
                    if let Ok(mut a) = a.try_borrow_mut() {
                        a.show_fields();
                    }
                }
            });
        }
        if let Some(s) = &self.settings_ui {
            s.set_status(status.into());
        }
    }
}

fn later(ms: u64, f: impl FnOnce() + 'static) {
    slint::Timer::single_shot(Duration::from_millis(ms), f);
}

fn split(items: &[Item]) -> (Vec<PathBuf>, Vec<String>) {
    let (mut files, mut texts) = (Vec::new(), Vec::new());
    for item in items {
        match item {
            Item::File(p) => files.push(p.clone()),
            Item::Text(t) => texts.push(t.clone()),
        }
    }
    (files, texts)
}

/// "call mum @18:30" -> ("call mum", today or tomorrow at 18:30)
fn split_due(text: &str, now: NaiveDateTime) -> (String, Option<NaiveDateTime>) {
    if let Some((title, time)) = text.rsplit_once('@') {
        if let Ok(t) = chrono::NaiveTime::parse_from_str(time.trim(), "%H:%M") {
            let mut due = now.date().and_time(t);
            if due <= now {
                due += chrono::Duration::days(1);
            }
            if !title.trim().is_empty() {
                return (title.trim().to_string(), Some(due.with_nanosecond(0).unwrap_or(due)));
            }
        }
    }
    (text.to_string(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_times() {
        let now = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let (t, d) = split_due("call mum @18:30", now);
        assert_eq!((t.as_str(), d.unwrap().to_string()), ("call mum", "2026-01-01 18:30:00".to_string()));
        assert_eq!(split_due("x @09:00", now).1.unwrap().day(), 2);
        assert_eq!(split_due("mail a@b.com", now), ("mail a@b.com".to_string(), None));
    }
}
