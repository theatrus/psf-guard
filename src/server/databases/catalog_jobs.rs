//! The catalog jobs of one server: each kind's jobs, one per catalog. They
//! live as long as the server state they work for, so a server started
//! again in the same process, as the desktop app does, starts with none.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::server::databases::database_context::DatabaseContext;
use crate::server::databases::extract::DbContext;
use crate::server::state::AppState;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::job_line::catalog::{CatalogJobs, CatalogWork};
use psf_stacking::ids::DatabaseId;

#[derive(Default)]
pub struct CatalogJobRegistry {
    pub(crate) wbpp_storage:
        CatalogJobs<psf_guard_stack_preview::wbpp_storage::Cleanup<crate::server::state::AppState>>,
    pub(crate) calibration: psf_guard_calibration::host::CalibrationJobs<AppState>,
    pub(crate) catalog: psf_guard_catalog::host::CatalogJobs<AppState>,
    pub(crate) alerts:
        CatalogJobs<psf_guard_catalog::alerts::Alerts<crate::server::state::AppState>>,
    pub(crate) backups: CatalogJobs<crate::server::backup_job::Backups>,
    pub(crate) ts_sync:
        CatalogJobs<psf_guard_sync::ts_sync_run::TsSyncWork<crate::server::state::AppState>>,
    pub(crate) imports: psf_guard_catalog::import_host::ImportJobs<AppState>,
    pub(crate) exports: CatalogJobs<crate::server::export_job::Exports>,
    pub(crate) catalog_refresh:
        CatalogJobs<crate::server::databases::catalog_refresh::CatalogRefresh>,
    pub(crate) pregeneration: CatalogJobs<
        psf_guard_catalog::preview_pregeneration::Pregeneration<crate::server::state::AppState>,
    >,
}

/// The automatic jobs a person can pause from the header. A pause holds the
/// job's automatic work in one catalog until Resume or until the server
/// stops; it is not stored. Work a person asked for, such as a quality scan
/// of one target, still runs.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS,
)]
#[serde(rename_all = "snake_case")]
pub enum PausableJob {
    /// The database-wide quality analysis, which also scans new frames.
    Quality,
    Pregeneration,
    Flats,
    Sites,
}

impl PausableJob {
    pub const ALL: [Self; 4] = [Self::Quality, Self::Pregeneration, Self::Flats, Self::Sites];
}

impl CatalogJobRegistry {
    /// Pause `job` for the database `ctx`. Returns false when it was paused
    /// already.
    pub(crate) fn pause(&self, job: PausableJob, ctx: &DatabaseContext) -> bool {
        fn pause<W: CatalogWork<Key = psf_guard_core::catalog::CatalogKey>>(
            jobs: &CatalogJobs<W>,
            catalog: &psf_guard_core::catalog::CatalogKey,
        ) -> bool {
            jobs.job(catalog).pause()
        }
        let catalog = ctx.key();
        match job {
            PausableJob::Quality => pause(&self.catalog.quality_scans, &catalog),
            PausableJob::Pregeneration => pause(&self.pregeneration, &catalog),
            PausableJob::Flats => pause(&self.calibration.flat_measure, &catalog),
            PausableJob::Sites => pause(&self.calibration.frame_sites, &catalog),
        }
    }

    /// End a pause of `job` for the database `ctx`; the work it held starts.
    /// Returns false when the job was not paused.
    pub(crate) fn resume(
        &self,
        state: &Arc<AppState>,
        job: PausableJob,
        ctx: &DatabaseContext,
    ) -> bool {
        let catalog = ctx.key();
        match job {
            PausableJob::Quality => self.catalog.quality_scans.resume(state, &catalog),
            PausableJob::Pregeneration => self.pregeneration.resume(state, &catalog),
            PausableJob::Flats => self.calibration.flat_measure.resume(state, &catalog),
            PausableJob::Sites => self.calibration.frame_sites.resume(state, &catalog),
        }
    }

    /// Whether `job` is paused for the database `ctx`.
    pub(crate) fn paused(&self, job: PausableJob, ctx: &DatabaseContext) -> bool {
        fn paused<W: CatalogWork<Key = psf_guard_core::catalog::CatalogKey>>(
            jobs: &CatalogJobs<W>,
            catalog: &psf_guard_core::catalog::CatalogKey,
        ) -> bool {
            jobs.existing(catalog).is_some_and(|job| job.is_paused())
        }
        let catalog = ctx.key();
        match job {
            PausableJob::Quality => paused(&self.catalog.quality_scans, &catalog),
            PausableJob::Pregeneration => paused(&self.pregeneration, &catalog),
            PausableJob::Flats => paused(&self.calibration.flat_measure, &catalog),
            PausableJob::Sites => paused(&self.calibration.frame_sites, &catalog),
        }
    }

    /// The jobs paused for the database `ctx`.
    pub(crate) fn paused_jobs(&self, ctx: &DatabaseContext) -> Vec<PausableJob> {
        PausableJob::ALL
            .into_iter()
            .filter(|job| self.paused(*job, ctx))
            .collect()
    }
}

/// `GET /api/db/{db}/jobs/paused`: the jobs a person paused for the
/// database.
pub async fn get_paused(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
) -> Json<ApiResponse<Vec<PausableJob>>> {
    Json(ApiResponse::success(state.jobs.catalogs.paused_jobs(&ctx)))
}

/// `POST /api/db/{db}/jobs/{job}/pause`: pause the job for the database
/// until Resume or until the server stops. Returns false when it was
/// paused already.
pub async fn post_pause(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db_id, job)): Path<(DatabaseId, PausableJob)>,
) -> Json<ApiResponse<bool>> {
    Json(ApiResponse::success(state.jobs.catalogs.pause(job, &ctx)))
}

/// `POST /api/db/{db}/jobs/{job}/resume`: end a pause; the work it held
/// starts. Returns false when the job was not paused.
pub async fn post_resume(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db_id, job)): Path<(DatabaseId, PausableJob)>,
) -> Json<ApiResponse<bool>> {
    Json(ApiResponse::success(
        state.jobs.catalogs.resume(&state, job, &ctx),
    ))
}

#[cfg(test)]
mod tests {
    use crate::server::state::AppState;
    use std::sync::Arc;

    /// A context reaches its server's jobs only once the server started work
    /// for its catalog, and never keeps the server alive.
    #[test]
    fn a_context_links_to_the_server_that_works_for_it() {
        let state = Arc::new(AppState::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        let ctx = state.all_databases().remove(0);
        assert!(ctx.server.server().is_none());
        state.link_contexts(&ctx.key());
        assert!(Arc::ptr_eq(&ctx.server.server().unwrap(), &state));
        drop(state);
        assert!(ctx.server.server().is_none(), "the link is weak");
    }

    /// A pause belongs to the catalog's file: a context built again for
    /// it, with caches of its own and the path spelled another way, finds
    /// every job paused.
    #[test]
    fn a_pause_holds_for_every_context_on_the_file() {
        use super::PausableJob;
        use crate::server::databases::database_context::DatabaseContext;
        let state = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
        let folder = tempfile::tempdir().unwrap();
        let context_on = |path: std::path::PathBuf| {
            let mut ctx =
                DatabaseContext::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
            ctx.database_path = path.to_string_lossy().into_owned();
            ctx
        };
        let first = context_on(folder.path().join("catalog.sqlite"));
        let again = context_on(folder.path().join(".").join("catalog.sqlite"));
        assert!(!Arc::ptr_eq(&first.spatial_metrics, &again.spatial_metrics));
        for job in PausableJob::ALL {
            assert!(state.jobs.catalogs.pause(job, &first), "{job:?}");
            assert!(state.jobs.catalogs.paused(job, &again), "{job:?}");
        }
    }

    /// Each server state has its own jobs: a second server in the same
    /// process starts with none.
    #[test]
    fn each_server_state_has_its_own_catalog_jobs() {
        let first = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
        let second = AppState::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
        first
            .jobs
            .catalogs
            .calibration
            .health
            .job(&psf_guard_core::catalog::CatalogKey::of("catalog.sqlite"));
        assert!(first
            .jobs
            .catalogs
            .calibration
            .health
            .existing(&psf_guard_core::catalog::CatalogKey::of("catalog.sqlite"))
            .is_some());
        assert!(second
            .jobs
            .catalogs
            .calibration
            .health
            .existing(&psf_guard_core::catalog::CatalogKey::of("catalog.sqlite"))
            .is_none());
    }
}
