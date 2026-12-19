pub mod cli;
pub mod desktop_log;
#[cfg(any(feature = "tauri", test))]
mod desktop_server;
pub mod server;
pub mod worker;

// Main entry points
pub mod cli_main;
#[cfg(feature = "tauri")]
mod desktop_worker;
#[cfg(feature = "tauri")]
pub mod tauri_main;
#[cfg(feature = "tauri")]
mod worker_tray;
