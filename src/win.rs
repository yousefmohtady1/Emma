//! Thin wrappers around the Win32 calls the notch needs.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Foundation::TypedEventHandler;
use windows::Storage::StorageFile;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::MediaPlayer;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::core::{BOOL, PWSTR};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

// ---------- secrets ----------

fn crypt(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if encrypt {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, 0, &mut out).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut out).ok()?;
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Some(result)
    }
}

pub fn protect(secret: &str) -> String {
    if secret.is_empty() {
        return String::new();
    }
    crypt(secret.as_bytes(), true)
        .map(|b| b.iter().map(|x| format!("{x:02x}")).collect())
        .unwrap_or_default()
}

pub fn unprotect(stored: &str) -> Option<String> {
    if stored.is_empty() || !stored.is_ascii() {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..stored.len() / 2).map(|i| u8::from_str_radix(&stored[i * 2..i * 2 + 2], 16).ok()).collect();
    String::from_utf8(crypt(&bytes?, false)?).ok()
}

// ---------- windows ----------

pub fn hwnd(window: &slint::Window) -> Option<HWND> {
    let handle = window.window_handle();
    match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(w) => Some(HWND(w.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Keeps the window out of the taskbar and Alt+Tab and stops it taking focus.
pub fn make_overlay(hwnd: HWND) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(no_frame), 1, 0);
        let _ = ShowWindow(hwnd, SW_HIDE);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let ex = (ex & !(WS_EX_APPWINDOW.0 as isize)) | (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        strip_frame(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

/// The window toolkit puts caption styles back whenever it updates the window, and
/// Windows then paints a title bar over the notch. Refuse both at the source.
unsafe extern "system" fn no_frame(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    const DRAW_CAPTION: u32 = 0x00AE;
    const DRAW_FRAME: u32 = 0x00AF;
    match msg {
        WM_STYLECHANGING if wparam.0 as i32 == GWL_STYLE.0 => {
            let style = &mut *(lparam.0 as *mut STYLESTRUCT);
            style.styleNew = (style.styleNew & !FRAME_STYLES) | WS_POPUP.0;
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        WM_NCPAINT | DRAW_CAPTION | DRAW_FRAME => LRESULT(0),
        // -1 tells Windows to change the active state without repainting the frame.
        WM_NCACTIVATE => DefSubclassProc(hwnd, msg, wparam, LPARAM(-1)),
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

const FRAME_STYLES: u32 = WS_CAPTION.0 | WS_THICKFRAME.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0;

/// With a window region set, Windows draws an old style title bar over a window
/// that still has caption styles, so remove them.
pub fn strip_frame(hwnd: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let frame = FRAME_STYLES as isize;
        if style & frame != 0 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !frame) | WS_POPUP.0 as isize);
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }
}

struct Under {
    rect: (i32, i32, i32, i32),
    found: bool,
}

unsafe extern "system" fn look_under(w: HWND, out: LPARAM) -> BOOL {
    let under = &mut *(out.0 as *mut Under);
    if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || GetWindowTextLengthW(w) == 0 {
        return true.into();
    }
    // Tool windows and click-through overlays are not apps.
    let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
    if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0) != 0 {
        return true.into();
    }
    // Windows on other virtual desktops are visible but cloaked.
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
    if cloaked != 0 {
        return true.into();
    }
    let mut pid = 0;
    GetWindowThreadProcessId(w, Some(&mut pid));
    let mut class = [0u16; 64];
    let n = GetClassNameW(w, &mut class).max(0) as usize;
    if pid == std::process::id() || ["Progman", "WorkerW", "Shell_TrayWnd"].contains(&String::from_utf16_lossy(&class[..n]).as_str()) {
        return true.into();
    }
    let mut r = RECT::default();
    let (x, y, width, height) = under.rect;
    if GetWindowRect(w, &mut r).is_ok() && r.right - r.left > 200 && r.left < x + width && r.right > x && r.top < y + height && r.bottom > y {
        under.found = true;
        return false.into();
    }
    true.into()
}

/// True when another program's window lies under the given screen rectangle.
pub fn window_under(rect: (i32, i32, i32, i32)) -> bool {
    let mut under = Under { rect, found: false };
    unsafe {
        let _ = EnumWindows(Some(look_under), LPARAM(&mut under as *mut _ as isize));
    }
    under.found
}

pub fn bring_to_front(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Finer timers while the notch is moving, so frames are evenly spaced.
pub fn smooth_timers(on: bool) {
    unsafe {
        if on {
            timeBeginPeriod(1);
        } else {
            timeEndPeriod(1);
        }
    }
}

// ---------- players that do not report to Windows ----------

fn process_name(pid: u32) -> String {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().unwrap_or("").to_lowercase()
    }
}

unsafe extern "system" fn find_player(hwnd: HWND, out: LPARAM) -> BOOL {
    let mut title = [0u16; 300];
    let n = GetWindowTextW(hwnd, &mut title).max(0) as usize;
    if n > 0 {
        let title = String::from_utf16_lossy(&title[..n]);
        if title.contains(" - ") {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if process_name(pid) == "anghami.exe" {
                *(out.0 as *mut Option<String>) = Some(title);
                return false.into();
            }
        }
    }
    true.into()
}

/// Anghami writes "Song - Artist" in its window title and tells Windows nothing.
pub fn player_title() -> Option<(String, String)> {
    let mut found: Option<String> = None;
    unsafe {
        let _ = EnumWindows(Some(find_player), LPARAM(&mut found as *mut _ as isize));
    }
    let title = found?;
    let (song, artist) = title.rsplit_once(" - ")?;
    Some((song.trim().to_string(), artist.trim().to_string()))
}

/// Meter of the default speakers, to tell whether something is sounding.
pub struct SoundMeter(Option<IAudioMeterInformation>);

impl SoundMeter {
    pub fn new() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let meter = (|| -> windows::core::Result<IAudioMeterInformation> {
                let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                e.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)
            })();
            Self(meter.ok())
        }
    }

    pub fn audible(&self) -> bool {
        self.0.as_ref().and_then(|m| unsafe { m.GetPeakValue().ok() }).is_some_and(|v| v > 0.001)
    }
}

pub fn media_key(key: VIRTUAL_KEY) {
    let one = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: key, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, time: 0, dwExtraInfo: 0 },
        },
    };
    unsafe {
        SendInput(&[one(false), one(true)], size_of::<INPUT>() as i32);
    }
}

pub fn set_focusable(hwnd: HWND, focusable: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let flag = WS_EX_NOACTIVATE.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, if focusable { ex & !flag } else { ex | flag });
        strip_frame(hwnd);
        if focusable {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub fn foreground() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn give_focus(hwnd: HWND) {
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
}

/// (left, top, width) of the primary monitor in physical pixels.
pub fn monitor() -> (i32, i32, i32) {
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut info);
        let r = info.rcMonitor;
        (r.left, r.top, r.right - r.left)
    }
}

pub fn place(hwnd: HWND, x: i32, y: i32) {
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Only this rectangle of the window is drawn and receives the mouse.
pub fn set_region(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let region = CreateRectRgn(x, y, x + w, y + h);
        SetWindowRgn(hwnd, Some(region), true);
    }
}

pub fn drag_window(hwnd: HWND) {
    unsafe {
        let _ = ReleaseCapture();
        SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
    }
}

// ---------- input ----------

pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

fn down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

pub fn mouse_down() -> bool {
    down(VK_LBUTTON)
}

pub fn modifiers_up() -> bool {
    ![VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].into_iter().any(down)
}

/// Sends Ctrl + letter to the window in front.
pub fn send_ctrl(letter: u8) {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, time: 0, dwExtraInfo: 0 },
        },
    };
    let v = VIRTUAL_KEY(letter as u16);
    let inputs = [key(VK_CONTROL, false), key(v, false), key(v, true), key(VK_CONTROL, true)];
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

// ---------- screen ----------

fn lcd(code: u32, input: &[u8], output: &mut [u8]) -> bool {
    unsafe {
        let Ok(h) = CreateFileW(w!(r"\\.\LCD"), 0xC000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None) else {
            return false;
        };
        let mut returned = 0;
        let ok = DeviceIoControl(
            h,
            code,
            (!input.is_empty()).then_some(input.as_ptr() as *const _),
            input.len() as u32,
            (!output.is_empty()).then_some(output.as_mut_ptr() as *mut _),
            output.len() as u32,
            Some(&mut returned),
            None,
        )
        .is_ok();
        let _ = CloseHandle(h);
        ok
    }
}

/// Brightness of the laptop screen, 0..100. External monitors do not answer.
pub fn brightness() -> Option<u32> {
    // Current policy, then the level on mains power and on battery.
    let mut out = [0u8; 3];
    if !lcd(0x0023_0498, &[], &mut out) {
        return None;
    }
    let on_mains = battery().is_none_or(|b| b.1);
    Some(out[if on_mains { 1 } else { 2 }] as u32)
}

pub fn set_brightness(percent: u32) -> bool {
    let level = percent.min(100) as u8;
    lcd(0x0023_049C, &[3, level, level], &mut [])
}

/// True when Windows apps are set to the light theme.
pub fn light_theme() -> bool {
    let mut value = 1u32;
    let mut size = 4u32;
    unsafe {
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut _ as *mut _),
            Some(&mut size),
        );
        r == ERROR_SUCCESS && value != 0
    }
}

// ---------- system ----------

/// False when another copy is already running.
/// Gives a window the icon stored in the exe, for the taskbar and Alt+Tab.
pub fn set_icon(hwnd: HWND) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        for (size, pixels) in [(ICON_SMALL, 32), (ICON_BIG, 64)] {
            if let Ok(icon) = LoadImageW(Some(module.into()), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, pixels, pixels, LR_SHARED) {
                let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(size as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

pub fn single_instance() -> bool {
    unsafe {
        let handle = CreateMutexW(None, false, w!("Emma.SingleInstance"));
        // The handle stays open on purpose for the life of the process.
        handle.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

pub fn set_autostart(on: bool) -> bool {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = w!("Emma");
    unsafe {
        // Left over from the earlier name.
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, w!("HilalNotch"));
        if on {
            let Ok(exe) = std::env::current_exe() else { return false };
            let value = wide(&format!("\"{}\"", exe.display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(value.as_ptr() as *const _), (value.len() * 2) as u32) == ERROR_SUCCESS
        } else {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name);
            r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND
        }
    }
}

thread_local! {
    /// Kept alive while the adhan plays; only the UI thread uses it.
    static PLAYER: std::cell::RefCell<Option<MediaPlayer>> = const { std::cell::RefCell::new(None) };
}

fn notification_sound() {
    unsafe {
        let _ = PlaySoundW(w!("SystemNotification"), None, SND_ALIAS | SND_ASYNC);
    }
}

fn start_player(path: &str, volume: f64) -> windows::core::Result<MediaPlayer> {
    let player = MediaPlayer::new()?;
    // Decoding errors arrive later, on another thread: still make some noise.
    player.MediaFailed(&TypedEventHandler::new(|_, _| {
        notification_sound();
        Ok(())
    }))?;
    player.SetVolume(volume)?;
    // Not a file:// address: the player cannot find non-ASCII names through one.
    let file = StorageFile::GetFileFromPathAsync(&path.replace('/', "\\").into())?.get()?;
    player.SetSource(&MediaSource::CreateFromStorageFile(&file)?)?;
    player.Play()?;
    Ok(player)
}

/// Plays a sound or video file, or the Windows notification sound when `file` is empty.
/// Returns false, after the notification sound, when the file cannot be played.
pub fn play_sound(file: &str) -> bool {
    let path = file.trim().replace('"', "");
    stop_sound();
    if path.is_empty() {
        notification_sound();
        return true;
    }
    let player = std::path::Path::new(&path).is_file().then(|| start_player(&path, 1.0).ok()).flatten();
    let ok = player.is_some();
    if !ok {
        notification_sound();
    }
    PLAYER.with(|p| *p.borrow_mut() = player);
    ok
}

pub fn stop_sound() {
    if let Some(player) = PLAYER.with(|p| p.borrow_mut().take()) {
        let _ = player.Close();
    }
}

/// Asks for a sound file. Blocks until the dialog closes, so call it from its own thread.
pub fn pick_sound(owner: isize) -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let filter = [
            COMDLG_FILTERSPEC { pszName: w!("Sound files"), pszSpec: w!("*.mp3;*.wav;*.m4a;*.mp4") },
            COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") },
        ];
        dialog.SetFileTypes(&filter).ok()?;
        // Fails when the user cancels.
        dialog.Show((owner != 0).then(|| HWND(owner as *mut _))).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path
    }
}

/// Battery percent and whether the charger is plugged in.
pub fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    (s.BatteryLifePercent <= 100).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

pub fn fullscreen_app() -> bool {
    unsafe {
        matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE || s == QUNS_BUSY)
    }
}

pub fn open(target: &str) {
    let t = wide(target);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "needs a laptop screen; writes the current brightness back"]
    fn brightness_can_be_set() {
        let now = super::brightness().expect("no brightness");
        assert!(super::set_brightness(now));
        assert_eq!(super::brightness(), Some(now));
    }

    #[test]
    #[ignore = "set EMMA_SOUND to a media file; plays it muted"]
    fn sound_file_plays() {
        let path = std::env::var("EMMA_SOUND").expect("EMMA_SOUND");
        let player = super::start_player(&path, 0.0).expect("player");
        player
            .MediaFailed(&windows::Foundation::TypedEventHandler::new(|_, args: windows::core::Ref<'_, windows::Media::Playback::MediaPlayerFailedEventArgs>| {
                if let Some(a) = args.as_ref() {
                    println!("failed: {:?} {:?} {:?}", a.Error(), a.ErrorMessage(), a.ExtendedErrorCode());
                }
                Ok(())
            }))
            .expect("handler");
        let session = player.PlaybackSession().expect("session");
        let mut position = 0;
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            position = session.Position().expect("position").Duration;
            if position > 0 {
                break;
            }
        }
        let length = session.NaturalDuration().expect("length").Duration;
        println!("state {:?}, position {:.1}s of {:.1}s", session.PlaybackState(), position as f64 / 1e7, length as f64 / 1e7);
        assert!(position > 0);
    }

    #[test]
    fn secrets_round_trip() {
        let stored = super::protect("sk-test-123");
        assert!(!stored.is_empty() && !stored.contains("sk-test"));
        assert_eq!(super::unprotect(&stored).as_deref(), Some("sk-test-123"));
        assert_eq!(super::unprotect("zz"), None);
    }
}
