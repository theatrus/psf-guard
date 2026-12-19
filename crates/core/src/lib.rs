//! What PSF Guard's server, command line and planner build on: catalogs and
//! the registry, imports, exports, sync, backups, the job line and the host
//! traits. Quality evidence is in `psf-guard-quality` and remote workers in
//! `psf-guard-workers`.

pub mod alert_message;
pub mod alert_settings;
pub mod auth_registry;
pub mod backup_settings;
pub mod cache;
pub mod catalog;
pub mod catalog_identity;
pub mod catalog_journal;
pub mod commands;
pub mod compute;
pub mod config;
pub mod db_registry;
pub mod debug;
pub mod ephemeris;
pub mod exposure_groups;
pub mod file_body;
pub mod flat_history;
pub mod forecast;
pub mod host;
pub mod image_artifacts;
pub mod import_settings;
pub mod job_line;
pub mod job_text;
pub mod machine;
pub mod pixel_window;
pub mod preview_format;
pub mod preview_generation;
pub mod remote_upload_template;
pub mod route_database;
pub mod scan_rules;
pub mod schedule;
pub mod scheduler_connection;
pub mod scoring_defaults;
pub mod server_files;
pub mod shutdown;
pub mod sky_map_install;
pub mod sky_maps;
pub mod sky_preview;
pub mod slug;
pub mod storage;
pub mod ts_sync_settings;
pub mod user_preferences;
pub mod volumes;
pub mod wbpp_options;

/// The PSF Guard release this crate is built for: the `psf-guard`
/// package's version, which backups, workers and uploads report.
pub const VERSION: &str = env!("PSF_GUARD_VERSION");
