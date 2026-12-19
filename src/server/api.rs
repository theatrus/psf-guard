//! The server's HTTP request and response types: server information,
//! database management, remote uploads, sync previews and exports. The
//! catalog's own types are in `psf_guard_catalog::api`.

use psf_guard_sync::scheduler_sync::SchedulerSyncResponse;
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
    pub id: String,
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

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct RemoteImageUploadSummary {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub image_directory: Option<String>,
    pub placement: psf_guard_core::db_registry::RemoteImageUploadPlacement,
    /// Operator-selected fallback below the receive directory.
    pub directory_template: String,
    /// Effective catalog-derived template, when detection found one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub catalog_directory_template: Option<String>,
    pub directory_template_source: psf_guard_core::db_registry::RemoteImageUploadTemplateSource,
    pub directory_template_samples: usize,
    pub token_configured: bool,
    /// The single remote API key is set, apart from any paired client.
    pub key_configured: bool,
    /// Paired Sync plugins may sync.
    pub sync_enabled: bool,
    /// Paired PSF Guard servers, and clients using the remote API key, may
    /// sync.
    pub peer_sync_enabled: bool,
    /// Paired clients, for the Settings lists and per-client revocation.
    #[serde(default)]
    pub clients: Vec<RemoteClientSummary>,
    /// The last request made with the remote API key, which belongs to no
    /// paired client.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub key_contact: Option<SyncContactSummary>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct RemoteClientSummary {
    pub client_uuid: String,
    pub name: String,
    pub paired_at: i64,
    /// `plugin` for the N.I.N.A. Sync plugin, `peer` for another PSF Guard.
    pub kind: psf_guard_core::db_registry::RemoteClientKind,
    /// The client's last Sync request since contacts were first recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_contact: Option<SyncContactSummary>,
}

/// A client's last Sync request, as Settings shows it.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct SyncContactSummary {
    /// Unix seconds.
    pub at: i64,
    /// The plugin version it reported; `None` when it sent none: a Sync
    /// plugin older than the version header, or another PSF Guard.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    pub capabilities: Vec<String>,
    /// The client writes new projects into its own N.I.N.A. profile.
    /// Otherwise the server places them before sending.
    pub places_new_projects: bool,
}

impl From<psf_guard_sync::sync_plugin::SyncContact> for SyncContactSummary {
    fn from(contact: psf_guard_sync::sync_plugin::SyncContact) -> Self {
        Self {
            places_new_projects: contact.places_new_projects(),
            at: contact.at,
            version: contact.version,
            capabilities: contact.capabilities,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteImageUploadUpdate {
    pub enabled: bool,
    #[serde(default)]
    pub image_directory: Option<String>,
    /// Plaintext is accepted only by this management-gated settings route and
    /// is immediately replaced by its salted SHA-256 digest in the registry.
    #[serde(default)]
    pub token: Option<String>,
    /// Opt this database into the remote scheduler sync protocol. Separate
    /// from `enabled` so a key can grant image upload without granting sync,
    /// or the reverse. Absent means "leave the stored setting alone".
    #[serde(default)]
    pub sync_enabled: Option<bool>,
    /// The same grant for paired PSF Guard servers and the remote API key.
    /// Absent means "leave the stored setting alone".
    #[serde(default)]
    pub peer_sync_enabled: Option<bool>,
    /// Remove the single remote API key. Paired clients keep working.
    /// Ignored when `token` sets a new key in the same request.
    #[serde(default)]
    pub clear_token: bool,
    /// Optional so older management clients leave the stored layout alone.
    #[serde(default)]
    pub placement: Option<psf_guard_core::db_registry::RemoteImageUploadPlacement>,
    /// The layout to use. Ignored when `directory_template_source` is
    /// `catalog`: the catalog match stays and the stored fallback is left
    /// alone.
    #[serde(default)]
    pub directory_template: Option<String>,
    /// `preset` says the person chose `directory_template` as the layout:
    /// when it changes what is in force it replaces a catalog match, and a
    /// scan in the same save cannot override it (an explicit
    /// `rescan_directory_layout` can, being the later wish). `catalog` says
    /// the catalog match stays and the template, if any, is ignored. Omitted
    /// (older clients) keeps the pre-0.9.3 reading: the template counts as a
    /// choice only when it differs from the stored fallback, so a client
    /// echoing the fallback changes nothing, and on the save that first
    /// selects the catalog tree the first detection still decides.
    #[serde(default)]
    pub directory_template_source:
        Option<psf_guard_core::db_registry::RemoteImageUploadTemplateSource>,
    /// Request a fresh catalog/tree match even when the layout settings did
    /// not otherwise change.
    #[serde(default)]
    pub rescan_directory_layout: bool,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct SchedulerSyncPreviewResponse {
    pub preview_id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub result: SchedulerSyncResponse,
}

/// One entry of `GET /api/databases/{db_id}/sync/previews`: every unexpired
/// staged transfer for that catalog, wherever it was created — the UI's own
/// preview flow or a remote client's push.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct SchedulerSyncPreviewListEntry {
    pub preview_id: String,
    /// Operation kind label: "pull", "push_planning", or "push_grades".
    pub kind: String,
    /// The peer that produced the staged rows — a configured peer database
    /// id for UI transfers, or the remote catalog id a plugin sent.
    pub source: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub result: SchedulerSyncResponse,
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

/// Query for `GET /api/db/{db_id}/export` — stream selected lights as a
/// store-mode zip laid out `<target>/LIGHT/<filter>/...` (rejects excluded).
#[derive(Debug, Deserialize, Default)]
pub struct ExportQuery {
    #[serde(default)]
    pub project_id: Option<psf_stacking::ids::ProjectId>,
    #[serde(default)]
    pub target_id: Option<psf_stacking::ids::TargetId>,
    #[serde(default)]
    pub include_pending: bool,
    /// Export the lights without calibration frames, for someone who
    /// calibrates with their own masters.
    #[serde(default)]
    pub exclude_calibration: bool,
    /// Restrict to one filter name (exact, case-insensitive).
    #[serde(default)]
    pub filter_name: Option<String>,
    /// How the destination tree is arranged.
    #[serde(default)]
    pub layout: psf_stacking::hosted::ExportLayout,
    /// `reference` streams only the WBPP runner scripts, which name the
    /// frames where they are, instead of the frames; anything else streams
    /// the frames. Needs the WBPP layout.
    #[serde(default)]
    pub placement: Option<psf_guard_import::commands::export::Placement>,
    /// For a referenced export: the folder the runner names frames below,
    /// as the server sees it. Absent, the frames' common parent.
    #[serde(default)]
    pub local_root: Option<String>,
    /// For a referenced export: that same folder as the machine running
    /// PixInsight sees it, when that is not the server.
    #[serde(default)]
    pub remote_root: Option<String>,
    /// The WBPP settings the runner passes, one query parameter each since a
    /// query string carries no nesting. Absent means the defaults.
    #[serde(default)]
    pub wbpp_quality: Option<psf_guard_core::wbpp_options::WbppQuality>,
    #[serde(default)]
    pub wbpp_fast_integration: Option<psf_guard_core::wbpp_options::WbppFastIntegration>,
    #[serde(default)]
    pub wbpp_drizzle: Option<psf_guard_core::wbpp_options::WbppDrizzle>,
    #[serde(default)]
    pub wbpp_autocrop: Option<bool>,
    #[serde(default)]
    pub wbpp_rejection: Option<psf_guard_core::wbpp_options::WbppRejection>,
}

impl ExportQuery {
    pub fn wbpp_options(&self) -> psf_guard_core::wbpp_options::WbppOptions {
        let defaults = psf_guard_core::wbpp_options::WbppOptions::default();
        psf_guard_core::wbpp_options::WbppOptions {
            quality: self.wbpp_quality.unwrap_or(defaults.quality),
            fast_integration: self
                .wbpp_fast_integration
                .unwrap_or(defaults.fast_integration),
            drizzle: self.wbpp_drizzle.unwrap_or(defaults.drizzle),
            autocrop: self.wbpp_autocrop,
            rejection: self.wbpp_rejection,
        }
    }
}

/// Body of `POST /api/db/{db_id}/export/local` — place the selected lights
/// into a folder on the SERVER's filesystem (desktop/Tauri mode, where the
/// server is the user's own machine). Management-gated: on a remote server
/// this writes to arbitrary paths.
#[derive(Debug, Deserialize)]
pub struct LocalExportRequest {
    /// Destination folder (absolute path on the server machine).
    pub dest: String,
    #[serde(default)]
    pub project_id: Option<psf_stacking::ids::ProjectId>,
    #[serde(default)]
    pub target_id: Option<psf_stacking::ids::TargetId>,
    #[serde(default)]
    pub include_pending: bool,
    /// Export the lights without calibration frames, for someone who
    /// calibrates with their own masters.
    #[serde(default)]
    pub exclude_calibration: bool,
    #[serde(default)]
    pub filter_name: Option<String>,
    /// How the destination tree is arranged.
    #[serde(default)]
    pub layout: psf_stacking::hosted::ExportLayout,
    /// Hardlink instead of copy (instant, no extra disk on the same
    /// filesystem; automatically falls back to copy). Default true. Older
    /// spelling of `placement`, which wins when both are given.
    #[serde(default)]
    pub link: Option<bool>,
    /// How the frames land: copy, hardlink, reflink, symlink, or reference
    /// (place nothing; the WBPP runner names the originals).
    #[serde(default)]
    pub placement: Option<psf_guard_import::commands::export::Placement>,
    /// The WBPP settings the runner passes. Absent means the defaults.
    #[serde(default)]
    pub wbpp: Option<psf_guard_core::wbpp_options::WbppOptions>,
    /// For a referenced export: the folder the runner names frames below,
    /// as this machine sees it. Absent, the frames' common parent.
    #[serde(default)]
    pub local_root: Option<String>,
    /// For a referenced export: that same folder as the machine running
    /// PixInsight sees it, when that is not this machine.
    #[serde(default)]
    pub remote_root: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

/// Body of `POST /api/db/{db_id}/export/server` — run the export into the
/// operator-configured export directory as a background job. There is no
/// destination field: consent to write was given when the directory was
/// configured, which is what lets this route skip the management grant.
#[derive(Debug, Deserialize)]
pub struct ServerExportRequest {
    #[serde(default)]
    pub project_id: Option<psf_stacking::ids::ProjectId>,
    #[serde(default)]
    pub target_id: Option<psf_stacking::ids::TargetId>,
    #[serde(default)]
    pub include_pending: bool,
    /// Export the lights without calibration frames, for someone who
    /// calibrates with their own masters.
    #[serde(default)]
    pub exclude_calibration: bool,
    #[serde(default)]
    pub filter_name: Option<String>,
    #[serde(default)]
    pub layout: psf_stacking::hosted::ExportLayout,
    /// Folder created below the configured directory, so repeated exports
    /// of different scopes do not interleave. Sanitized to one path
    /// component; empty or absent exports into the directory itself.
    #[serde(default)]
    pub subdirectory: Option<String>,
    /// Display label for the progress line ("project Bubble").
    #[serde(default)]
    pub scope_label: Option<String>,
    /// How the frames land. Default reflink: a clone where the filesystem
    /// can, a copy elsewhere. Symlink points the tree at the originals;
    /// reference places nothing and names them in the WBPP runner.
    #[serde(default)]
    pub placement: Option<psf_guard_import::commands::export::Placement>,
    /// For a referenced export: the folder the runner names frames below,
    /// as the server sees it. Absent, the frames' common parent.
    #[serde(default)]
    pub local_root: Option<String>,
    /// For a referenced export: that same folder as the machine running
    /// PixInsight sees it, when that is not the server.
    #[serde(default)]
    pub remote_root: Option<String>,
    /// The WBPP settings the runner passes. Absent means the defaults.
    #[serde(default)]
    pub wbpp: Option<psf_guard_core::wbpp_options::WbppOptions>,
}

/// Response of both methods on `/api/db/{db_id}/export/server`. On POST,
/// `started` says whether THIS request began the job; on GET it mirrors
/// `progress.running`.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ExportStatus")]
pub struct ExportStatusResponse {
    pub started: bool,
    pub progress: crate::server::export_job::ExportJobProgress,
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
