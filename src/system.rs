//! Windows features read in the background: media, text recognition, volume, keys, notifications.

use crate::app::Msg;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Storage::Streams::DataReader;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, GetKeyboardLayout, VK_CAPITAL, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK};
use std::time::Instant;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

#[derive(Clone, Default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
    /// Encoded cover image, sent only when the track changes.
    pub art: Option<Vec<u8>>,
}

pub enum MediaCmd {
    Toggle,
    Next,
    Prev,
    Pause,
}

fn read_track(manager: &Manager, last: &mut String) -> windows::core::Result<Track> {
    let session = manager.GetCurrentSession()?;
    let props = session.TryGetMediaPropertiesAsync()?.get()?;
    let timeline = session.GetTimelineProperties()?;
    let playing = session.GetPlaybackInfo()?.PlaybackStatus()? == Playback::Playing;
    let title = props.Title()?.to_string();
    let artist = props.Artist()?.to_string();

    let mut position = timeline.Position()?.Duration as f64 / 1e7;
    let duration = timeline.EndTime()?.Duration as f64 / 1e7;
    if playing {
        // Players report the position now and then; add the time passed since.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let now = now.as_nanos() as i64 / 100 + 116_444_736_000_000_000;
        let passed = (now - timeline.LastUpdatedTime()?.UniversalTime) as f64 / 1e7;
        if (0.0..3600.0).contains(&passed) {
            position += passed;
        }
    }

    let key = format!("{title}\n{artist}");
    let art = if *last != key {
        let bytes = (|| -> windows::core::Result<Vec<u8>> {
            let stream = props.Thumbnail()?.OpenReadAsync()?.get()?;
            let size = stream.Size()?.min(8 * 1024 * 1024) as u32;
            let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
            reader.LoadAsync(size)?.get()?;
            let mut buf = vec![0u8; size as usize];
            reader.ReadBytes(&mut buf)?;
            Ok(buf)
        })();
        // Some players publish the cover a moment after the title; retry until it arrives.
        if bytes.is_ok() {
            *last = key;
        }
        bytes.ok()
    } else {
        None
    };
    Ok(Track { title, artist, position, duration, playing, art })
}

/// Follows a player that only shows the song in its window title.
struct TitlePlayer {
    meter: crate::win::SoundMeter,
    key: String,
    position: f64,
    seen: Instant,
    last_sound: Instant,
}

impl TitlePlayer {
    fn read(&mut self) -> Option<Track> {
        let (title, artist) = crate::win::player_title()?;
        let now = Instant::now();
        let key = format!("{title}\n{artist}");
        if key != self.key {
            self.key = key;
            self.position = 0.0;
            self.last_sound = now;
        }
        if self.meter.audible() {
            self.last_sound = now;
        }
        let playing = now - self.last_sound < Duration::from_secs(3);
        if playing {
            self.position += (now - self.seen).as_secs_f64().min(2.0);
        }
        self.seen = now;
        // The length is unknown, so no progress bar.
        Some(Track { title, artist, position: self.position, duration: 0.0, playing, art: None })
    }
}

pub fn spawn_media(tx: Sender<Msg>) -> Sender<MediaCmd> {
    let (cmd_tx, cmd_rx) = channel::<MediaCmd>();
    std::thread::spawn(move || {
        let now = Instant::now();
        let mut titles = TitlePlayer { meter: crate::win::SoundMeter::new(), key: String::new(), position: 0.0, seen: now, last_sound: now };
        let manager = Manager::RequestAsync().and_then(|o| o.get()).ok();
        let mut last = String::new();
        let mut had = false;
        let mut from_title = false;
        loop {
            match cmd_rx.recv_timeout(Duration::from_millis(1000)) {
                Ok(cmd) => {
                    let session = manager.as_ref().filter(|_| !from_title).and_then(|m| m.GetCurrentSession().ok());
                    if let Some(s) = session {
                        let _ = match cmd {
                            MediaCmd::Toggle => s.TryTogglePlayPauseAsync(),
                            MediaCmd::Next => s.TrySkipNextAsync(),
                            MediaCmd::Prev => s.TrySkipPreviousAsync(),
                            MediaCmd::Pause => s.TryPauseAsync(),
                        }
                        .and_then(|o| o.get());
                    } else {
                        match cmd {
                            MediaCmd::Toggle => crate::win::media_key(VK_MEDIA_PLAY_PAUSE),
                            MediaCmd::Next => crate::win::media_key(VK_MEDIA_NEXT_TRACK),
                            MediaCmd::Prev => crate::win::media_key(VK_MEDIA_PREV_TRACK),
                            // The key toggles, so only press it while something sounds.
                            MediaCmd::Pause if titles.meter.audible() => crate::win::media_key(VK_MEDIA_PLAY_PAUSE),
                            MediaCmd::Pause => {}
                        }
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            let system = manager.as_ref().and_then(|m| read_track(m, &mut last).ok()).filter(|t| !t.title.is_empty());
            // A player that reports to Windows wins while it plays; otherwise look at titles.
            let other = if system.as_ref().is_some_and(|t| t.playing) { None } else { titles.read() };
            from_title = other.as_ref().is_some_and(|t| t.playing) || system.is_none();
            let track = if from_title { other.or(system) } else { system };
            if track.is_some() || had {
                had = track.is_some();
                if tx.send(Msg::Media(track)).is_err() {
                    return;
                }
            }
        }
    });
    cmd_tx
}

/// Text in an image, using the languages installed in Windows. Call from a background thread.
pub fn ocr(width: u32, height: u32, rgba: &[u8]) -> Result<String, String> {
    let run = || -> windows::core::Result<String> {
        let buffer = CryptographicBuffer::CreateFromByteArray(rgba)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Rgba8, width as i32, height as i32)?;
        let result = OcrEngine::TryCreateFromUserProfileLanguages()?.RecognizeAsync(&bitmap)?.get()?;
        let mut lines = Vec::new();
        for line in result.Lines()? {
            lines.push(line.Text()?.to_string());
        }
        Ok(lines.join("\n"))
    };
    run().map_err(|e| format!("Text recognition failed: {}", e.message()))
}

/// (volume percent, muted) of the default speakers.
pub struct Volume(Option<IAudioEndpointVolume>);

impl Volume {
    pub fn new() -> Self {
        let get = || -> windows::core::Result<IAudioEndpointVolume> {
            unsafe {
                let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                e.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)
            }
        };
        Self(get().ok())
    }

    pub fn set(&self, percent: u32) {
        if let Some(v) = self.0.as_ref() {
            unsafe {
                let _ = v.SetMasterVolumeLevelScalar(percent.min(100) as f32 / 100.0, std::ptr::null());
                let _ = v.SetMute(false, std::ptr::null());
            }
        }
    }

    pub fn read(&self) -> Option<(u32, bool)> {
        let v = self.0.as_ref()?;
        unsafe { Some(((v.GetMasterVolumeLevelScalar().ok()? * 100.0).round() as u32, v.GetMute().ok()?.as_bool())) }
    }
}

pub fn caps_lock() -> bool {
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 }
}

/// Keyboard language of the window in front.
pub fn keyboard_language() -> &'static str {
    let layout = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        GetKeyboardLayout(thread).0 as usize
    };
    match layout & 0x3ff {
        0x01 => "Arabic",
        0x09 => "English",
        0x0c => "French",
        0x07 => "German",
        _ => "",
    }
}

#[derive(Clone)]
pub struct Notice {
    pub id: u32,
    pub app: String,
    pub text: String,
}

fn read_notices(listener: &UserNotificationListener) -> windows::core::Result<Vec<Notice>> {
    let mut out = Vec::new();
    for n in listener.GetNotificationsAsync(NotificationKinds::Toast)?.get()? {
        let one = || -> windows::core::Result<Notice> {
            let binding = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
            let mut parts = Vec::new();
            for t in binding.GetTextElements()? {
                parts.push(t.Text()?.to_string());
            }
            Ok(Notice { id: n.Id()?, app: n.AppInfo()?.DisplayInfo()?.DisplayName()?.to_string(), text: parts.join(": ") })
        };
        if let Ok(x) = one() {
            out.push(x);
        }
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out.truncate(20);
    Ok(out)
}

/// Reports notifications, or why Windows does not allow reading them.
pub fn spawn_notices(tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let listener = UserNotificationListener::Current().and_then(|l| {
            let status = l.RequestAccessAsync()?.get()?;
            Ok((l, status))
        });
        let listener = match listener {
            Ok((l, s)) if s == UserNotificationListenerAccessStatus::Allowed => l,
            _ => {
                let _ = tx.send(Msg::Notices(Err("Windows does not allow this app to read notifications.".into())));
                return;
            }
        };
        loop {
            let list = read_notices(&listener).map_err(|e| format!("Cannot read notifications: {}", e.message()));
            let failed = list.is_err();
            if tx.send(Msg::Notices(list)).is_err() || failed {
                return;
            }
            std::thread::sleep(Duration::from_secs(4));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "needs a picture: set HILAL_OCR_IMAGE"]
    fn reads_text_from_a_picture() {
        let path = std::env::var("HILAL_OCR_IMAGE").unwrap();
        let img = image::open(path).unwrap().to_rgba8();
        let text = super::ocr(img.width(), img.height(), img.as_raw()).unwrap();
        println!("{text}");
        assert!(text.contains("Maghrib"));
    }
}
