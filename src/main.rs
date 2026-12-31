#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod app;
mod backdrop;
mod clipboard;
mod config;
mod dnd;
mod online;
mod prayer;
mod settings;
mod system;
mod win;

slint::include_modules!();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Snapshot runs in debug builds may sit beside a copy that is already running.
    let testing = cfg!(debug_assertions) && std::env::var_os("EMMA_SNAPSHOT").is_some();
    if !win::single_instance() && !testing {
        return Ok(());
    }
    let app = app::start()?;
    slint::run_event_loop_until_quit()?;
    app.borrow_mut().save();
    Ok(())
}
