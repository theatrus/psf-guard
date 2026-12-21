//! The server's HTTP request and response types: server information and
//! database management. The catalog's own types are in
//! `psf_guard_catalog::api`, and remote upload settings are in
//! `psf_guard_sync::remote_upload_settings`.

use psf_guard_sync::remote_upload_settings::{RemoteImageUploadSummary, RemoteImageUploadUpdate};
use psf_stacking::ids::DatabaseId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct ServerInfo {
    pub version: String,
    pub cache_directory: String,
    /// Whether `/api/databases` accepts mutating requests and database sync.
    /// Frontend hides those controls when false.
    pub allow_database_management: bool,
    /// Optional plain-text notice displayed across the application.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub banner: Option<psf_guard_core::config::SiteBannerConfig>,
}

/// Summary of one configured database, returned by `GET /api/databases`.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct DatabaseSummary {
    pub id: DatabaseId,
    pub name: String,
    pub database_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ts_sync: Option<psf_guard_core::ts_sync_settings::Settings>,
    pub image_directories: Vec<String>,
    pub remote_image_upload: RemoteImageUploadSummary,
    /// Operator-configured server-side export destination. When present the
    /// UI offers a server export that runs without database management.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub export_directory: Option<String>,
    /// Where this rig's finished work lives; a WBPP run's masters can be
    /// saved below it. When present the run dialog offers the save.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub process_directory: Option<String>,
    /// Automatic import of new frames, when turned on.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub autoimport: Option<psf_guard_core::db_registry::AutoImportSettings>,
    /// What every import from the image folders leaves out, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scan_rules: Option<psf_guard_core::scan_rules::ScanRules>,
}

/// Body of `POST /api/databases`.
#[derive(Debug, Deserialize)]
pub struct AddDatabaseRequest {
    pub name: String,
    pub db_path: String,
    #[serde(default)]
    pub image_dirs: Vec<String>,
    /// Optional user-supplied slug; if omitted, derived from the path.
    #[serde(default)]
    pub slug: Option<String>,
}

/// Body of `POST /api/databases/create` — create a brand-new Target
/// Scheduler database (vendored schema, user_version 23) and start a
/// background import of the given directories.
#[derive(Debug, Deserialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct CreateDatabaseRequest {
    pub name: String,
    /// Directories of FITS files to import; also become the registry entry's
    /// image_dirs.
    pub image_dirs: Vec<String>,
    /// Where to create the .sqlite file. Defaults to
    /// `<registry dir>/databases/<name-slug>.sqlite`.
    #[serde(default)]
    pub db_path: Option<String>,
    /// Optional user-supplied registry slug; derived from the path if absent.
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub time_gap_days: Option<f64>,
    #[serde(default)]
    pub profile_id: Option<String>,
    /// Queue the separate database quality job after import (default false).
    #[serde(default)]
    pub backfill: Option<bool>,
    /// Let the queued quality job write measured star count and HFR into
    /// imported images' metadata (missing keys only; default true).
    #[serde(default)]
    pub fill_metadata: Option<bool>,
    /// Applied to the first import and saved for subsequent imports.
    #[serde(default)]
    pub scan_rules: Option<psf_guard_core::scan_rules::ScanRules>,
}

/// `POST /api/databases/create` response: the registered database plus the
/// just-started import job's first progress snapshot.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct CreateDatabaseResponse {
    pub database: DatabaseSummary,
    pub import: psf_guard_catalog::import_job::ImportJobProgress,
}

/// Body of `PUT /api/databases/{db_id}`. All fields are optional; absent fields
/// leave the existing value unchanged.
#[derive(Debug, Deserialize, Default)]
pub struct UpdateDatabaseRequest {
    #[serde(default)]
    pub ts_sync: Option<psf_guard_core::ts_sync_settings::Settings>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub db_path: Option<String>,
    #[serde(default)]
    pub image_dirs: Option<Vec<String>>,
    #[serde(default)]
    pub remote_image_upload: Option<RemoteImageUploadUpdate>,
    /// New export directory. `Some("")` clears it; absent leaves it alone.
    #[serde(default)]
    pub export_dir: Option<String>,
    /// New process directory. `Some("")` clears it; absent leaves it alone.
    #[serde(default)]
    pub process_dir: Option<String>,
    /// Replace the automatic import settings. Absent leaves them alone; the
    /// defaults (off) clear them.
    #[serde(default)]
    pub autoimport: Option<psf_guard_core::db_registry::AutoImportSettings>,
    /// Replace the scan rules. Absent leaves them alone; rules that change
    /// nothing clear them. A bad pattern answers 400 and says which.
    #[serde(default)]
    pub scan_rules: Option<psf_guard_core::scan_rules::ScanRules>,
}
