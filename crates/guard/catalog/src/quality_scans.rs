//! Quality scans and the database-wide quality analysis, run on one thread
//! per catalog (see [`psf_guard_core::job_line::catalog`]).
//!
//! A person's scan of one target and the analysis share the database's
//! scanner, so both wait in one queue per catalog. Scans a person requested
//! run first, in the order requested, at `Interactive` priority. The
//! analysis then scans its targets one at a time at `Background` priority,
//! and steps aside between frames for a person's work elsewhere. When a
//! person requests a scan while an analysis target is being scanned, that
//! scan stops at its next frame, keeps what it measured, and its target
//! goes back to the front of the analysis.
//!
//! A pause holds the analysis, and with it the scans of new frames; the
//! target being scanned goes back to the front. A person's scans still run.
//!
//! The runner gathers the frames that need computing (see
//! [`crate::quality_scan_work::scan_target`]), so a request only checks that
//! its target exists, and returns at once.

use psf_stacking::ids::TargetId;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use std::marker::PhantomData;

use serde::Deserialize;

use crate::host::CatalogHost;
use crate::quality_backfill;
use crate::quality_catalog::QualityCatalog;
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_guard_quality::spatial_scan;
use psf_stacking::concurrency::{Priority, Stop};

/// Request body for starting a spatial (occlusion) metrics scan.
#[derive(Debug, Deserialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct SpatialScanRequest {
    pub target_id: TargetId,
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

/// Quality scans as a job with one runner per catalog.
pub struct QualityScans<H>(PhantomData<fn() -> H>);

type Job<H> = CatalogJob<QualityScans<H>>;

/// A scan a person requested.
pub struct PersonScan {
    ctx: Arc<dyn QualityCatalog>,
    request: SpatialScanRequest,
    /// Satellite elements are fetched for a scan a person requested.
    runtime: tokio::runtime::Handle,
}

/// The database-wide analysis: the targets it has left to scan.
pub struct Analysis {
    ctx: Arc<dyn QualityCatalog>,
    targets: VecDeque<TargetId>,
    force: bool,
    fill_metadata: bool,
    runtime: tokio::runtime::Handle,
}

/// What waits to be scanned in one catalog.
#[derive(Default)]
pub struct Queue {
    /// Scans people requested, oldest first.
    scans: VecDeque<PersonScan>,
    /// The analysis, while it has targets left or has not finished.
    analysis: Option<Analysis>,
    /// Whether the item running is one of the analysis's target scans.
    analysis_running: bool,
    /// The database of the item running, to finish its progress when the
    /// runner thread fails.
    running_ctx: Option<Arc<dyn QualityCatalog>>,
}

/// One item for the runner thread.
/// One target of a database's analysis: whether to measure it again, and
/// whether to fill missing frame metadata.
pub struct AnalysisTarget {
    ctx: Arc<dyn QualityCatalog>,
    target_id: TargetId,
    force: bool,
    fill_metadata: bool,
    runtime: tokio::runtime::Handle,
}

pub enum Item {
    Scan(PersonScan),
    Target(AnalysisTarget),
    /// The analysis scanned its last target.
    AnalysisDone(Arc<dyn QualityCatalog>),
}

impl<H: CatalogHost> CatalogWork for QualityScans<H> {
    type Host = H;
    type Key = psf_guard_core::catalog::CatalogKey;
    type Queue = Queue;
    type Status = ();
    type Item = Item;
    const RUNNER: &'static str = "quality-scan";
    /// Each scan registers its own shutdown hold, labelled with its target
    /// and database: shutdown waits for the frames in hand and the save of
    /// what was measured.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = None;

    fn next(
        _: &H,
        _: &psf_guard_core::catalog::CatalogKey,
        queue: &mut Queue,
        _: Instant,
    ) -> Step<Item> {
        if let Some(step) = next_person_scan(queue) {
            return step;
        }
        let Some(analysis) = &mut queue.analysis else {
            queue.analysis_running = false;
            queue.running_ctx = None;
            return Step::Exit;
        };
        queue.running_ctx = Some(Arc::clone(&analysis.ctx));
        match analysis.targets.pop_front() {
            Some(target_id) => {
                queue.analysis_running = true;
                Step::Run(Item::Target(AnalysisTarget {
                    ctx: Arc::clone(&analysis.ctx),
                    target_id,
                    force: analysis.force,
                    fill_metadata: analysis.fill_metadata,
                    runtime: analysis.runtime.clone(),
                }))
            }
            None => {
                queue.analysis_running = false;
                let done = queue.analysis.take().expect("the analysis is queued");
                Step::Run(Item::AnalysisDone(done.ctx))
            }
        }
    }

    fn run(
        state: &Arc<H>,
        _: &psf_guard_core::catalog::CatalogKey,
        job: &Job<H>,
        item: Item,
        stop: &Stop,
    ) {
        match item {
            Item::Scan(scan) => run_person_scan(state, scan, stop),
            Item::Target(target) => run_analysis_target(state, job, target, stop),
            Item::AnalysisDone(ctx) => {
                quality_backfill::finish(ctx.quality_backfill());
                // Scores changed under the remembered stacks; refresh them.
                state.refresh_automatic_stacks(
                    &ctx.catalog().id,
                    psf_guard_stack_preview::automatic::RefreshReason::Arrival,
                );
                // New measurements can turn frames bad: check the alerts.
                state.note_catalog_change(&ctx.catalog().id);
                tracing::info!("Database quality work finished for db={}", ctx.catalog().id);
            }
        }
        job.queue().running_ctx = None;
    }

    fn has_work(queue: &Queue) -> bool {
        !queue.scans.is_empty() || queue.analysis.is_some()
    }

    /// A pause holds the analysis; a person's scans still run.
    fn next_while_paused(
        _: &H,
        _: &psf_guard_core::catalog::CatalogKey,
        queue: &mut Queue,
        _: Instant,
    ) -> Step<Item> {
        next_person_scan(queue).unwrap_or_else(|| {
            queue.analysis_running = false;
            queue.running_ctx = None;
            Step::Exit
        })
    }

    fn has_work_while_paused(queue: &Queue) -> bool {
        !queue.scans.is_empty()
    }

    /// A pause stops an analysis target, not a person's scan.
    fn pause_stops(queue: &Queue) -> bool {
        queue.analysis_running
    }

    /// Finish the progress the failed thread left running: the item it ran,
    /// the queued scans shown as preparing, and the analysis, whose targets
    /// left are dropped.
    fn runner_failed(queue: &mut Queue, _: &mut ()) {
        if let Some(ctx) = queue.running_ctx.take() {
            spatial_scan::end_preparing(ctx.spatial_metrics());
        }
        for scan in queue.scans.drain(..) {
            spatial_scan::end_preparing(scan.ctx.spatial_metrics());
        }
        if let Some(analysis) = queue.analysis.take() {
            quality_backfill::finish(analysis.ctx.quality_backfill());
        }
        queue.analysis_running = false;
    }
}

/// The next scan a person requested, if one waits.
fn next_person_scan(queue: &mut Queue) -> Option<Step<Item>> {
    let scan = queue.scans.pop_front()?;
    queue.analysis_running = false;
    queue.running_ctx = Some(Arc::clone(&scan.ctx));
    // The previous scan may have just finished: the progress shows this one
    // from now on, while its frames are gathered.
    spatial_scan::begin_preparing(
        scan.ctx.spatial_metrics(),
        scan.request.target_id,
        scan.request.filter_name.clone(),
        false,
    );
    Some(Step::Run(Item::Scan(scan)))
}

/// The key of the job that scans for `ctx`: its catalog's key. A
/// database's contexts share one scan progress store, and the store shows
/// one scan at a time.
pub fn scanner<C: QualityCatalog + ?Sized>(ctx: &C) -> psf_guard_core::catalog::CatalogKey {
    ctx.catalog().key()
}

/// Queue a person's scan of a target, and stop an analysis target scan that
/// is running, so the person's scan runs next. The same target and filter
/// requested again while queued is one scan. False while the server shuts
/// down. Call from the async runtime.
pub fn queue_scan<H: CatalogHost>(
    state: &Arc<H>,
    ctx: Arc<dyn QualityCatalog>,
    request: SpatialScanRequest,
) -> bool {
    if state.shutdown().is_stopping() {
        return false;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("No runtime to queue a quality scan on");
        return false;
    };
    spatial_scan::ensure_loaded(ctx.spatial_metrics(), &ctx.catalog().cache_dir_path);
    // A page polling the progress follows the scan from now on.
    spatial_scan::mark_preparing(
        ctx.spatial_metrics(),
        request.target_id,
        request.filter_name.clone(),
        false,
    );
    state
        .catalog_jobs()
        .quality_scans
        .request(state, &scanner(&*ctx), |queue| {
            let same = queue.scans.iter_mut().find(|queued| {
                queued.request.target_id == request.target_id
                    && queued.request.filter_name == request.filter_name
            });
            match same {
                Some(queued) => merge(&mut queued.request, &request),
                None => queue.scans.push_back(PersonScan {
                    ctx: Arc::clone(&ctx),
                    request,
                    runtime,
                }),
            }
        });
    state
        .catalog_jobs()
        .quality_scans
        .job(&scanner(&*ctx))
        .stop_if(|queue| queue.analysis_running);
    true
}

/// Whether a person's scan waits in the queue of the store `ctx` scans
/// with: the progress then reads as running, though the scan before it has
/// finished.
pub fn scan_queued<H: CatalogHost, C: QualityCatalog + ?Sized>(state: &H, ctx: &C) -> bool {
    state
        .catalog_jobs()
        .quality_scans
        .existing(&scanner(ctx))
        .is_some_and(|job| !job.queue().scans.is_empty())
}

/// A second request for a queued scan adds what it forces.
fn merge(queued: &mut SpatialScanRequest, request: &SpatialScanRequest) {
    queued.force |= request.force;
    queued.force_spatial |= request.force_spatial;
    queued.force_astrometry |= request.force_astrometry;
    queued.force_satellites |= request.force_satellites;
    if request.fill_metadata.is_some() {
        queued.fill_metadata = request.fill_metadata;
    }
}

/// Queue the database-wide analysis of `target_ids`. False when an analysis
/// is already queued or running, or while the server shuts down. Call from
/// the async runtime.
pub fn queue_analysis<H: CatalogHost>(
    state: &Arc<H>,
    ctx: Arc<dyn QualityCatalog>,
    target_ids: Vec<TargetId>,
    force: bool,
    fill_metadata: bool,
) -> bool {
    if state.shutdown().is_stopping() {
        return false;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("No runtime to queue a quality analysis on");
        return false;
    };
    let targets = target_ids.len();
    let queued = state
        .catalog_jobs()
        .quality_scans
        .request(state, &scanner(&*ctx), |queue| {
            if queue.analysis.is_some()
                || !quality_backfill::try_begin(ctx.quality_backfill(), force, targets)
            {
                return false;
            }
            if targets > 0 {
                queue.analysis = Some(Analysis {
                    ctx: Arc::clone(&ctx),
                    targets: target_ids.into(),
                    force,
                    fill_metadata,
                    runtime,
                });
            }
            true
        });
    if queued && targets > 0 {
        tracing::info!(
            "Database quality {} queued for db={} ({targets} targets)",
            if force { "rescan" } else { "backfill" },
            ctx.catalog().id,
        );
    }
    queued
}

/// What shutdown waits for while a scan of `target_id` runs.
fn hold_shutdown<H: CatalogHost>(
    state: &H,
    ctx: &dyn QualityCatalog,
    target_id: TargetId,
) -> psf_guard_core::shutdown::WorkGuard {
    state.shutdown().hold(format!(
        "quality scan for target {target_id} (db={})",
        ctx.catalog().id
    ))
}

fn run_person_scan<H: CatalogHost>(state: &Arc<H>, scan: PersonScan, stop: &Stop) {
    let _shutdown_hold = hold_shutdown(&**state, &*scan.ctx, scan.request.target_id);
    let outcome = crate::quality_scan_work::scan_target(
        state,
        &*scan.ctx,
        &scan.request,
        Priority::Interactive,
        true,
        stop,
        &scan.runtime,
    );
    if let Err(error) = outcome {
        tracing::warn!(
            "Quality scan for db={} target={} not run: {error:?}",
            scan.ctx.catalog().id,
            scan.request.target_id
        );
        spatial_scan::end_preparing(scan.ctx.spatial_metrics());
    }
}

fn run_analysis_target<H: CatalogHost>(
    state: &Arc<H>,
    job: &Job<H>,
    target: AnalysisTarget,
    stop: &Stop,
) {
    let AnalysisTarget {
        ctx,
        target_id,
        force,
        fill_metadata,
        runtime,
    } = target;
    let (ctx, runtime) = (&ctx, &runtime);
    let _shutdown_hold = hold_shutdown(&**state, &**ctx, target_id);
    quality_backfill::begin_target(ctx.quality_backfill(), target_id);
    let request = SpatialScanRequest {
        target_id,
        filter_name: None,
        force: false,
        force_spatial: force,
        force_astrometry: force,
        force_satellites: false,
        fill_metadata: Some(fill_metadata),
    };
    let outcome = crate::quality_scan_work::scan_target(
        state,
        &**ctx,
        &request,
        Priority::Background,
        false,
        stop,
        runtime,
    );
    if let Err(error) = outcome {
        tracing::warn!(
            "Analysis scan for db={} target={target_id} not run: {error:?}",
            ctx.catalog().id
        );
    }
    // Stopped for a person's scan or a pause: the target is scanned again
    // after the scan or at Resume, and what this scan measured is reused
    // then. At shutdown the next start's analysis scans the targets left.
    if stop.requested() && !state.shutdown().is_stopping() {
        if let Some(analysis) = job.queue().analysis.as_mut() {
            analysis.targets.push_front(target_id);
        }
        return;
    }
    quality_backfill::finish_target(ctx.quality_backfill());
}

#[cfg(test)]
mod tests;
