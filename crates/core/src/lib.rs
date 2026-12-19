//! What PSF Guard's server, command line and planner build on: catalogs,
//! imports, grading, image analysis, astrometry and the other work below the
//! server. The `psf-guard` crate re-exports each module at its old path.

pub mod alert_message;
pub mod alert_settings;
pub mod astrobin;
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
pub mod host;
pub mod image_artifacts;
pub mod imported_copies;
pub mod job_line;
pub mod pixel_window;
pub mod pixinsight;
pub mod preview_format;
pub mod preview_generation;
pub mod processing_setups;
pub mod remote_audit;
pub mod remote_mappings;
pub mod remote_upload_response;
pub mod remote_upload_template;
pub mod remote_work;
pub mod renamed_lights;
pub mod schedule;
pub mod scheduler_connection;
pub mod scheduler_sync;
pub mod scoring_defaults;
pub mod seiza_install;
pub mod server_files;
pub mod shutdown;
pub mod sky_map_install;
pub mod sky_maps;
pub mod sky_preview;
pub mod slug;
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

/// The PSF Guard release this crate is built for: the `psf-guard`
/// package's version, which backups, workers and uploads report.
pub const VERSION: &str = env!("PSF_GUARD_VERSION");
