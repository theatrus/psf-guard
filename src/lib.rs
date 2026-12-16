pub mod accord_imaging;
pub mod acquisition_context;
pub mod astrobin;
pub mod astrometry;
pub mod auth_registry;
pub mod backup;
pub mod catalog_identity;
pub mod catalog_journal;
pub mod cli;
pub mod color_steps;
pub mod commands;
pub mod config;
pub mod db_registry;
pub mod debug;
pub mod desktop_log;
#[cfg(any(feature = "tauri", test))]
mod desktop_server;
pub mod ephemeris;
pub mod frame_derivatives;
pub mod grading;
pub mod hocus_focus_star_detection;
pub mod image_analysis;
pub mod imported_copies;
pub mod nina_star_detection;
pub mod photometry;
pub mod pixinsight;
pub mod preview_format;
pub mod processing_setups;
pub mod psf_fitting;
pub mod remote_work;
pub mod renamed_lights;
pub mod satellites;
pub mod sequence_analysis;
pub mod server;
pub mod sky_map_install;
pub mod sky_maps;
pub mod spatial_analysis;
pub mod star_contours;
pub mod star_detection;
pub mod studio_documents;
pub mod studio_flow;
pub mod studio_home;
pub mod studio_sources;
pub mod sync_client;
pub mod template_repeats;
pub mod ts_guids;
pub mod ts_sync;
pub mod user_preferences;
pub mod wbpp_output;
pub mod web_step_defaults;
pub use psf_studio_core::verified_download;
pub mod zero_point;

// Main entry points
pub mod cli_main;
#[cfg(feature = "tauri")]
mod desktop_worker;
#[cfg(feature = "tauri")]
pub mod tauri_main;
#[cfg(feature = "tauri")]
mod worker_tray;

#[cfg(test)]
mod test_star_detection;

// Re-export commonly used items
pub use image_analysis::{FitsImage, ImageStatistics};
// The calibration library, master builds and channel stacking, shared with
// PSF Studio; see the crate.
pub use psf_stacking::{
    astrometry_headers, calibration, comet, concurrency, db, directory_tree, models, ts_schema,
    utils,
};
// Shared with PSF Studio; see the crate.
pub use psf_studio_core::{image_io, image_steps, studio, studio_frames};
// The server and the Director native host use this same decision implementation.
pub use psf_guard_director_core as director;
pub use psf_guard_director_interop as director_interop;
pub use psf_guard_director_meta as director_meta;
