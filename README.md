# <img src="assets/emma.png" width="28" alt=""> Emma

A notch for Windows 11, written in Rust and Slint. It sits at the top of the screen, opens when you hover over it, and keeps prayer times, a shelf, an AI assistant and everyday tools one move away.

![Emma with the liquid glass theme](docs/screenshots/hero.png)

## Features

- **Prayer times for Egypt**: Egyptian General Authority method, 27 cities or your own coordinates, per-prayer corrections, reminders and an adhan sound file.
- **Ask AI**: a local model through Ollama, or Gemini, Anthropic or any OpenAI-compatible API. Summarize, fix, translate or reply to text selected in any app.
- **Shelf**: collect files and text, drag them out, or paste them all at once.
- **Clipboard history**, **to-do list** with reminders, **notes** and **copy text from the screen** (OCR).
- **Music**: playback controls and synced lyrics.
- **Calendar** (from an iCal link), **focus timer**, **water tracker**, Windows notifications and home widgets.
- **Volume and brightness** sliders, and a small bar when either changes.
- **Out of the way**: shrinks to a thin line over other windows, hides over fullscreen apps, and watches your pointer when idle.

![Pages](docs/screenshots/pages.png)

## Themes

Night, Light, System (follows Windows), Blur and Liquid glass. The two glass themes have an adjustable tint color and strength. The palette button next to the gear cycles through them.

![Themes](docs/screenshots/themes.png)

## Settings

Theme, accent color, shape, size, animation, pages and their order, shortcuts and every feature above.

![Settings](docs/screenshots/settings.png)

## Build

You need Windows 11, [Rust](https://rustup.rs) (MSVC toolchain) and the Visual Studio Build Tools with the C++ workload and a Windows SDK.

```powershell
cargo build --release
```

```powershell
.\target\release\emma.exe
```

Emma runs from the tray. Use its tray icon to open the settings or quit.

### Local AI

Install [Ollama](https://ollama.com), pull a model, then pick it under **Settings > AI**.

```powershell
ollama pull gemma2:2b
```

## Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+Alt+Space` | Ask AI |
| `Ctrl+Alt+H` | Open the shelf |
| `Ctrl+Alt+N` | New note |
| `Ctrl+Alt+T` | Copy text from the screen |
| `Ctrl+Alt+S` | Use the selected text |

All of them can be changed in the settings.

## Your data

- Settings and data stay on your PC, in `%APPDATA%\Emma`.
- API keys are stored encrypted with Windows DPAPI.
- Removing something from the shelf removes the reference only, never your file.
- The network is used only for the AI provider you choose, [LRCLIB](https://lrclib.net) (lyrics), [Open-Meteo](https://open-meteo.com) (weather), [open.er-api.com](https://open.er-api.com) (currency) and your own calendar link.

## Good to know

- This is an early version. Not every feature has been tried by hand yet.
- Blur and liquid glass are a picture of the screen refreshed about once a second, so moving content behind them lags.
- Brightness control works on a laptop screen, not on external monitors.
- The notch appears on the primary monitor.

## For contributors

`PLAN.md` holds the requirements, architecture and current state. `CLAUDE.md` holds the working rules.

```powershell
cargo test
```
