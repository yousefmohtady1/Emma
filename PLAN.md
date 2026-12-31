# Emma: implementation plan

## ملخص بالعربي

- برنامج notch لويندوز زي [Nusa](https://nusalabs.app)، باسم وشكل خاص بينا (`Emma`، والاسم ممكن يتغير).
- مكتوب بـ Rust و Slint من غير WebView. الأولوية: أنيميشن ناعم ورام قليل.
- الواجهة إنجليزي. الصلاة بتوقيت مصر. الـ AI يشتغل بـ Ollama المحلي أو بـ API.
- الـ shelf: تحط حاجات، تسحبها بإيدك، وزرار يحط كل حاجة مرة واحدة.
- كل خواص Nusa (المجانية والمدفوعة) من غير أي قفل، وكل حاجة ليها إعداد.
- التنفيذ على 6 مراحل (M0 لـ M5). كل مرحلة ليها معيار قبول، ومتعديش للي بعدها قبل ما يتحقق.

## 1. Current state (2026-12-31)

Toolchain installed (Rust 1.101.0 MSVC, VS 2022 Build Tools). Code for M0-M5 is written; `cargo test` and `cargo build --release` pass.
Release build: 13.7 MB, idle 33 MB working set (7 MB private), about 0.4% of one core.

**Verified**
- Unit tests (8); earlier: streamed reply from `gemma2:2b`, model list, OCR of a screenshot.
- Design v2: every page captured; chat keeps earlier turns and the model remembers them.
- No title bar over the window; a posted click on the gear opens Settings in front.
- Thin line when a window lies under the notch; eyes when resting; clean close animation.
- Anghami song title and artist are read from its window title.
- Prayer times for Cairo match the Egyptian method reference to the minute (31 Dec 2026).

**Themes and levels (v3)**
- App name is Emma (`emma.exe`, `%APPDATA%\Emma`, copied once from `HilalNotch`).
- Themes night, light, system, blur, liquid glass; tint color and strength. Blur and glass are a CPU picture of the screen (`backdrop.rs`), refreshed about every 0.8 s open and 2 s resting; the notch hides from capture for that instant only.
- Volume and brightness sliders on Home, and a bar in the resting notch when either changes. Brightness uses `\\.\LCD`, laptop screen only.
- A window subclass refuses caption styles, so Windows cannot paint a title bar.

- Settings is our own frameless window (title bar, controls, theme and glass shared with the notch). Logo in `assets/`; `build.rs` embeds `emma.ico` with the SDK's `rc.exe`, no extra crate.

**Design v2 notes**
- Window 660x460; notch 520 wide, height follows the page; black with `#8ab4ff` accent.
- Anghami reports nothing to Windows: title from the window, "playing" from the speaker meter, position estimated, controls sent as media keys (unverified), no cover art.

**Not verified (needs a person at the machine)**
- Hover open/close feel, animation smoothness, click-through beside the notch.
- Drag in, drag out, "Drag all", "Paste all", clipboard history, password-manager exclusion.
- Hotkeys, selected text, screen OCR flow, typing in the notch and focus return.
- Music, lyrics, floating lyrics, volume / Caps Lock / language overlays, notifications.
- Tray menu, autostart, adhan sound and prayer alerts, fullscreen hiding.
- Gemini, Anthropic and OpenAI-compatible providers (no key tried).
- Google calendar link.

**Not built**
- Multi-monitor choice (primary monitor only).

Debug builds: `EMMA_SNAPSHOT=<folder>` saves a picture of each page and quits.

## 2. Requirements

Decided by the user:

1. A Windows notch app like Nusa, including every free and paid feature.
2. Rust. Good animation and low RAM both matter. UI is Slint (no WebView).
3. UI language: English. User content and AI answers may be Arabic.
4. Prayer times for Egypt.
5. AI works with the local Ollama models and also through an API.
6. Shelf: the user puts items in, drags them out by hand, and has one button that places everything at once.
7. Custom settings for everything.

Machine: Windows 11, Ryzen 5 PRO 5650U (integrated graphics), 15 GB RAM. Ollama models present: `gemma2:2b` (1.6 GB, use as default) and `gemma4:e2b` (4.6 GB, slower on this CPU).

Out of scope: licensing, payments, accounts, telemetry.

## 3. Architecture

- One process. The UI thread owns all state (`Rc<RefCell<App>>` in `app.rs`).
- Background threads (AI, lyrics, weather, calendar, media, notifications) never touch the UI. They send a `Msg` enum over `std::sync::mpsc`.
- One `slint::Timer` at 50 ms drains messages and reads hotkey, tray and cursor events. Slower work (clipboard, reminders, clock) runs every Nth tick. Use `try_borrow_mut`, because OLE drag runs a modal loop that re-enters the timer.
- Nothing changes a UI property unless the value changed, so an idle notch is not redrawn.
- Data lives in `%APPDATA%\Emma`: `config.json`, `data.json`, `clips\*.png`.

### Files

| File | Contents |
|---|---|
| `main.rs` | `mod` lines, single instance (named mutex), create `App`, run event loop |
| `app.rs` | state, timer tick, `cmd` dispatch, building rows for each page |
| `settings.rs` | settings window: sections and `Field` rows, apply changes |
| `win.rs` | HWND setup, position, window region, focus, cursor, SendInput, DPAPI, autostart, sounds, battery, fullscreen |
| `dnd.rs` | `IDropTarget`, `IDataObject`, `IDropSource` |
| `clipboard.rs` | change detection, read/write text, image, `CF_HDROP` |
| `system.rs` | media session thread, OCR, volume, Caps Lock, keyboard layout, notifications |
| `config.rs`, `prayer.rs`, `ai.rs`, `online.rs` | drafted |

### Window behaviour

- The `Notch` window is a fixed transparent 660x460, centred at the top of the chosen monitor. Only the rectangle inside it animates. The window itself is never resized during an animation.
- `SetWindowRgn` limits the window to the visible notch so clicks elsewhere reach other apps. On expand, set the large region **before** the animation; on collapse, set the small region **after** it ends.
- Styles: `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`. Remove `NOACTIVATE` and take focus only on pages with a text field (`ai`, `tasks`, `notes`, `water`), then give focus back on close.
- Open and close from cursor position (`GetCursorPos`) with the configured delays, not from Slint hover. Do not auto-close while dragging, while text is being typed, or while an AI answer is streaming.

### UI contract (`ui/app.slint`)

- Rust sets: `tabs`, `page`, `heading`, `rows`, `actions`, `empty`, `has-input`, `placeholder`, `answer`, `cards`, `days`, `month`, pill texts, media properties.
- UI calls `cmd(name, id)` and `submit(text)`.
- Command names used by the UI: `tab:<page>`, `settings`, `close`, `activate`, `remove`, `extra`, `drag`, `drag-all`, `month` (id -1/1), `media-prev`, `media-toggle`, `media-next`, `floating`. `actions` buttons may add any others.
- Page ids are in `config::PAGES`. A new page is added there first.
- Settings: each `Field.key` is a JSON pointer such as `/prayer/city`, applied with `Config::set`. `kind` is `header`, `bool`, `text`, `secret`, `choice` or `button`.

### Functions the drafted code already expects

- `win::unprotect(&str) -> Option<String>` (used by `ai.rs`), with `win::protect(&str) -> String`: DPAPI, hex encoded. `None` for empty or unreadable input.

## 4. Feature specification

| Feature | How |
|---|---|
| Prayer | `prayer::times`; list page, next-prayer pill, reminder N minutes before, adhan sound (mp3/wav via `mciSendStringW`), pause media, manual per-prayer offsets |
| Shelf | drop files and text in; drag one out; "Drag all" (one data object); "Paste all" (join texts, paste; then paste files as `CF_HDROP`) |
| Clipboard history | `GetClipboardSequenceNumber`; skip entries marked `ExcludeClipboardContentFromMonitorProcessing` or `CanIncludeInClipboardHistory = 0` |
| Ask AI | provider and model from settings, streamed, follow-ups keep history, list Ollama models from `/api/tags` |
| Translate | action on the AI page, target language from `ai.translate_to` |
| Selected text (Ctrl+Alt+S) | wait for keys up, send Ctrl+C, read, restore clipboard; actions Summarize, Fix, Translate, Reply, Replace |
| Quick math and currency | on submit: `online::currency_query` / `online::sum` before calling the model |
| Task from a sentence | ask the model for JSON `{title, due}`; on invalid JSON add the sentence as a plain task |
| To-do, reminders | `data.tasks`; reminder once, shown in the pill with a sound |
| Calendar | month grid plus Google secret iCal link (read only), event reminders |
| Notes (Ctrl+Alt+N) | list and editor; AI actions Summarize, Fix, Checklist, Translate |
| Focus (Pomodoro) | focus, short and long breaks, rounds, minutes today |
| Water | add a cup, daily goal, reminder interval, reset each day |
| Widgets | Weather, Next prayer, World clock, Moon, Focus today, Battery, Countdown, Week, Water; three slots on Home |
| Music | Windows media session: title, artist, art, progress, prev/play/next |
| Lyrics | LRCLIB, current and next line, floating window draggable anywhere |
| OCR (Ctrl+Alt+T) | launch `ms-screenclip:`, wait for the new clipboard image, `Windows.Media.Ocr`, copy the text |
| Overlays | volume, Caps Lock, keyboard language shown in the pill |
| Notifications, Today | `UserNotificationListener`; Today page lists notifications and this week's events |
| Appearance | classic / floating / glass, colors, sizes, radius, animation time, bounce |
| Behaviour | hover or click, delays, clock and date, 24h, hide in fullscreen, autostart, page order and visibility, hotkeys |

Hotkeys: ask `ctrl+alt+space`, notes `ctrl+alt+n`, OCR `ctrl+alt+t`, selected `ctrl+alt+s`, shelf `ctrl+alt+h`. All editable.

### Known risks

- `UserNotificationListener` may refuse an app without package identity. Try it; if refused, show that on the Today page and tell the user.
- Renderer: software only. femtovg (OpenGL) measured 147 MB on this machine against 33 MB. Do not switch back without asking.
- Drag and drop needs `RevokeDragDrop` on winit's own target before `RegisterDragDrop`.

## 5. Milestones

Do them in order. A milestone is done when `cargo test` and `cargo build --release` pass **and** its checks were performed on the running app.

### M0: it builds
Install the C++ tools. Declare the drafted modules in `main.rs`, add a minimal `win.rs` with `protect`/`unprotect`, fix compile errors.
Accept: `cargo test` passes all drafted tests.

### M1: the notch
`win.rs` window setup, `app.rs` tick and dispatch, hover open/close, tray (Settings, Quit), Home and Prayer pages.
Accept: opens and closes smoothly; clicks beside the notch reach the app behind; today's Cairo times are within 3 minutes of an official source; an Arabic string renders correctly; RAM is recorded (target under 80 MB idle).

### M2: shelf and clipboard
`dnd.rs`, `clipboard.rs`, both pages.
Accept: drop a file and a text from other apps; drag each into Explorer and Notepad; "Drag all" and "Paste all" work; a password-manager copy is not stored.

### M3: AI
Ask AI page, hotkeys, translate, selected text, quick math, settings for providers.
Accept: a streamed answer from `gemma2:2b`; a clear message when Ollama is off or a key is missing; each API provider the user has a key for is tried once (list the untried ones).

### M4: settings and daily tools
Full settings window, to-do, notes, calendar, focus, water, widgets, autostart.
Accept: every setting takes effect without a restart or says it needs one; data survives a restart.

### M5: system features
Music, lyrics, floating lyrics, OCR, overlays, notifications, Today page.
Accept: each checked with a real player and a real screen capture; anything Windows refuses is listed for the user.
