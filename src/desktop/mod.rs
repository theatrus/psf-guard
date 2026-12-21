//! The desktop app: its window and tray, the server and worker it runs on
//! this computer, and their log files.

#[cfg(feature = "tauri")]
pub mod app;
pub mod log;
#[cfg(any(feature = "tauri", test))]
mod server;
#[cfg(feature = "tauri")]
mod worker;
#[cfg(feature = "tauri")]
pub(crate) mod worker_tray;
