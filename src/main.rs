#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod aurora;
#[cfg(target_os = "windows")]
mod desktop;
#[cfg(target_os = "windows")]
mod displays;
#[cfg(target_os = "windows")]
mod effects;
#[cfg(target_os = "windows")]
mod jellyfish;
#[cfg(target_os = "windows")]
mod parameters;
#[cfg(target_os = "windows")]
mod performance;
#[cfg(target_os = "windows")]
mod playback;
#[cfg(target_os = "windows")]
mod profiling;
#[cfg(target_os = "windows")]
mod renderer;
#[cfg(target_os = "windows")]
mod settings;
#[cfg(target_os = "windows")]
mod settings_ui;
#[cfg(target_os = "windows")]
mod snake_motion;
#[cfg(target_os = "windows")]
mod ui;
#[cfg(target_os = "windows")]
mod widgets;

#[cfg(target_os = "windows")]
fn main() {
    if let Err(error) = ui::run() {
        ui::show_error(None, &error);
    }
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("Live Wallpaper requires Windows.");
}
