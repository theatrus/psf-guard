//! What the job list reads: every job's state in memory, and the response
//! built from it.

use psf_guard_backup::job::JobStatus as BackupJob;
use psf_guard_calibration::duplicates::DuplicateJobStatus;
use psf_guard_calibration::flat_measure::FlatMeasureStatus;
use psf_guard_calibration::frame_sites::FrameSitesStatus;
use psf_guard_catalog::files::RefreshProgress;
use psf_guard_catalog::quality_backfill::QualityBackfillProgress;
use psf_guard_catalog::reject_removal::RemovalJobStatus;
use psf_guard_core::job_line::catalog::PausableJob;
use psf_guard_installs::catalog_install::CatalogInstallProgress;
use psf_guard_quality::spatial_scan::SpatialScanProgress;
use psf_guard_stack_preview::artifact::ArtifactSearchJob;
use psf_guard_stack_preview::wbpp_run::WbppActivity;
use psf_guard_stack_preview::StackActivity;
use psf_stacking::ids::{DatabaseId, ProjectId, TargetId};
use serde::Serialize;
use serde_json::Value;

use super::row::JobRow;
use crate::previews::PreviewRun;

/// A quality scan's result, for the frame-error note the header shows once
/// the scan ends.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct ScanResult {
    pub errors: usize,
    pub last_error: Option<String>,
    pub target_id: Option<TargetId>,
    pub project_id: Option<ProjectId>,
}

/// One database's state, for the header's effects.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct DatabaseJobs {
    pub id: DatabaseId,
    pub name: String,
    /// Whether work that changes the database's images, metrics or grades
    /// runs. When it turns false, the header refreshes the database's views.
    pub busy: bool,
    /// Whether a quality scan or analysis runs.
    pub scanning: bool,
    pub scan: ScanResult,
}

#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct JobsResponse {
    pub jobs: Vec<JobRow>,
    pub databases: Vec<DatabaseJobs>,
}

/// One database's job state, read from memory.
#[derive(Debug, Clone, Default)]
pub struct DatabaseState {
    pub id: DatabaseId,
    pub name: String,
    /// The catalog refresh under way, if one is.
    pub refresh: Option<RefreshProgress>,
    pub scan: SpatialScanProgress,
    pub backfill: QualityBackfillProgress,
    pub flats: FlatMeasureStatus,
    pub sites: FrameSitesStatus,
    pub duplicates: DuplicateJobStatus,
    pub rejects: RemovalJobStatus,
    pub target_positions: psf_guard_catalog::target_positions::TargetPositionsStatus,
    pub grading: psf_guard_calibration::quality::CalibrationQualityProgress,
    pub health: psf_guard_calibration::health::HealthProgress,
    /// The Calibration page's light header reads: lights read, and lights
    /// to read. `None` when none runs.
    pub header_reads: Option<(usize, usize)>,
    /// Whether what the flat groups feed is being worked out.
    pub flat_use: bool,
    pub upkeep: psf_guard_catalog::catalog_upkeep::UpkeepStatus,
    /// An import that writes, while it runs. A preview is listed with the
    /// previews.
    pub import: Option<psf_guard_catalog::import_job::ImportJobProgress>,
    /// An export into the export folder, while it runs.
    pub export: Option<psf_guard_catalog::export_job::ExportJobProgress>,
    pub pregeneration: psf_guard_catalog::preview_pregeneration::PregenerationStatus,
    /// The jobs a person paused for this database.
    pub paused: Vec<PausableJob>,
}

/// A Target Scheduler sync or import job, as the rows need it.
#[derive(Debug, Clone, Default)]
pub struct TsSyncJob {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub stopping: bool,
    pub automatic: bool,
    pub source_connected: bool,
    pub stage: String,
    pub pages_done: u64,
    pub pages_total: u64,
    pub waiting_for: Option<String>,
    pub error: Option<String>,
}

impl From<psf_guard_sync::ts_sync_run::Job> for TsSyncJob {
    fn from(job: psf_guard_sync::ts_sync_run::Job) -> Self {
        Self {
            id: job.id,
            name: job.name,
            running: job.running,
            stopping: job.stopping,
            automatic: job.automatic,
            source_connected: job.source_connected,
            stage: job.stage,
            pages_done: job.pages_done,
            pages_total: job.pages_total,
            waiting_for: job.waiting_for,
            error: job.error,
        }
    }
}

/// Every job's state, read from memory.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub databases: Vec<DatabaseState>,
    pub stacks: StackActivity,
    pub wbpp: WbppActivity,
    pub transfers: Vec<Value>,
    pub ts_sync: Vec<TsSyncJob>,
    pub backup: Option<BackupJob>,
    pub wbpp_cleanup: psf_guard_stack_preview::wbpp_storage::Status,
    pub catalog_install: Option<CatalogInstallProgress>,
    pub noise_model_download: Option<psf_guard_workers::seiza_install::DownloadProgress>,
    pub sky_map_install: Option<psf_guard_installs::sky_map_admin::InstallProgress>,
    /// RC-Astro license checks under way: which computer, never the result.
    pub license_checks: Vec<psf_guard_workers::workers::license::RunningCheck>,
    pub previews: Vec<PreviewRun>,
    /// Artifact searches in the stack line, with their places while they
    /// wait.
    pub artifact_searches: Vec<(ArtifactSearchJob, Option<usize>)>,
    /// Splits of one-shot-color stacks into channel stacks that run now.
    pub osc_splits: Vec<psf_guard_stack_preview::osc_bands::OscSplitStatus>,
    /// PSF Studio pictures the server prepares or renders, and the ones
    /// that wait.
    pub studio_pictures: Vec<psf_guard_stack_preview::studio_render::StudioRow>,
    /// Peers the director is resending planning to, by name.
    pub planning_pushes: Vec<String>,
    /// Moves of a database's PSF Studio files to another folder, with the
    /// database's id and name.
    pub studio_moves: Vec<(
        DatabaseId,
        String,
        psf_guard_studio_pictures::home_moves::RunningMove,
    )>,
    /// Fused projects being fused, and those that wait for their turn.
    pub fusions: Vec<(
        psf_guard_fusion::model::FusedProjectId,
        String,
        psf_guard_fusion::view::FusionJob,
    )>,
    /// Finished pictures being read or placed, and those that wait.
    pub finished_pictures: Vec<psf_guard_finished_pictures::view::FinishedPictureView>,
    /// The person's work that background jobs wait for, if any runs.
    pub interactive: Option<String>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            databases: Vec::new(),
            stacks: StackActivity {
                schema_version: 1,
                active: Vec::new(),
                scheduled: Vec::new(),
                waiting_reapplies: Vec::new(),
            },
            wbpp: WbppActivity {
                running: Vec::new(),
                queued: Vec::new(),
            },
            transfers: Vec::new(),
            ts_sync: Vec::new(),
            backup: None,
            wbpp_cleanup: Default::default(),
            catalog_install: None,
            noise_model_download: None,
            sky_map_install: None,
            license_checks: Vec::new(),
            previews: Vec::new(),
            artifact_searches: Vec::new(),
            osc_splits: Vec::new(),
            studio_pictures: Vec::new(),
            planning_pushes: Vec::new(),
            studio_moves: Vec::new(),
            fusions: Vec::new(),
            finished_pictures: Vec::new(),
            interactive: None,
        }
    }
}

/// The project of a target in a database, or `None` when it is unknown.
pub type ProjectOf<'a> = &'a dyn Fn(&DatabaseId, TargetId) -> Option<ProjectId>;
