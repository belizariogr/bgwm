pub mod config;
pub mod font_icons;
pub mod hotkeys;
pub mod virtual_desktop;
pub mod window_tracking;

mod active_window;
mod app;
mod logging;
mod process_job;
pub mod settings;
mod single_instance;
pub mod startup;
mod tiling;
mod tray;
mod updater;

pub use single_instance::{SingleInstance, SingleInstanceError};

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    app::run()
}
