use crate::sequence_analysis::{
    ImageQualityResult, NormalizedMetrics, ReferenceValues, ScoredSequence, SequenceSummary,
    TargetFilterRollup,
};
use crate::server::state::RefreshStatus;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Clone, PartialEq, ts_rs::TS)]
pub enum ApiRefreshStatus {
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "loading")]
    Loading,
    #[serde(rename = "refreshing")]
    Refreshing,
}

impl From<RefreshStatus> for ApiRefreshStatus {
    fn from(status: RefreshStatus) -> Self {
        match status {
            RefreshStatus::NotNeeded => ApiRefreshStatus::Ready,
            RefreshStatus::InProgressServeStale => ApiRefreshStatus::Refreshing,
            RefreshStatus::InProgressWait => ApiRefreshStatus::Loading,
            RefreshStatus::NeedsRefresh => ApiRefreshStatus::Loading,
        }
    }
}

/// `{"updated": true}`: the change was saved.
#[derive(Debug, Serialize)]
pub struct Updated {
    pub updated: bool,
}

impl Updated {
    pub const YES: Self = Self { updated: true };
}

/// `{"deleted": true}`: the item was deleted.
#[derive(Debug, Serialize)]
pub struct Deleted {
    pub deleted: bool,
}

/// `{"saved": true}`: the settings were saved.
#[derive(Debug, Serialize)]
pub struct Saved {
    pub saved: bool,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct ApiResponse<T> {
    pub success: bool,
    pub data: Option<T>,
    pub error: Option<String>,
    pub status: Option<ApiRefreshStatus>,
    /// Which kind of refusal `error` is, for a page that acts differently
    /// on two refusals with one HTTP status.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub code: Option<ApiErrorCode>,
}

/// A refusal's kind, so a page need not read the message to tell two
/// refusals with one HTTP status apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum ApiErrorCode {
    /// A record changed since the page read it.
    Changed,
    /// The rig's mode, Director or Target Scheduler, does not take the
    /// request.
    RigMode,
}

impl<T> ApiResponse<T> {
    pub fn success(data: T) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
            status: Some(ApiRefreshStatus::Ready),
            code: None,
        }
    }

    pub fn success_with_status(data: T, status: ApiRefreshStatus) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
            status: Some(status),
            code: None,
        }
    }

    pub fn loading() -> Self {
        Self {
            success: true,
            data: None,
            error: None,
            status: Some(ApiRefreshStatus::Loading),
            code: None,
        }
    }

    pub fn error(message: String) -> Self {
        Self {
            success: false,
            data: None,
            error: Some(message),
            status: None,
            code: None,
        }
    }
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "Project")]
pub struct ProjectResponse {
    pub id: i32,
    pub profile_id: String,
    pub profile_name: String,
    pub name: String,
    pub display_name: String, // "Profile -> Project" or just "Project"
    pub description: Option<String>,
    pub has_files: bool,
    pub state: i32,
    pub latest_image_date: Option<i64>,
    /// Target Scheduler's project GUID. Sync copies share it, so the same
    /// value in two databases is one project shot by two rigs.
    pub guid: Option<String>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ProjectOverview")]
pub struct ProjectOverviewResponse {
    pub id: i32,
    pub profile_id: String,
    pub profile_name: String,
    pub name: String,
    pub display_name: String, // "Profile -> Project" or just "Project"
    pub description: Option<String>,
    pub has_files: bool,
    pub state: i32,
    pub target_count: i32,
    pub total_images: i32,
    pub accepted_images: i32,
    pub rejected_images: i32,
    pub pending_images: i32,
    pub total_desired: i32,
    pub files_found: i32,
    pub files_missing: i32,
    pub date_range: DateRange,
    pub filters_used: Vec<String>,
    pub recent_images: Vec<crate::models::RecentImageSummary>,
    /// Target Scheduler's project GUID; the same value in two databases is
    /// one plan shot by two rigs, and the Library shows them as one.
    pub guid: Option<String>,
    /// Target Scheduler flats automation: 0 = off, 1..=7 = after every N
    /// target sessions, 100 = on target completion, 200 = immediate.
    pub flats_handling: i32,
    /// Whether Target Scheduler orders the project's exposures for the best
    /// conditions.
    pub smart_exposure_order: bool,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "Target")]
pub struct TargetResponse {
    pub id: i32,
    pub name: String,
    pub ra: Option<f64>,
    pub dec: Option<f64>,
    pub active: bool,
    pub image_count: i32,
    pub accepted_count: i32,
    pub rejected_count: i32,
    pub has_files: bool,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "TargetNavigation")]
pub struct TargetNavigationResponse {
    pub id: i32,
    pub project_id: i32,
    pub name: String,
    pub active: bool,
    pub has_files: bool,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "TargetOverview")]
pub struct TargetOverviewResponse {
    pub id: i32,
    pub name: String,
    pub ra: Option<f64>,
    pub dec: Option<f64>,
    pub active: bool,
    pub project_id: i32,
    pub project_name: String,
    pub image_count: i32,
    pub accepted_count: i32,
    pub rejected_count: i32,
    pub pending_count: i32,
    pub total_desired: i32,
    pub files_found: i32,
    pub files_missing: i32,
    pub has_files: bool,
    pub date_range: DateRange,
    pub filters_used: Vec<String>,
    pub coordinates_display: Option<String>, // Human-readable RA/Dec
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct DateRange {
    pub earliest: Option<i64>,
    pub latest: Option<i64>,
    pub span_days: Option<i32>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "OverallStats")]
pub struct OverallStatsResponse {
    pub total_projects: i32,
    pub active_projects: i32, // Projects with images
    pub total_targets: i32,
    pub active_targets: i32, // Targets with images
    pub total_images: i32,
    pub accepted_images: i32,
    pub rejected_images: i32,
    pub pending_images: i32,
    pub total_desired: i32,
    pub files_found: i32,
    pub files_missing: i32,
    pub unique_filters: Vec<String>,
    pub date_range: DateRange,
    pub recent_activity: Vec<RecentActivity>,
    /// Where this catalog's nights split, in seconds after 00:00 UTC
    /// ([`crate::server::sky_coverage::night_boundary`]). Images groups by
    /// night here, as calibration and the AstroBin export do.
    pub night_boundary_seconds: i64,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct RecentActivity {
    pub date: i64,
    pub images_added: i32,
    pub images_graded: i32,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "Image")]
pub struct ImageResponse {
    pub id: i32,
    pub exposure_group: Option<crate::server::exposure_groups::ExposureGroup>,
    pub project_id: i32,
    pub project_name: String,
    pub project_display_name: String,
    pub target_id: i32,
    pub target_name: String,
    pub acquired_date: Option<i64>,
    /// The observing night the light belongs to, `YYYY-MM-DD`, split at its
    /// rig's local noon ([`crate::calibration::LightNights`]). Absent for a
    /// light with no capture time, and from the single-image view.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub night: Option<String>,
    pub filter_name: String,
    pub grading_status: i32,
    pub reject_reason: Option<String>,
    #[ts(type = "Record<string, unknown>")]
    pub metadata: serde_json::Value,
    pub filesystem_path: Option<String>,
    /// Calibrated and registered copies of this light, each a view the
    /// detail can switch to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub copies: Vec<ImageCopy>,
    /// The frame's size in pixels, from one header of its camera setup
    /// (see `frame_shapes`), for shaping its thumbnail. Absent until known.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub frame_size: Option<crate::server::frame_shapes::FrameSize>,
}

/// One calibrated or registered copy of a light.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct ImageCopy {
    /// Pass as `copy=` to previews, stars and PSF to view this copy.
    pub uuid: String,
    #[ts(type = "'calibrated' | 'registered'")]
    pub kind: crate::image_io::FrameKind,
    #[ts(type = "string")]
    pub steps: crate::image_io::ProcessingSteps,
    /// "Calibrated + registered".
    pub label: String,
    pub file_name: String,
    /// The light's own file is this copy (no raw frame yet).
    pub primary: bool,
    /// Found on disk. Only the detail view checks; lists leave it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub available: Option<bool>,
}

impl From<&crate::frame_derivatives::DerivativeRecord> for ImageCopy {
    fn from(record: &crate::frame_derivatives::DerivativeRecord) -> Self {
        Self {
            uuid: record.derivative_uuid.clone(),
            kind: record.kind,
            steps: record.steps,
            label: record.steps.label(),
            file_name: record.file_name.clone(),
            primary: record.primary_source,
            available: None,
        }
    }
}

#[derive(Debug, Deserialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct ImageQuery {
    /// Group exposure families across the project’s mosaic panels.
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub mosaic: bool,
    pub project_id: Option<i32>,
    pub target_id: Option<i32>,
    #[ts(optional, type = "'pending' | 'accepted' | 'rejected'")]
    pub status: Option<String>,
    /// Only this filter's frames, matched without regard to case; paging
    /// counts the matching frames only.
    #[serde(default)]
    pub filter_name: Option<String>,
    pub limit: Option<i32>,
    pub offset: Option<i32>,
    /// The view's night split, `rig` or `catalog`, over the `light_nights`
    /// calibration setting.
    #[serde(default)]
    #[ts(optional, type = "'rig' | 'catalog'")]
    pub nights: Option<String>,
}

#[derive(Debug, Deserialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct UpdateGradeRequest {
    #[ts(type = "'pending' | 'accepted' | 'rejected'")]
    pub status: String, // "accepted", "rejected", "pending"
    pub reason: Option<String>,
}

/// One grade assignment inside a batch. Entries may carry different
/// statuses so an undo can restore a mixed selection in one request.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
pub struct BatchGradeEntry {
    pub image_id: i32,
    #[ts(type = "'pending' | 'accepted' | 'rejected'")]
    pub status: String, // "accepted", "rejected", "pending"
    /// Absent in a request: no reason.
    #[ts(optional = nullable)]
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BatchGradeRequest {
    pub updates: Vec<BatchGradeEntry>,
}

/// The grades the batch replaced, so a client can record undo state
/// without fetching every image first.
#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
pub struct BatchGradeResponse {
    pub updated: usize,
    pub previous: Vec<BatchGradeEntry>,
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
pub struct StarDetectionResponse {
    pub detected_stars: usize,
    pub average_hfr: f64,
    pub average_fwhm: f64,
    /// Frame dimensions in pixels, so a client can place stars into
    /// regions (tilt and aberration inspection) without a second lookup.
    #[serde(default)]
    pub width: Option<usize>,
    #[serde(default)]
    pub height: Option<usize>,
    pub stars: Vec<StarInfo>,
    /// Per-region star statistics over the 3×3 grid, computed server-side by
    /// `seiza-stars` so every consumer reads the same numbers the inspector
    /// shows. Defaulted so star caches written before this field deserialize;
    /// the handler recomputes on serve either way.
    #[serde(default)]
    pub cells: Vec<TiltCell>,
    /// ASTAP-style corner-vs-center tilt and curvature verdict, when frame
    /// dimensions are known.
    #[serde(default)]
    pub tilt: Option<TiltSummaryInfo>,
}

/// One 3×3 grid cell's aggregate star statistics, for tilt and aberration
/// inspection. Mirrors `seiza_stars::tilt::CellStats`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct TiltCell {
    pub row: usize,
    pub col: usize,
    pub star_count: usize,
    pub median_hfr: Option<f64>,
    pub median_eccentricity: Option<f64>,
    /// Mean elongation direction in radians over [0, π); axial circular mean.
    pub mean_theta: Option<f64>,
    /// Direction agreement, 0 (random) to 1 (aligned).
    pub theta_coherence: f64,
}

/// One corner's median HFR. `corner` is kebab-case: "top-left" et al.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct TiltCorner {
    #[ts(type = "'top-left' | 'top-right' | 'bottom-left' | 'bottom-right'")]
    pub corner: String,
    pub hfr: Option<f64>,
}

/// The tilt-versus-curvature verdict. Mirrors `seiza_stars::tilt::TiltSummary`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct TiltSummaryInfo {
    pub center_hfr: Option<f64>,
    pub corners: Vec<TiltCorner>,
    pub mean_hfr: Option<f64>,
    /// (worst corner − best corner) / mean HFR, percent.
    pub tilt_percent: Option<f64>,
    /// mean(corners) / center − 1, percent.
    pub curvature_percent: Option<f64>,
    pub worst_corner: Option<String>,
    pub best_corner: Option<String>,
}

impl TiltCell {
    fn from_stats(stats: &seiza_stars::tilt::CellStats) -> Self {
        Self {
            row: stats.row,
            col: stats.col,
            star_count: stats.star_count,
            median_hfr: stats.median_hfr,
            median_eccentricity: stats.median_eccentricity,
            mean_theta: stats.mean_theta,
            theta_coherence: stats.theta_coherence,
        }
    }
}

/// Compute the grid and summary for a detection result. The math belongs to
/// `seiza-stars`; this is only the shape the API speaks.
pub fn tilt_analysis(
    stars: &[StarInfo],
    width: usize,
    height: usize,
) -> (Vec<TiltCell>, TiltSummaryInfo) {
    let tilt_stars: Vec<seiza_stars::tilt::TiltStar> = stars
        .iter()
        .map(|star| seiza_stars::tilt::TiltStar {
            x: star.x,
            y: star.y,
            hfr: star.hfr,
            eccentricity: star.eccentricity,
            theta: star.theta,
        })
        .collect();
    let cells = seiza_stars::tilt::analyze_cells(&tilt_stars, width, height);
    let summary = seiza_stars::tilt::tilt_summary(&cells);
    (
        cells.iter().map(TiltCell::from_stats).collect(),
        TiltSummaryInfo {
            center_hfr: summary.center_hfr,
            corners: summary
                .corners
                .iter()
                .map(|corner| TiltCorner {
                    corner: corner.corner.as_str().to_string(),
                    hfr: corner.hfr,
                })
                .collect(),
            mean_hfr: summary.mean_hfr,
            tilt_percent: summary.tilt_percent,
            curvature_percent: summary.curvature_percent,
            worst_corner: summary
                .worst_corner
                .map(|corner| corner.as_str().to_string()),
            best_corner: summary
                .best_corner
                .map(|corner| corner.as_str().to_string()),
        },
    )
}

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
pub struct StarInfo {
    pub x: f64,
    pub y: f64,
    pub hfr: f64,
    pub fwhm: f64,
    pub brightness: f64,
    pub eccentricity: f64,
    /// PSF orientation in radians (elongation direction), when a PSF model
    /// was fitted. The tilt inspector uses the per-region mean direction to
    /// tell tilt from curvature and astigmatism.
    #[serde(default)]
    pub theta: Option<f64>,
}

#[derive(Debug, Deserialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct PreviewOptions {
    #[ts(optional, type = "'screen' | 'large' | 'original'")]
    pub size: Option<String>, // "screen" or "large"
    pub stretch: Option<bool>,
    pub midtone: Option<f64>,
    pub shadow: Option<f64>,
    pub max_stars: Option<u32>, // Max number of stars to annotate
    /// Render a one-shot-color mosaic in colour instead of luminance.
    ///
    /// On by default — a colour camera's frame should look like what it
    /// recorded. Pass `color=false` for the luminance rendition, which is
    /// what the grader measures. A frame with no `BAYERPAT` has no colour to
    /// show and renders greyscale either way.
    pub color: Option<bool>,
    /// A calibrated or registered copy's uuid, to render it instead of the
    /// light's own file.
    pub copy: Option<String>,
}

/// Pick a calibrated or registered copy of a light instead of its own file.
#[derive(Debug, Default, serde::Deserialize)]
pub struct CopyQuery {
    pub copy: Option<String>,
}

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
    pub banner: Option<crate::config::SiteBannerConfig>,
}

/// Summary of one configured database, returned by `GET /api/databases`.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct DatabaseSummary {
    pub id: String,
    pub name: String,
    pub database_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ts_sync: Option<crate::ts_sync::Settings>,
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
    pub autoimport: Option<crate::db_registry::AutoImportSettings>,
    /// What every import from the image folders leaves out, when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scan_rules: Option<crate::commands::import::scan_rules::ScanRules>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct RemoteImageUploadSummary {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub image_directory: Option<String>,
    pub placement: crate::db_registry::RemoteImageUploadPlacement,
    /// Operator-selected fallback below the receive directory.
    pub directory_template: String,
    /// Effective catalog-derived template, when detection found one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub catalog_directory_template: Option<String>,
    pub directory_template_source: crate::db_registry::RemoteImageUploadTemplateSource,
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
    pub kind: crate::db_registry::RemoteClientKind,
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

impl From<crate::server::rig_plugins::SyncContact> for SyncContactSummary {
    fn from(contact: crate::server::rig_plugins::SyncContact) -> Self {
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
    pub placement: Option<crate::db_registry::RemoteImageUploadPlacement>,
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
    pub directory_template_source: Option<crate::db_registry::RemoteImageUploadTemplateSource>,
    /// Request a fresh catalog/tree match even when the layout settings did
    /// not otherwise change.
    #[serde(default)]
    pub rescan_directory_layout: bool,
}

#[derive(Debug, Serialize)]
pub struct RemoteImageResolution {
    pub image_id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub target_id: i64,
    pub target_name: String,
}

#[derive(Debug, Serialize)]
pub struct RemoteCalibrationResolution {
    pub frame_uuid: String,
    pub rig_uuid: String,
    pub kind: crate::calibration::CalibrationKind,
}

#[derive(Debug, Serialize)]
pub struct RemoteImageUploadResponse {
    pub database_id: String,
    pub filename: String,
    pub bytes: u64,
    pub sha256: String,
    pub already_present: bool,
    pub frame_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<RemoteImageResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration: Option<RemoteCalibrationResolution>,
    pub import: crate::commands::import::ImportOutcome,
}

/// Database-to-database operations exposed by the management UI.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum SchedulerSyncKind {
    /// Telescope → local: structure, captures, and optional image data.
    Pull,
    /// Local → telescope: planning settings only.
    PushPlanning,
    /// Local → telescope: grading state and reject reasons only.
    PushGrades,
}

fn default_true() -> bool {
    true
}

/// Body of `POST /api/databases/{db_id}/sync`. `db_id` is the local working
/// database; `peer_db_id` is the telescope scheduler database.
#[derive(Debug, Clone, Deserialize, Serialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct SchedulerSyncRequest {
    pub peer_db_id: String,
    pub kind: SchedulerSyncKind,
    /// Plan and count without changing either database. Omitted means true:
    /// callers must opt in to a live write.
    #[serde(default = "default_true")]
    #[ts(optional, as = "Option<_>")]
    pub dry_run: bool,
    /// Pull image-data BLOBs. Defaults to true and has no effect on a planning
    /// push.
    #[serde(default)]
    pub with_image_data: Option<bool>,
    /// Optional project-name substring filter.
    #[serde(default)]
    pub project: Option<String>,
    /// Optional target-name substring filter for grade pushes.
    #[serde(default)]
    pub target: Option<String>,
    /// Optional exact source grade for grade pushes.
    #[serde(default)]
    #[ts(optional, type = "'pending' | 'accepted' | 'rejected'")]
    pub status: Option<String>,
    /// When no exact status is selected, send Accepted and Rejected rows but
    /// leave Pending rows alone. Defaults to true.
    #[serde(default = "default_true")]
    #[ts(optional, as = "Option<_>")]
    pub reviewed_only: bool,
}

/// Insert/update counts for one scheduler table.
#[derive(Debug, Clone, Default, Deserialize, Serialize, ts_rs::TS)]
pub struct SchedulerSyncTableCounts {
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub skipped: usize,
    /// Rows deleted because the source catalog deleted their project and
    /// nothing was captured for it in the destination; for exposure
    /// templates, the destination's repeated templates merged into another.
    /// Absent on older responses.
    #[serde(default)]
    pub deleted: usize,
}

impl From<&crate::commands::sync::TableCounts> for SchedulerSyncTableCounts {
    fn from(value: &crate::commands::sync::TableCounts) -> Self {
        Self {
            inserted: value.inserted,
            updated: value.updated,
            unchanged: value.unchanged,
            skipped: value.skipped,
            deleted: value.deleted,
        }
    }
}

/// PSF Guard's calibration library as a full pull carries it.
#[derive(Debug, Clone, Default, Deserialize, Serialize, ts_rs::TS)]
pub struct SchedulerSyncCalibrationCounts {
    /// Calibration frame records.
    pub frames: SchedulerSyncTableCounts,
    /// Their measurements, grades and choices.
    pub grades: SchedulerSyncTableCounts,
    /// Frames the pull sets to Keep out.
    pub kept_out: usize,
    /// Frames the pull sets to Use anyway.
    pub used_anyway: usize,
    /// Frames whose choice the pull clears, leaving their grade to decide.
    pub cleared: usize,
    /// Splits and joins of flat groups the pull sets or resets.
    #[serde(default)]
    pub flat_groups: usize,
    /// Lights whose side of a flat change, or group, the pull sets or
    /// resets.
    #[serde(default)]
    pub flat_lights: usize,
}

/// Grade-push counts. Present only for `push_grades`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, ts_rs::TS)]
pub struct SchedulerSyncGradeCounts {
    pub source_considered: usize,
    pub source_no_guid: usize,
    pub matched: usize,
    pub changed: usize,
    pub unchanged: usize,
    pub unmatched_source: usize,
    pub destination_only: usize,
    pub duplicate_guids: usize,
    pub transitions: std::collections::BTreeMap<String, usize>,
}

/// Result of a database-to-database scheduler sync or dry-run preview.
#[derive(Debug, Clone, Deserialize, Serialize, ts_rs::TS)]
pub struct SchedulerSyncResponse {
    pub kind: SchedulerSyncKind,
    pub dry_run: bool,
    pub source_db_id: String,
    pub destination_db_id: String,
    pub exposuretemplate: SchedulerSyncTableCounts,
    pub project: SchedulerSyncTableCounts,
    pub ruleweight: SchedulerSyncTableCounts,
    pub target: SchedulerSyncTableCounts,
    pub exposureplan: SchedulerSyncTableCounts,
    /// Present only for a full pull.
    pub acquiredimage: Option<SchedulerSyncTableCounts>,
    /// Present only for a full pull with image-data syncing enabled.
    pub imagedata: Option<SchedulerSyncTableCounts>,
    /// Present only for a grade push.
    pub grades: Option<SchedulerSyncGradeCounts>,
    /// Present only for a full pull. A Keep out or Use anyway it carries
    /// changes which frames the destination's masters take.
    #[serde(default)]
    pub calibration: Option<SchedulerSyncCalibrationCounts>,
    pub grade_filled: usize,
    pub grade_preserved: usize,
    /// Local rows (import or upload) recognized as telescope frames and
    /// updated in place rather than duplicated. Absent on older responses.
    #[serde(default)]
    pub adopted: usize,
    pub imagedata_bytes: u64,
    pub total_inserted: usize,
    pub total_updated: usize,
    /// Human-readable per-entity change lines ("update target <guid>",
    /// "grade <guid>: Pending → Rejected"), capped — the tail line says how
    /// many more there are. Empty on responses stored before this field.
    #[serde(default)]
    pub changes: Vec<String>,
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
    pub scan_rules: Option<crate::commands::import::scan_rules::ScanRules>,
}

/// `POST /api/databases/create` response: the registered database plus the
/// just-started import job's first progress snapshot.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct CreateDatabaseResponse {
    pub database: DatabaseSummary,
    pub import: crate::server::import_job::ImportJobProgress,
}

/// Body of `POST /api/db/{db_id}/import` — import FITS folders into an
/// existing database as a background job.
#[derive(Debug, Deserialize, Default, ts_rs::TS)]
#[ts(optional_fields)]
pub struct ImportRequest {
    /// Directories to scan; defaults to the database's configured image_dirs.
    #[serde(default)]
    pub image_dirs: Option<Vec<String>>,
    #[serde(default)]
    pub time_gap_days: Option<f64>,
    #[serde(default)]
    pub profile_id: Option<String>,
    /// Plan + count without writing (the transaction is rolled back). No
    /// quality job is queued afterwards.
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub dry_run: bool,
    /// Queue the separate database quality job after import (default false).
    #[serde(default)]
    pub backfill: Option<bool>,
    /// Let the queued quality job write measured star count and HFR into
    /// imported images' metadata (missing keys only; default true).
    #[serde(default)]
    pub fill_metadata: Option<bool>,
    /// Attach frames to existing targets (name/coordinate match) instead of
    /// synthesizing new structure for them (default true).
    #[serde(default)]
    pub attach_existing: Option<bool>,
    /// Which frame kinds to import: `all` (default), `lights`, or
    /// `calibration`.
    #[serde(default)]
    pub scope: Option<crate::commands::import::ImportScope>,
    /// Leave processing artifacts (integration masters and intermediate
    /// files) out of the catalog (default false).
    #[serde(default)]
    pub skip_processed: Option<bool>,
    /// Take lights from a rig the catalog has not recorded (default false:
    /// they are listed and left out).
    #[serde(default)]
    pub accept_other_rigs: Option<bool>,
    /// Coordinate-match radius in degrees (default 0.5).
    #[serde(default)]
    pub match_radius_deg: Option<f64>,
}

/// Status returned by both the import-start and import-progress endpoints.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ImportStatus")]
pub struct ImportStatusResponse {
    /// POST: whether this request started a new job. GET: whether a job is
    /// currently running.
    pub started: bool,
    pub progress: crate::server::import_job::ImportJobProgress,
}

/// Query for `GET /api/db/{db_id}/export` — stream selected lights as a
/// store-mode zip laid out `<target>/LIGHT/<filter>/...` (rejects excluded).
#[derive(Debug, Deserialize, Default)]
pub struct ExportQuery {
    #[serde(default)]
    pub project_id: Option<i32>,
    #[serde(default)]
    pub target_id: Option<i32>,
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
    pub layout: crate::commands::export::ExportLayout,
    /// `reference` streams only the WBPP runner scripts, which name the
    /// frames where they are, instead of the frames; anything else streams
    /// the frames. Needs the WBPP layout.
    #[serde(default)]
    pub placement: Option<crate::commands::export::Placement>,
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
    pub wbpp_quality: Option<crate::commands::export::wbpp::WbppQuality>,
    #[serde(default)]
    pub wbpp_fast_integration: Option<crate::commands::export::wbpp::WbppFastIntegration>,
    #[serde(default)]
    pub wbpp_drizzle: Option<crate::commands::export::wbpp::WbppDrizzle>,
    #[serde(default)]
    pub wbpp_autocrop: Option<bool>,
    #[serde(default)]
    pub wbpp_rejection: Option<crate::commands::export::wbpp::WbppRejection>,
}

impl ExportQuery {
    pub fn wbpp_options(&self) -> crate::commands::export::wbpp::WbppOptions {
        let defaults = crate::commands::export::wbpp::WbppOptions::default();
        crate::commands::export::wbpp::WbppOptions {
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
    pub project_id: Option<i32>,
    #[serde(default)]
    pub target_id: Option<i32>,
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
    pub layout: crate::commands::export::ExportLayout,
    /// Hardlink instead of copy (instant, no extra disk on the same
    /// filesystem; automatically falls back to copy). Default true. Older
    /// spelling of `placement`, which wins when both are given.
    #[serde(default)]
    pub link: Option<bool>,
    /// How the frames land: copy, hardlink, reflink, symlink, or reference
    /// (place nothing; the WBPP runner names the originals).
    #[serde(default)]
    pub placement: Option<crate::commands::export::Placement>,
    /// The WBPP settings the runner passes. Absent means the defaults.
    #[serde(default)]
    pub wbpp: Option<crate::commands::export::wbpp::WbppOptions>,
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
    pub project_id: Option<i32>,
    #[serde(default)]
    pub target_id: Option<i32>,
    #[serde(default)]
    pub include_pending: bool,
    /// Export the lights without calibration frames, for someone who
    /// calibrates with their own masters.
    #[serde(default)]
    pub exclude_calibration: bool,
    #[serde(default)]
    pub filter_name: Option<String>,
    #[serde(default)]
    pub layout: crate::commands::export::ExportLayout,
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
    pub placement: Option<crate::commands::export::Placement>,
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
    pub wbpp: Option<crate::commands::export::wbpp::WbppOptions>,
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

/// Body of `PUT /api/db/{db_id}/projects/{project_id}`. An unknown field is
/// refused by name, so a misspelt setting is not answered as updated.
#[derive(Debug, Deserialize, Default, ts_rs::TS)]
#[serde(deny_unknown_fields)]
#[ts(rename = "ProjectSchedulerUpdate", optional_fields)]
pub struct UpdateProjectRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub state: Option<i32>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub minimum_time: Option<i32>,
    #[serde(default)]
    pub minimum_altitude: Option<f64>,
    #[serde(default)]
    pub maximum_altitude: Option<f64>,
    #[serde(default)]
    pub use_custom_horizon: Option<bool>,
    #[serde(default)]
    pub horizon_offset: Option<f64>,
    #[serde(default)]
    pub meridian_window: Option<i32>,
    #[serde(default)]
    pub filter_switch_frequency: Option<i32>,
    #[serde(default)]
    pub dither_every: Option<i32>,
    #[serde(default)]
    pub enable_grader: Option<bool>,
    #[serde(default)]
    pub is_mosaic: Option<bool>,
    /// Target Scheduler flats automation: 0 = off, 1..=7 = after every N
    /// target sessions, 100 = on target completion, 200 = immediate.
    #[serde(default)]
    pub flats_handling: Option<i32>,
    /// Let Target Scheduler order the project's exposures for the best
    /// conditions.
    #[serde(default)]
    pub smart_exposure_order: Option<bool>,
}

/// Body of `PUT /api/db/{db_id}/targets/{target_id}` — rename and/or move a
/// target to another project (same profile).
#[derive(Debug, Deserialize, Default, ts_rs::TS)]
#[ts(rename = "TargetSchedulerUpdate", optional_fields)]
pub struct UpdateTargetRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub project_id: Option<i32>,
    #[serde(default)]
    pub active: Option<bool>,
    #[serde(default)]
    pub ra_hours: Option<f64>,
    #[serde(default)]
    pub dec_degrees: Option<f64>,
    #[serde(default)]
    pub epoch_code: Option<i32>,
    #[serde(default)]
    pub rotation: Option<f64>,
    #[serde(default)]
    pub roi: Option<f64>,
}

/// Body of `POST /api/db/{db_id}/projects/{project_id}/merge`.
#[derive(Debug, Deserialize)]
pub struct MergeProjectRequest {
    pub into_project_id: i32,
}

/// Result of a merge: how much moved.
#[derive(Debug, Serialize)]
pub struct MergeProjectResponse {
    pub targets_moved: usize,
    pub images_moved: usize,
}

/// Body of `PUT /api/databases/{db_id}`. All fields are optional; absent fields
/// leave the existing value unchanged.
#[derive(Debug, Deserialize, Default)]
pub struct UpdateDatabaseRequest {
    #[serde(default)]
    pub ts_sync: Option<crate::ts_sync::Settings>,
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
    pub autoimport: Option<crate::db_registry::AutoImportSettings>,
    /// Replace the scan rules. Absent leaves them alone; rules that change
    /// nothing clear them. A bad pattern answers 400 and says which.
    #[serde(default)]
    pub scan_rules: Option<crate::commands::import::scan_rules::ScanRules>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct FileCheckResponse {
    pub images_checked: usize,
    pub files_found: usize,
    pub files_missing: usize,
    pub check_time_ms: u128,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct DirectoryTreeResponse {
    pub total_files: usize,
    pub unique_filenames: usize,
    pub total_directories: usize,
    pub age_seconds: u64,
    pub build_time_ms: u128,
    pub root_directory: String,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "CacheRefreshProgress")]
pub struct CacheRefreshProgressResponse {
    pub is_refreshing: bool,
    pub stage: String,
    pub progress_percentage: f32,
    pub elapsed_seconds: Option<u64>,
    pub directories_total: usize,
    pub directories_processed: usize,
    pub current_directory_name: Option<String>,
    pub files_scanned: usize,
    pub projects_total: usize,
    pub projects_processed: usize,
    pub current_project_name: Option<String>,
    pub targets_total: usize,
    pub targets_processed: usize,
    pub files_found: usize,
    pub files_missing: usize,
    /// Started on its own (the cache expired, or the server started), not
    /// by a person's Refresh. False while idle.
    pub automatic: bool,
}

#[derive(Debug, Serialize)]
pub struct TargetFilterStats {
    pub filter_name: String,
    pub desired: i32,
    pub acquired: i32,
    pub accepted: i32,
    pub completion_percentage: f64, // accepted / desired * 100
}

#[derive(Debug, Serialize)]
pub struct MissingFileInfo {
    pub filename: String,
    pub image_id: i32,
    pub project_name: String,
    pub target_name: String,
    pub filter_name: Option<String>,
    pub acquired_date: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct FileStatusResponse {
    pub project_id: i32,
    pub project_name: String,
    pub total_images: usize,
    pub files_found: usize,
    pub files_missing: usize,
    pub missing_files: Vec<MissingFileInfo>,
    pub cache_hit_rate: u32,
    pub optimistic_assumption: bool, // true if we assumed files exist due to low hit rate
}

/// Which projects `GET /db/{db}/projects` and `/projects/overview` list.
#[derive(Debug, Default, Deserialize)]
pub struct ProjectListQuery {
    /// List only projects with captured frames. Without it, every project
    /// is listed, including active projects that have no frames yet.
    #[serde(default)]
    pub with_frames: bool,
}

// Sequence analysis request/response types

#[derive(Debug, Default, Deserialize, ts_rs::TS)]
#[ts(rename = "SequenceAnalysisRequest", optional_fields)]
pub struct SequenceAnalysisQuery {
    /// Analyze one target. Exactly one scope must be supplied.
    pub target_id: Option<i32>,
    /// Analyze every target with images in one project. This lets grid views
    /// load quality results in one request instead of one request per card.
    pub project_id: Option<i32>,
    /// Analyze every target/filter group in this database. Scores remain
    /// relative to their own target/filter sequence; this does not start a
    /// FITS quality scan.
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub all_projects: bool,
    pub filter_name: Option<String>,
    pub session_gap_minutes: Option<u64>,
    pub weight_star_count: Option<f64>,
    pub weight_hfr: Option<f64>,
    pub weight_eccentricity: Option<f64>,
    pub weight_snr: Option<f64>,
    pub weight_background: Option<f64>,
    pub weight_spatial: Option<f64>,
    pub weight_pointing: Option<f64>,
    /// How hard event evidence hits the score, as a multiplier on the
    /// built-in penalty: 0 ignores it, 1 (default) keeps the calibrated
    /// behavior, up to 2 deepens it.
    pub penalty_satellite: Option<f64>,
    pub penalty_pointing: Option<f64>,
    pub penalty_temporal: Option<f64>,
    /// How hard an HFR above, or a star count below, the sequence's good
    /// frames marks a frame down: 0 not at all, 1 (default) the calibrated
    /// tolerance band, up to 2 a band half as wide.
    pub penalty_hfr_rise: Option<f64>,
    pub penalty_star_loss: Option<f64>,
    /// Absolute reject limits: recommend rejection when measured HFR
    /// exceeds this value or the star count falls below it. Absent (the
    /// default) or non-positive disables the check.
    pub hfr_reject_above: Option<f64>,
    pub star_count_reject_below: Option<f64>,
    /// Which measurement of stars and HFR to prefer: `scan` (PSF Guard's
    /// quality scan, the default) or `capture` (N.I.N.A.'s recorded values).
    pub star_source: Option<crate::sequence_analysis::StarSource>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct SequenceAnalysisResponse {
    pub sequences: Vec<ScoredSequenceResponse>,
    pub target_filter_rollups: Vec<TargetFilterRollupResponse>,
}

/// Request body for starting a spatial (occlusion) metrics scan.
#[derive(Debug, Deserialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct SpatialScanRequest {
    pub target_id: i32,
    pub filter_name: Option<String>,
    /// Recompute all cached quality evidence, including satellite predictions.
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub force: bool,
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub force_spatial: bool,
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub force_astrometry: bool,
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub force_satellites: bool,
    /// Write measured star count and HFR into imported images' metadata
    /// (missing keys only; default true).
    #[serde(default)]
    pub fill_metadata: Option<bool>,
}

/// Scoring overrides (penalty scales and absolute reject limits) for
/// endpoints that score without the full sequence query (the per-image
/// quality context). Same semantics as the matching fields on
/// [`SequenceAnalysisQuery`], which converts into this via
/// [`SequenceAnalysisQuery::scoring_overrides`] so both endpoints apply
/// overrides through one method.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(rename = "PenaltyScaleParams", optional_fields)]
pub struct ScoringOverrideQuery {
    pub penalty_satellite: Option<f64>,
    pub penalty_pointing: Option<f64>,
    pub penalty_temporal: Option<f64>,
    pub penalty_hfr_rise: Option<f64>,
    pub penalty_star_loss: Option<f64>,
    pub hfr_reject_above: Option<f64>,
    pub star_count_reject_below: Option<f64>,
    pub star_source: Option<crate::sequence_analysis::StarSource>,
}

impl ScoringOverrideQuery {
    /// Apply the supplied overrides onto a config; absent fields keep the
    /// calibrated defaults.
    pub fn apply_to(&self, config: &mut crate::sequence_analysis::SequenceAnalyzerConfig) {
        if let Some(scale) = self.penalty_satellite {
            config.penalty_scales.satellite = scale;
        }
        if let Some(scale) = self.penalty_pointing {
            config.penalty_scales.pointing = scale;
        }
        if let Some(scale) = self.penalty_temporal {
            config.penalty_scales.temporal = scale;
        }
        if let Some(scale) = self.penalty_hfr_rise {
            config.penalty_scales.hfr_rise = scale;
        }
        if let Some(scale) = self.penalty_star_loss {
            config.penalty_scales.star_loss = scale;
        }
        if self.hfr_reject_above.is_some() {
            config.hfr_reject_above = self.hfr_reject_above;
        }
        if self.star_count_reject_below.is_some() {
            config.star_count_reject_below = self.star_count_reject_below;
        }
        if let Some(source) = self.star_source {
            config.star_source = source;
        }
    }
}

impl SequenceAnalysisQuery {
    /// The query's scoring overrides as the shared application type, so a
    /// field added to one struct without the other fails to compile here.
    pub fn scoring_overrides(&self) -> ScoringOverrideQuery {
        ScoringOverrideQuery {
            penalty_satellite: self.penalty_satellite,
            penalty_pointing: self.penalty_pointing,
            penalty_temporal: self.penalty_temporal,
            penalty_hfr_rise: self.penalty_hfr_rise,
            penalty_star_loss: self.penalty_star_loss,
            hfr_reject_above: self.hfr_reject_above,
            star_count_reject_below: self.star_count_reject_below,
            star_source: self.star_source,
        }
    }
}

/// Optional target/filter scope for the quality-scan status endpoint.
#[derive(Debug, Deserialize, Default, ts_rs::TS)]
#[ts(rename = "SpatialScanStatusRequest")]
#[ts(optional_fields)]
pub struct SpatialScanStatusQuery {
    pub target_id: Option<i32>,
    pub filter_name: Option<String>,
}

/// Cached pixel-quality work left in a target/filter scope.
#[derive(Debug, Serialize, ts_rs::TS)]
pub struct QualityScanScopeStatus {
    pub target_id: i32,
    pub filter_name: Option<String>,
    pub total_frames: usize,
    pub pending_frames: usize,
    pub new_frames: usize,
    pub outdated_frames: usize,
    pub needs_analysis: bool,
}

/// Status returned by both the scan-start and scan-progress endpoints.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "SpatialScanStatus")]
pub struct SpatialScanStatusResponse {
    /// POST: whether this request started a new scan. GET: whether a scan is
    /// currently running.
    pub started: bool,
    pub progress: crate::server::spatial_scan::SpatialScanProgress,
    /// Total number of images with cached spatial metrics in this database.
    pub cached_count: usize,
    /// Work left in the requested target/filter scope. GET only.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scope: Option<QualityScanScopeStatus>,
}

#[derive(Debug, Deserialize, Default, ts_rs::TS)]
#[ts(optional_fields)]
pub struct QualityBackfillRequest {
    /// Recompute cached star, background, photometry, and pointing evidence.
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub force: bool,
    /// Write measured star count and HFR into imported images' metadata
    /// (missing keys only; default true).
    #[serde(default)]
    pub fill_metadata: Option<bool>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "QualityBackfillStatus")]
pub struct QualityBackfillStatusResponse {
    pub started: bool,
    pub progress: crate::server::quality_backfill::QualityBackfillProgress,
    /// Frames arriving by sync, upload or auto-import are analyzed too.
    pub analyze_new_frames: bool,
    /// A person paused the analysis: it resumes at Resume or the next
    /// start.
    pub paused: bool,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ScoredSequence")]
pub struct ScoredSequenceResponse {
    pub target_id: i32,
    pub target_name: String,
    pub filter_name: String,
    pub session_start: Option<i64>,
    pub session_end: Option<i64>,
    pub image_count: usize,
    pub reference_values: ReferenceValues,
    pub images: Vec<ImageQualityResult>,
    pub summary: SequenceSummary,
}

impl From<ScoredSequence> for ScoredSequenceResponse {
    fn from(sequence: ScoredSequence) -> Self {
        Self {
            target_id: sequence.target_id,
            target_name: sequence.target_name,
            filter_name: sequence.filter_name,
            session_start: sequence.session_start,
            session_end: sequence.session_end,
            image_count: sequence.image_count,
            reference_values: sequence.reference_values,
            images: sequence.images,
            summary: sequence.summary,
        }
    }
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "TargetFilterScore")]
pub struct TargetFilterScoreResponse {
    pub image_id: i32,
    pub quality_score: f64,
    pub normalized_metrics: NormalizedMetrics,
    pub details: Option<String>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "TargetFilterRollup")]
pub struct TargetFilterRollupResponse {
    pub target_id: i32,
    pub target_name: String,
    pub filter_name: String,
    pub session_start: Option<i64>,
    pub session_end: Option<i64>,
    pub image_count: usize,
    pub unavailable_image_count: usize,
    pub images: Vec<TargetFilterScoreResponse>,
    pub summary: SequenceSummary,
}

impl From<TargetFilterRollup> for TargetFilterRollupResponse {
    fn from(rollup: TargetFilterRollup) -> Self {
        let sequence = rollup.sequence;
        Self {
            target_id: sequence.target_id,
            target_name: sequence.target_name,
            filter_name: sequence.filter_name,
            session_start: sequence.session_start,
            session_end: sequence.session_end,
            image_count: sequence.image_count,
            unavailable_image_count: rollup.unavailable_image_count,
            images: sequence
                .images
                .into_iter()
                .map(|image| TargetFilterScoreResponse {
                    image_id: image.image_id,
                    quality_score: image.quality_score,
                    normalized_metrics: image.normalized_metrics,
                    details: image.details,
                })
                .collect(),
            summary: sequence.summary,
        }
    }
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "ImageQualityResponse")]
pub struct ImageQualityContextResponse {
    pub image_id: i32,
    pub quality: Option<ImageQualityResult>,
    pub sequence_target_id: Option<i32>,
    pub sequence_filter_name: Option<String>,
    pub sequence_image_count: Option<usize>,
    pub reference_values: Option<ReferenceValues>,
}
