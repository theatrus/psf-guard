pub mod cli;
pub mod desktop_log;
#[cfg(any(feature = "tauri", test))]
mod desktop_server;
pub mod server;
pub mod worker;
// The modules below the server, at their old paths; see the crate.
pub use psf_guard_core::{
    acquisition_context, alert_message, alert_settings, astrobin, astrometry, auth_registry,
    backup, cache, catalog, catalog_identity, catalog_journal, comet_targets, commands, config,
    db_registry, debug, ephemeris, exposure_groups, file_body, flat_history, forecast,
    frame_derivatives, frame_stars, grading, host, image_analysis, image_artifacts,
    imported_copies, job_line, nina_metadata, photometry, pixel_window, pixinsight, preview_format,
    preview_generation, processing_setups, quality_merge, remote_audit, remote_mappings,
    remote_upload_response, remote_upload_template, remote_work, renamed_lights, satellites,
    schedule, scheduler_connection, scheduler_sync, scoring_defaults, seiza_install,
    sequence_analysis, server_files, shutdown, sky_map_install, sky_maps, sky_preview, slug,
    spatial_analysis, spatial_scan, star_detection, studio_documents, studio_home, sync_plugin,
    sync_sequence, template_repeats, ts_guids, ts_sync, user_preferences, wbpp_output,
    web_step_defaults, workers, zero_point,
};
pub use psf_studio_core::verified_download;

// Main entry points
pub mod cli_main;
#[cfg(feature = "tauri")]
mod desktop_worker;
#[cfg(feature = "tauri")]
pub mod tauri_main;
#[cfg(feature = "tauri")]
mod worker_tray;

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
