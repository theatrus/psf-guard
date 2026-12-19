//! What PSF Guard's server, command line and planner build on: catalogs,
//! imports, grading, image analysis, astrometry and the other work below the
//! server. The `psf-guard` crate re-exports each module at its old path.

pub mod acquisition_context;
pub mod alert_message;
pub mod alert_settings;
pub mod astrobin;
pub mod astrometry;
pub mod auth_registry;
pub mod backup;
pub mod cache;
pub mod catalog;
pub mod catalog_identity;
pub mod catalog_journal;
pub mod comet_targets;
pub mod commands;
pub mod config;
pub mod db_registry;
pub mod debug;
pub mod ephemeris;
pub mod exposure_groups;
pub mod file_body;
pub mod flat_history;
pub mod forecast;
pub mod frame_derivatives;
pub mod frame_stars;
pub mod grading;
pub mod host;
pub mod image_analysis;
pub mod image_artifacts;
pub mod imported_copies;
pub mod job_line;
pub mod nina_metadata;
pub mod photometry;
pub mod pixel_window;
pub mod pixinsight;
pub mod preview_format;
pub mod preview_generation;
pub mod processing_setups;
pub mod quality_merge;
pub mod remote_audit;
pub mod remote_mappings;
pub mod remote_upload_response;
pub mod remote_upload_template;
pub mod remote_work;
pub mod renamed_lights;
pub mod satellites;
pub mod schedule;
pub mod scheduler_connection;
pub mod scheduler_sync;
pub mod scoring_defaults;
pub mod seiza_install;
pub mod sequence_analysis;
pub mod server_files;
pub mod shutdown;
pub mod sky_map_install;
pub mod sky_maps;
pub mod sky_preview;
pub mod slug;
pub mod spatial_analysis;
pub mod spatial_scan;
pub mod star_detection;
pub mod studio_documents;
pub mod studio_home;
pub mod sync_plugin;
pub mod sync_sequence;
pub mod template_repeats;
pub mod ts_guids;
pub mod ts_sync;
pub mod user_preferences;
pub mod wbpp_output;
pub mod web_step_defaults;
pub mod workers;
pub mod zero_point;
pub use psf_studio_core::verified_download;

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

/// The PSF Guard release this crate is built for: the `psf-guard`
/// package's version, which backups, workers and uploads report.
pub const VERSION: &str = env!("PSF_GUARD_VERSION");
