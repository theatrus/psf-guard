//! Each open database: its context, the extractor that finds it, and the work kept per database.

pub mod catalog_jobs;
pub mod catalog_refresh;
pub mod comets;
pub mod database_context;
pub mod exposure_groups;
pub mod extract;
pub mod imported_copies;
pub mod mosaic_scope;
pub mod renamed_lights;
pub mod sync_deletions;
pub mod sync_sequence;
