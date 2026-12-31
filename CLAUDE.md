# Emma

Windows 11 notch app in Rust + Slint. Read `PLAN.md` before changing code: it holds the requirements, architecture, current state and milestones.

## Talking to the user

- Reply in Egyptian Arabic. Code, comments, identifiers and UI text are in English.

## Commands (PowerShell)

```powershell
cargo test
cargo build --release
cargo run
```

If `cargo` is not found: `$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"`.

A running `emma.exe` locks the binary. Stop only the instance you started.

## Rules

- Low RAM and smooth animation are the two priorities. No WebView, no Electron, no async runtime.
- Keep the Slint software renderer; the OpenGL one costs about 100 MB.
- Ask before adding a dependency that noticeably raises size or RAM.
- Keep versions from `Cargo.lock`: Slint 1.19.1, windows 0.61.3, ureq 2.12.1. Check an API against the crate source in `%USERPROFILE%\.cargo\registry\src` when unsure.
- Work one milestone at a time. Report what was run and what was not verified.
- After finishing a milestone, update the "Current state" table in `PLAN.md`.

## Code conventions

- Only the UI thread touches UI and app state. Threads send `Msg` over a channel.
- No `unwrap()` on user data, files, network or Windows calls. A failed feature shows a short message; the app keeps running.
- `unsafe` stays in `win.rs`, `dnd.rs`, `clipboard.rs` and `system.rs`.
- Settings are addressed by JSON pointer. New setting: add it to its `section!` in `config.rs` with a default, then add its `Field` in `settings.rs`.
- Pure logic gets a unit test in the same file.

## Safety of the user's data

- API keys are stored only DPAPI-encrypted and are never logged.
- Never delete or overwrite a file the user put on the shelf. Removing a shelf item removes the reference only.
- Restore the clipboard after using it for "selected text".
- Network calls go only to the configured AI provider, LRCLIB, Open-Meteo, open.er-api.com and the user's iCal link.
