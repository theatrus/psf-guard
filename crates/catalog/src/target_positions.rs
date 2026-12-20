//! Fix every target's position at once: the catalog-wide form of **Fix
//! target position** ([`target_position`]). A check measures each target
//! that has lights from its lights' pixel solves and lists the targets
//! stored away from where their frames agree. A move applies the moves the
//! check listed, one target at a time; each target is measured again before
//! it changes, and a target whose position or frames changed since the
//! check stays where it is.
//!
//! Both read one cache file per light, so they run as the catalog's job on
//! one runner thread, which the header's job line lists.

use axum::{extract::State, http::StatusCode, Json};
use psf_stacking::ids::TargetId;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::host::CatalogHost;
use crate::target_position::{
    MoveOutcome, MoveRequest, RepairStatus, SkyPosition, TargetPositionPreview,
};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_guard_stack_preview::catalog::{RouteCatalog, StackCatalog};
use psf_stacking::concurrency::Stop;

/// How long a read waits for a writer before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a catalog's target position check or move stands.
#[derive(Debug, Clone, Default, Serialize, ts_rs::TS)]
#[ts(rename = "TargetPositionsStatus")]
pub struct TargetPositionsStatus {
    /// `idle` before the first run, `running`, then `done`, `stopped` or
    /// `failed`.
    #[ts(type = "'idle' | 'running' | 'done' | 'stopped' | 'failed'")]
    pub state: String,
    /// What the run is, as pages and the header show it: `Checking target
    /// positions` or `Moving targets`.
    pub title: String,
    /// The run's count, such as `Checking targets 37 of 203`.
    pub label: String,
    /// 0–100, or `None` before the run's size is known.
    pub percent: Option<f64>,
    /// `check` or `move`: what runs, or ran last.
    #[ts(type = "'check' | 'move' | null")]
    pub action: Option<String>,
    pub done: usize,
    pub total: usize,
    /// Counts up with each run, so a page knows which result is its own.
    pub run: u64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    /// The latest check. A move takes the targets it moved off the list.
    pub report: Option<TargetPositionsReport>,
    /// When that check ran, Unix seconds.
    pub checked_at: Option<i64>,
    /// What the last move did.
    pub moved: Option<MovedTargets>,
    pub error: Option<String>,
}

/// What a check found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "TargetPositionsReport")]
pub struct TargetPositionsReport {
    /// Targets with lights that the check measured.
    pub targets: usize,
    /// Targets whose solved frames agree on a position away from the stored
    /// one, farthest move first.
    pub misplaced: Vec<TargetPositionPreview>,
    /// Targets already within a tenth of a field of where their frames
    /// agree.
    pub in_place: usize,
    /// Targets with no light solved from its pixels.
    pub no_solves: usize,
    /// Targets whose solved frames point at places too far apart to name
    /// one position, such as mosaic panels recorded under one target.
    pub frames_disagree: usize,
}

/// What a move did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "TargetPositionsMoved")]
pub struct MovedTargets {
    pub run: u64,
    pub finished_at: i64,
    /// Targets moved to where their frames agree.
    pub moved: usize,
    /// Frames rejected as off target that returned to Pending.
    pub returned_to_pending: usize,
    /// Targets left where they are because their position or frames
    /// changed since the check, by name. Check again to review them.
    pub changed: Vec<String>,
}

/// One target the check listed, with the positions it showed.
#[derive(Debug, Clone, Copy, Deserialize, ts_rs::TS)]
#[ts(rename = "TargetPositionsMoveTarget")]
pub struct TargetMove {
    pub target_id: TargetId,
    /// The stored position the check showed.
    pub from: Option<SkyPosition>,
    /// The position the check measured.
    pub to: SkyPosition,
}

/// The targets to move, as the check listed them.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(rename = "TargetPositionsMoveRequest")]
pub struct MoveTargetsRequest {
    pub targets: Vec<TargetMove>,
}

/// The target position check and move, run on one thread per catalog.
pub struct TargetPositions<H>(PhantomData<fn() -> H>);

type Job<H> = CatalogJob<TargetPositions<H>>;

#[derive(Debug, Clone)]
pub enum Action {
    Check,
    Move(Vec<TargetMove>),
}

impl Action {
    fn name(&self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Move(_) => "move",
        }
    }
}

/// The catalog's run. Only one run per catalog is active at a time.
#[derive(Default)]
pub struct Queue {
    /// The requested run, until the runner thread starts it.
    pending: Option<(Action, Arc<dyn StackCatalog>)>,
    /// Whether a run is pending or running.
    run_active: bool,
}

impl<H: CatalogHost> CatalogWork for TargetPositions<H> {
    type Host = H;
    type Key = psf_guard_core::catalog::CatalogKey;
    type Queue = Queue;
    type Status = TargetPositionsStatus;
    type Item = (Action, Arc<dyn StackCatalog>);
    const RUNNER: &'static str = "target-positions";
    /// A check stops at once. A move holds shutdown around each target's
    /// write.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = None;

    fn next(
        _: &H,
        _: &psf_guard_core::catalog::CatalogKey,
        queue: &mut Queue,
        _: Instant,
    ) -> Step<Self::Item> {
        queue.pending.take().map_or(Step::Exit, Step::Run)
    }

    fn run(
        state: &Arc<H>,
        _: &psf_guard_core::catalog::CatalogKey,
        job: &Job<H>,
        (action, ctx): Self::Item,
        stop: &Stop,
    ) {
        run(state, &ctx, job, stop, action);
    }

    fn runner_failed(queue: &mut Queue, status: &mut TargetPositionsStatus) {
        queue.pending = None;
        queue.run_active = false;
        if status.state == "running" {
            status.state = "failed".into();
            status.error = Some("the run ended unexpectedly".into());
        }
    }
}

fn job<H: CatalogHost>(state: &H, path: &psf_guard_core::catalog::CatalogKey) -> Arc<Job<H>> {
    state.catalog_jobs().target_positions.job(path)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// What a run is: `Checking target positions` or `Moving targets`.
pub fn title(action: Option<&str>) -> &'static str {
    if action == Some("move") {
        "Moving targets"
    } else {
        "Checking target positions"
    }
}

/// A run's count, such as `Checking targets 37 of 203`.
pub fn label(action: Option<&str>, done: usize, total: usize) -> String {
    let verb = if action == Some("move") {
        "Moving targets"
    } else {
        "Checking targets"
    };
    psf_guard_core::job_text::stage_count(verb, done, total)
}

/// Where the check or move stands for the catalog at `path`.
pub fn status<H: CatalogHost>(
    state: &H,
    path: &psf_guard_core::catalog::CatalogKey,
) -> TargetPositionsStatus {
    let mut status = job(state, path).status();
    if status.state.is_empty() {
        status.state = "idle".into();
    }
    status.title = title(status.action.as_deref()).into();
    status.label = label(status.action.as_deref(), status.done, status.total);
    status.percent = psf_guard_core::job_text::percent(status.done, status.total);
    status
}

/// Stop: a check ends at its next target; a move ends before its next
/// target, and the targets already moved stay moved.
pub fn stop<H: CatalogHost>(
    state: &H,
    path: &psf_guard_core::catalog::CatalogKey,
) -> TargetPositionsStatus {
    let job = job(state, path);
    job.stop(|queue| {
        if queue.pending.take().is_some() {
            queue.run_active = false;
            job.update(|status| {
                status.state = "stopped".into();
                status.finished_at = Some(now());
            });
        }
    });
    status(state, path)
}

/// Start a run on the catalog's runner thread. A check requested while a
/// check runs joins it; any other request while a run is active fails with
/// a conflict.
fn start<H: CatalogHost>(
    state: &Arc<H>,
    ctx: &Arc<dyn StackCatalog>,
    action: Action,
) -> Result<TargetPositionsStatus, AppError> {
    let job = job(&**state, &ctx.catalog().key());
    state
        .catalog_jobs()
        .target_positions
        .request(state, &ctx.catalog().key(), |queue| {
            if queue.run_active {
                let running = job.status();
                if matches!(action, Action::Check) && running.action.as_deref() == Some("check") {
                    return Ok(());
                }
                return Err(AppError::Conflict(format!(
                    "{} is running on this catalog. Wait for it, or stop it.",
                    title(running.action.as_deref())
                )));
            }
            queue.run_active = true;
            job.update(|status| {
                status.run += 1;
                status.state = "running".into();
                status.action = Some(action.name().into());
                status.done = 0;
                status.total = 0;
                status.started_at = Some(now());
                status.finished_at = None;
                status.error = None;
            });
            queue.pending = Some((action, Arc::clone(ctx)));
            Ok(())
        })?;
    Ok(status(&**state, &ctx.catalog().key()))
}

/// How a run ended short of its result.
enum Ended {
    Stopped,
    Failed(String),
}

impl From<AppError> for Ended {
    fn from(error: AppError) -> Self {
        Self::Failed(error.message())
    }
}

impl From<rusqlite::Error> for Ended {
    fn from(error: rusqlite::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

fn run<H: CatalogHost>(
    state: &Arc<H>,
    ctx: &dyn StackCatalog,
    job: &Job<H>,
    stop: &Stop,
    action: Action,
) {
    let began = Instant::now();
    let name = action.name();
    let ended = {
        // A person started this: background work waits for it, and says so.
        let _person = state.begin_named_interactive_job(match action {
            Action::Check => "a target position check",
            Action::Move(_) => "moving targets",
        });
        match action {
            Action::Check => check(ctx, job, stop),
            Action::Move(targets) => move_targets(&**state, ctx, job, stop, &targets),
        }
    };
    let mut queue = job.queue();
    queue.run_active = false;
    job.update(|status| {
        status.finished_at = Some(now());
        match &ended {
            Ok(()) => status.state = "done".into(),
            Err(Ended::Stopped) => status.state = "stopped".into(),
            Err(Ended::Failed(error)) => {
                status.state = "failed".into();
                status.error = Some(error.clone());
            }
        }
    });
    let status = job.status();
    drop(queue);
    tracing::info!(
        "target positions: {name} of {} {} in {:.2}s{}",
        ctx.catalog().database_path,
        status.state,
        began.elapsed().as_secs_f64(),
        status
            .error
            .as_deref()
            .map(|error| format!(": {error}"))
            .unwrap_or_default()
    );
}

fn open_read_only(path: &psf_guard_core::catalog::CatalogKey) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// The targets that have lights, in id order.
fn targets_with_lights(conn: &Connection) -> rusqlite::Result<Vec<TargetId>> {
    let mut query = conn.prepare(
        "SELECT t.Id FROM target t
         WHERE EXISTS (SELECT 1 FROM acquiredimage a WHERE a.targetId = t.Id)
         ORDER BY t.Id",
    )?;
    query
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()
}

/// One target measured from its rows on `conn`. None when the target no
/// longer exists.
fn measure_one(
    conn: &Connection,
    ctx: &dyn StackCatalog,
    target_id: TargetId,
) -> Result<Option<TargetPositionPreview>, AppError> {
    Ok(
        crate::target_position::read_rows(conn, &ctx.catalog().image_dir_paths, target_id)?.map(
            |rows| {
                crate::target_position::measure(
                    rows,
                    &ctx.catalog().cache_dir_path,
                    ctx.astrometry_evidence(),
                )
            },
        ),
    )
}

/// Add one target's preview to the report.
fn tally(report: &mut TargetPositionsReport, preview: TargetPositionPreview) {
    report.targets += 1;
    match preview.status {
        RepairStatus::Ready => report.misplaced.push(preview),
        RepairStatus::AlreadyThere => report.in_place += 1,
        RepairStatus::NoSolves => report.no_solves += 1,
        RepairStatus::FramesDisagree => report.frames_disagree += 1,
    }
}

/// Farthest move first, then by name.
fn sort_misplaced(report: &mut TargetPositionsReport) {
    report.misplaced.sort_by(|a, b| {
        b.move_arcsec
            .unwrap_or(0.0)
            .total_cmp(&a.move_arcsec.unwrap_or(0.0))
            .then_with(|| a.target_name.cmp(&b.target_name))
    });
}

/// Measure every target with lights, on a connection of the job's own.
fn check<H: CatalogHost>(ctx: &dyn StackCatalog, job: &Job<H>, stop: &Stop) -> Result<(), Ended> {
    let conn = open_read_only(&ctx.catalog().key())?;
    let targets = targets_with_lights(&conn)?;
    job.update(|status| status.total = targets.len());
    let mut report = TargetPositionsReport::default();
    for (done, target_id) in targets.into_iter().enumerate() {
        if stop.requested() {
            return Err(Ended::Stopped);
        }
        if let Some(preview) = measure_one(&conn, ctx, target_id)? {
            tally(&mut report, preview);
        }
        job.update(|status| status.done = done + 1);
    }
    sort_misplaced(&mut report);
    job.update(|status| {
        status.report = Some(report);
        status.checked_at = Some(now());
    });
    Ok(())
}

/// Move the listed targets, each measured again first. A target whose
/// position or frames changed since the check stays, and is named.
fn move_targets<H: CatalogHost>(
    state: &H,
    ctx: &dyn StackCatalog,
    job: &Job<H>,
    stop: &Stop,
    targets: &[TargetMove],
) -> Result<(), Ended> {
    let reader = open_read_only(&ctx.catalog().key())?;
    job.update(|status| status.total = targets.len());
    let run = job.status().run;
    let mut moved = MovedTargets {
        run,
        ..MovedTargets::default()
    };
    let mut done_ids = Vec::new();
    let mut result = Ok(());
    for (done, target) in targets.iter().enumerate() {
        if stop.requested() || state.shutdown().is_stopping() {
            result = Err(Ended::Stopped);
            break;
        }
        let current = match measure_one(&reader, ctx, target.target_id) {
            Ok(current) => current,
            Err(error) => {
                result = Err(error.into());
                break;
            }
        };
        let Some(current) = current else {
            // The target was removed since the check.
            done_ids.push(target.target_id);
            job.update(|status| status.done = done + 1);
            continue;
        };
        let name = current.target_name.clone();
        let request = MoveRequest {
            from: target.from,
            to: target.to,
        };
        let applied = {
            let _write = state.shutdown().hold("moving a target");
            let conn = ctx.catalog().db();
            let conn = match conn.lock() {
                Ok(conn) => conn,
                Err(error) => {
                    result = Err(Ended::Failed(error.to_string()));
                    break;
                }
            };
            crate::target_position::apply(&conn, current, &request)
        };
        match applied {
            Ok(Some(MoveOutcome::Moved {
                returned_to_pending,
                ..
            })) => {
                moved.moved += 1;
                moved.returned_to_pending += returned_to_pending;
                done_ids.push(target.target_id);
            }
            Ok(Some(MoveOutcome::Changed { .. })) | Ok(None) => moved.changed.push(name),
            Err(error) => {
                result = Err(error.into());
                break;
            }
        }
        job.update(|status| status.done = done + 1);
    }
    moved.finished_at = now();
    job.update(|status| {
        if let Some(report) = status.report.as_mut() {
            report
                .misplaced
                .retain(|preview| !done_ids.contains(&preview.target_id));
        }
        status.moved = Some(moved);
    });
    result
}

/// `GET /api/db/{db}/target-positions`: where the check or move stands,
/// with the latest check. Never does the work itself.
pub async fn get_target_positions<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
) -> Json<ApiResponse<TargetPositionsStatus>> {
    Json(ApiResponse::success(status(&*state, &ctx.catalog().key())))
}

/// `POST /api/db/{db}/target-positions/check`: measure every target with
/// lights. `202` and the status, which the page polls.
pub async fn check_target_positions<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
) -> Result<(StatusCode, Json<ApiResponse<TargetPositionsStatus>>), AppError> {
    let status = start(&state, &ctx.0, Action::Check)?;
    Ok((StatusCode::ACCEPTED, Json(ApiResponse::success(status))))
}

/// `POST /api/db/{db}/target-positions/move` with the targets the check
/// listed: `202` and the status.
pub async fn move_target_positions<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Json(request): Json<MoveTargetsRequest>,
) -> Result<(StatusCode, Json<ApiResponse<TargetPositionsStatus>>), AppError> {
    if request.targets.is_empty() {
        return Err(AppError::BadRequest(
            "Choose at least one target to move.".into(),
        ));
    }
    let status = start(&state, &ctx.0, Action::Move(request.targets))?;
    Ok((StatusCode::ACCEPTED, Json(ApiResponse::success(status))))
}

/// `POST /api/db/{db}/target-positions/stop`: stop the check or move.
pub async fn stop_target_positions<H: CatalogHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
) -> Json<ApiResponse<TargetPositionsStatus>> {
    Json(ApiResponse::success(stop(&*state, &ctx.catalog().key())))
}

#[cfg(test)]
mod tests;
