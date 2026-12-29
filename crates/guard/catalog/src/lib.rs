//! One catalog's own state and the work that reads it. The server keeps a
//! `DatabaseContext` for each database it opens, built from these parts:
//! what the catalog knows about its files ([`files`]), finding a frame's
//! file ([`frame_files`]) and the sizes of its frames, for thumbnails
//! ([`frame_shapes`]). The sky coverage map
//! ([`sky_coverage`]) and fixing a target's position from its frames'
//! solves ([`target_position`], and for every target at once,
//! [`target_positions`]) read a catalog through the stack-preview crate's
//! `StackCatalog`. The server supplies what the jobs need through
//! [`host::CatalogHost`].

pub mod alert_settings;
pub mod alerts;
pub mod api;
pub mod autoimport;
pub mod catalog_upkeep;
pub mod export_job;
pub mod files;
pub mod frame_files;
pub mod frame_query;
pub mod frame_shapes;
pub mod host;
pub mod image_artifacts;
pub mod image_previews;
pub mod import_host;
pub mod import_job;
pub mod import_run;
pub mod organization;
pub mod organized;
pub mod planning;
pub mod preview_pregeneration;
pub mod preview_queue;
pub mod project_removal;
pub mod quality_arrival;
pub mod quality_backfill;
pub mod quality_catalog;
pub mod quality_scan_work;
pub mod quality_scans;
pub mod refresh;
pub mod reject_removal;
pub mod routes;
pub mod sky_coverage;
pub mod target_position;
pub mod target_positions;
#[cfg(any(test, feature = "test-support"))]
pub mod test_host;
