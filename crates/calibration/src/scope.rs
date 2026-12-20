//! The Calibration page's project scope: the sessions, masters and flat
//! groups one project's lights use (see
//! [`psf_stacking::calibration::project_scope`]).
//!
//! Working it out matches each light's header against the library. The
//! headers come from those the calibration health pass keeps. A light the
//! pass has not reached is read by a background job sized like any other
//! interactive work ([`psf_stacking::concurrency`]); the scope says how many are
//! pending and grows as they arrive, and the read stops once no view has
//! asked for a minute. No request reads a header. One runner per catalog
//! ([`CatalogJobs`]) reads headers in chunks and refreshes scopes between
//! them.
//!
//! Matching runs on a read-only connection of its own, off the async
//! workers, never on the shared request connection, and the result is kept
//! in memory under its revision
//! ([`psf_stacking::calibration::project_scope::scope_revision`]), which follows
//! only what can change the scope: grading the library in the background
//! leaves it alone. When the revision moves on, the last scope is served,
//! marked `refreshing`, while one background refresh works out the next;
//! requests for one project share a refresh.

use crate::host::CalibrationHost;
use axum::extract::{Query, State};
use axum::Json;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_guard_stack_preview::catalog::{RouteCatalog, StackCatalog};
use psf_stacking::calibration::project_scope::{self, ProjectScope};
use psf_stacking::calibration::{KeptHeader, ProjectLight};
use psf_stacking::concurrency::Stop;
use psf_stacking::concurrency::{ComputePool, Priority};
use psf_stacking::frame_headers::FrameMeta;
use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Scopes kept at most per catalog; the oldest go first.
const KEPT_SCOPES: usize = 32;

/// A project's header read stops once no view has asked for its scope
/// this long.
const IDLE_STOP: Duration = Duration::from_secs(60);

/// Lights whose headers one turn of the runner reads, so a refresh of the
/// scope runs between turns and the scope grows as headers arrive.
const READ_CHUNK: usize = 32;

/// What one kept scope was worked out from.
type Revision = String;

/// Headers the background job read for one project's lights, by light:
/// where the file was, and what it said.
type ReadHeaders = BTreeMap<psf_stacking::ids::ImageId, (PathBuf, FrameMeta)>;

/// Scopes, header reads and refreshes, run on one thread per catalog.
pub struct ScopeWork<H>(PhantomData<fn() -> H>);

type Job<H> = CatalogJob<ScopeWork<H>>;

/// One catalog's scopes and the work that keeps them current.
#[derive(Default)]
pub struct Queue {
    /// Kept scopes by project, with their revision and when each was last
    /// used.
    kept: HashMap<psf_stacking::ids::ProjectId, (Revision, u64, Arc<ProjectScope>)>,
    clock: u64,
    /// Headers read for lights the health pass has not kept, by project.
    read: HashMap<psf_stacking::ids::ProjectId, ReadHeaders>,
    /// Header reads under way, by project.
    reading: HashMap<psf_stacking::ids::ProjectId, Reading>,
    /// Scopes to refresh, in the order asked.
    refreshes: VecDeque<(psf_stacking::ids::ProjectId, Arc<dyn StackCatalog>)>,
    /// Projects whose refresh is queued or running.
    refreshing: HashSet<psf_stacking::ids::ProjectId>,
    /// One lock per project, so the page's lists, asked at once, share one
    /// working out instead of each doing it.
    working: HashMap<psf_stacking::ids::ProjectId, Arc<Mutex<()>>>,
}

/// One project's header read.
struct Reading {
    /// Lights not read yet.
    lights: VecDeque<ProjectLight>,
    /// How many lights the read set out to read.
    total: usize,
    /// When a view last asked for the project's scope.
    asked: Instant,
}

/// One turn of the runner.
pub enum Item {
    /// Work out a project's scope again.
    Refresh(psf_stacking::ids::ProjectId, Arc<dyn StackCatalog>),
    /// Read the headers of some of a project's lights.
    Read {
        project: psf_stacking::ids::ProjectId,
        lights: Vec<ProjectLight>,
    },
}

impl<H: CalibrationHost> CatalogWork for ScopeWork<H> {
    type Host = H;
    type Queue = Queue;
    type Status = ();
    type Item = Item;
    const RUNNER: &'static str = "calibration-scope";
    /// It reads headers and the catalog, and writes nothing that a stop
    /// must wait for.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = None;

    /// Refreshes go first, so a scope follows the headers read so far.
    /// Header reads no view has asked for in [`IDLE_STOP`] are dropped.
    fn next(_: &H, _: &str, queue: &mut Queue, now: Instant) -> Step<Item> {
        if let Some((project, ctx)) = queue.refreshes.pop_front() {
            return Step::Run(Item::Refresh(project, ctx));
        }
        queue
            .reading
            .retain(|_, reading| now.saturating_duration_since(reading.asked) <= IDLE_STOP);
        queue
            .reading
            .retain(|_, reading| !reading.lights.is_empty());
        let Some((&project, reading)) = queue.reading.iter_mut().next() else {
            return Step::Exit;
        };
        let take = reading.lights.len().min(READ_CHUNK);
        let lights = reading.lights.drain(..take).collect();
        Step::Run(Item::Read { project, lights })
    }

    fn run(state: &Arc<H>, path: &str, job: &Job<H>, item: Item, _: &Stop) {
        match item {
            Item::Refresh(project, ctx) => {
                let outcome = read_only(&ctx.catalog().key())
                    .and_then(|conn| revision(&conn, job, &ctx, project))
                    .and_then(|revision| work_out(state, job, &ctx, project, revision));
                if let Err(error) = outcome {
                    tracing::warn!("Could not work out project {project}'s calibration: {error:#}");
                }
                job.queue().refreshing.remove(&project);
            }
            Item::Read { project, lights } => read_headers(
                &**state,
                &psf_guard_core::catalog::CatalogKey::from_registry(path),
                job,
                project,
                &lights,
            ),
        }
    }

    fn has_work(queue: &Queue) -> bool {
        !queue.refreshes.is_empty()
            || queue
                .reading
                .values()
                .any(|reading| !reading.lights.is_empty())
    }

    /// Forget the work in hand; the next view asks for it again.
    fn runner_failed(queue: &mut Queue, _: &mut ()) {
        queue.refreshes.clear();
        queue.refreshing.clear();
        queue.reading.clear();
    }
}

/// The job of the catalog at `path`.
fn job<H: CalibrationHost>(state: &H, path: &psf_guard_core::catalog::CatalogKey) -> Arc<Job<H>> {
    state.calibration_jobs().scope.job(path)
}

/// How far the header reads of the catalog at `path` have got: lights read
/// and lights to read, across its projects. `None` when none runs.
pub fn header_reads<H: CalibrationHost>(
    state: &H,
    path: &psf_guard_core::catalog::CatalogKey,
) -> Option<(usize, usize)> {
    let job = state.calibration_jobs().scope.existing(path)?;
    let queue = job.queue();
    let (left, total) = queue
        .reading
        .values()
        .fold((0, 0), |(left, total), reading| {
            (left + reading.lights.len(), total + reading.total)
        });
    (total > 0 && (left > 0 || queue.running())).then(|| (total - left, total))
}

fn working_lock<H: CalibrationHost>(
    job: &Job<H>,
    project: psf_stacking::ids::ProjectId,
) -> Arc<Mutex<()>> {
    let mut queue = job.queue();
    // Locks no one holds or waits for go, so the map stays small.
    queue.working.retain(|_, lock| Arc::strong_count(lock) > 1);
    Arc::clone(queue.working.entry(project).or_default())
}

fn read_only(path: &psf_guard_core::catalog::CatalogKey) -> anyhow::Result<Connection> {
    Ok(
        psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )?,
    )
}

fn read_count<H: CalibrationHost>(job: &Job<H>, project: psf_stacking::ids::ProjectId) -> usize {
    job.queue().read.get(&project).map_or(0, BTreeMap::len)
}

/// The revision a project's scope depends on: the catalog's inputs, and
/// which headers are known.
fn revision<H: CalibrationHost>(
    conn: &Connection,
    job: &Job<H>,
    ctx: &dyn StackCatalog,
    project: psf_stacking::ids::ProjectId,
) -> anyhow::Result<Revision> {
    let catalog = project_scope::scope_revision(conn, project)?;
    let kept = crate::health::headers_stamp(&ctx.catalog().cache_dir_path, project);
    let read = read_count(job, project);
    Ok(format!("{catalog}:{kept}:{read}"))
}

/// A kept scope: whether it is of `revision`, and the scope.
fn kept<H: CalibrationHost>(
    job: &Job<H>,
    project: psf_stacking::ids::ProjectId,
) -> Option<(Revision, Arc<ProjectScope>)> {
    let mut queue = job.queue();
    queue.clock += 1;
    let now = queue.clock;
    let entry = queue.kept.get_mut(&project)?;
    entry.1 = now;
    Some((entry.0.clone(), Arc::clone(&entry.2)))
}

fn keep<H: CalibrationHost>(
    job: &Job<H>,
    project: psf_stacking::ids::ProjectId,
    revision: Revision,
    scope: Arc<ProjectScope>,
) {
    let mut queue = job.queue();
    queue.clock += 1;
    let now = queue.clock;
    queue.kept.insert(project, (revision, now, scope));
    while queue.kept.len() > KEPT_SCOPES {
        let Some(oldest) = queue
            .kept
            .iter()
            .min_by_key(|(_, (_, used, _))| *used)
            .map(|(project, _)| *project)
        else {
            break;
        };
        queue.kept.remove(&oldest);
        queue.read.remove(&oldest);
    }
}

/// The headers of a project's lights: the one the health pass kept, or
/// the job read, when its file is where it was found. Lights with neither
/// are returned to be read; unreadable ones are counted.
fn light_headers(
    lights: &[ProjectLight],
    kept: &BTreeMap<psf_stacking::ids::ImageId, KeptHeader>,
    read: &ReadHeaders,
) -> (Vec<FrameMeta>, usize, Vec<ProjectLight>) {
    let mut metas = Vec::with_capacity(lights.len());
    let mut unread = 0;
    let mut wanted = Vec::new();
    for light in lights {
        let meta = match (kept.get(&light.image_id), read.get(&light.image_id)) {
            (Some(header), _) if header.path == light.path => &header.meta,
            (_, Some((path, meta))) if *path == light.path => meta,
            _ => {
                wanted.push(light.clone());
                continue;
            }
        };
        if meta.readable {
            metas.push(meta.clone());
        } else {
            unread += 1;
        }
    }
    (metas, unread, wanted)
}

/// Mark a project's header read as wanted now. Whether one runs.
fn touch_reading<H: CalibrationHost>(job: &Job<H>, project: psf_stacking::ids::ProjectId) -> bool {
    match job.queue().reading.get_mut(&project) {
        Some(reading) => {
            reading.asked = Instant::now();
            true
        }
        None => false,
    }
}

/// Read the headers of `lights` in the background, unless a read for this
/// project runs already, which is marked as wanted now instead.
fn start_reading<H: CalibrationHost>(
    state: &Arc<H>,
    path: &psf_guard_core::catalog::CatalogKey,
    project: psf_stacking::ids::ProjectId,
    lights: Vec<ProjectLight>,
) {
    let scopes = &state.calibration_jobs().scope;
    scopes.request(state, path, |queue| match queue.reading.get_mut(&project) {
        Some(reading) => reading.asked = Instant::now(),
        None => {
            let total = lights.len();
            queue.reading.insert(
                project,
                Reading {
                    lights: lights.into(),
                    total,
                    asked: Instant::now(),
                },
            );
        }
    });
}

/// Read some of a project's lights' headers, sized as interactive work: a
/// view waits for them. It stops between lights once the server stops.
fn read_headers<H: CalibrationHost>(
    state: &H,
    path: &psf_guard_core::catalog::CatalogKey,
    job: &Job<H>,
    project: psf_stacking::ids::ProjectId,
    lights: &[ProjectLight],
) {
    let budget = psf_stacking::concurrency::plan_workers(
        None,
        &state.worker_policy(),
        Priority::Interactive,
        None,
    );
    let lease = state.lease_workers(Priority::Interactive, budget.workers);
    let pool = match ComputePool::take("calibration-scope-headers", lease.workers) {
        Ok(pool) => pool,
        Err(error) => {
            tracing::warn!(
                "Could not read the light headers of project {project} in {path}: {error}"
            );
            return;
        }
    };
    let read: Vec<(psf_stacking::ids::ImageId, PathBuf, FrameMeta)> = pool.install(|| {
        lights
            .par_iter()
            .filter(|_| !state.shutdown().is_stopping())
            .map(|light| {
                let meta = psf_stacking::frame_headers::read_frame_meta(&light.path);
                (light.image_id, light.path.clone(), meta)
            })
            .collect()
    });
    let mut queue = job.queue();
    let headers = queue.read.entry(project).or_default();
    for (image_id, path, meta) in read {
        headers.insert(image_id, (path, meta));
    }
}

/// Work out one project's scope at `revision`, and keep it. Blocking.
fn work_out<H: CalibrationHost>(
    state: &Arc<H>,
    job: &Job<H>,
    ctx: &dyn StackCatalog,
    project: psf_stacking::ids::ProjectId,
    revision: Revision,
) -> anyhow::Result<Arc<ProjectScope>> {
    let lock = working_lock(job, project);
    let _working = lock.lock().unwrap_or_else(|p| p.into_inner());
    // Another request may have worked it out while this one waited.
    if let Some((kept_revision, scope)) = kept(job, project)
        && kept_revision == revision
    {
        return Ok(scope);
    }
    let conn = read_only(&ctx.catalog().key())?;
    let tree = ctx.directory_tree()?;
    // Lights' nights as Images names them, at the server's setting.
    let nights = psf_stacking::calibration::LightNights::load(&conn, None);
    let (lights, missing) =
        psf_stacking::calibration::project_lights(&conn, project, &tree, &nights)?;
    let headers = crate::health::kept_headers(&ctx.catalog().cache_dir_path, project);
    let read = job.queue().read.get(&project).cloned().unwrap_or_default();
    let (metas, unread, wanted) = light_headers(&lights, &headers, &read);
    let pending = wanted.len();
    if !wanted.is_empty() {
        start_reading(state, &ctx.catalog().key(), project, wanted);
    }
    let mut scope = project_scope::project_scope(&conn, project, &metas, missing + unread)?;
    scope.pending = pending;
    scope.revision = revision.clone();
    let scope = Arc::new(scope);
    keep(job, project, revision, Arc::clone(&scope));
    Ok(scope)
}

/// Refresh a scope in the background, unless a refresh is queued or runs.
fn start_refresh<H: CalibrationHost>(
    state: &Arc<H>,
    ctx: &Arc<dyn StackCatalog>,
    project: psf_stacking::ids::ProjectId,
) {
    let scopes = &state.calibration_jobs().scope;
    scopes.request(state, &ctx.catalog().key(), |queue| {
        if queue.refreshing.insert(project) {
            queue.refreshes.push_back((project, Arc::clone(ctx)));
        }
    });
}

/// One project's scope for a view: the kept one when current, the last
/// one while a refresh runs, or worked out now when there is none.
/// Blocking: call it off the async workers.
pub fn scope_of<H: CalibrationHost>(
    state: &Arc<H>,
    ctx: &Arc<dyn StackCatalog>,
    project: psf_stacking::ids::ProjectId,
) -> anyhow::Result<Arc<ProjectScope>> {
    let job = job(&**state, &ctx.catalog().key());
    let conn = read_only(&ctx.catalog().key())?;
    let revision = revision(&conn, &job, ctx, project)?;
    drop(conn);
    match kept(&job, project) {
        Some((kept_revision, scope)) if kept_revision == revision => {
            // Still waiting on headers: keep their read going, or start it
            // again after it stopped for want of a view.
            if scope.pending > 0 && !touch_reading(&job, project) {
                start_refresh(state, ctx, project);
            }
            Ok(scope)
        }
        Some((_, scope)) => {
            start_refresh(state, ctx, project);
            touch_reading(&job, project);
            let mut stale = (*scope).clone();
            stale.refreshing = true;
            Ok(Arc::new(stale))
        }
        None => work_out(state, &job, ctx, project, revision),
    }
}

/// A project's scope for a request, worked out off the async workers.
pub async fn scope_for<H: CalibrationHost>(
    state: &Arc<H>,
    ctx: &Arc<dyn StackCatalog>,
    project: psf_stacking::ids::ProjectId,
) -> Result<Arc<ProjectScope>, AppError> {
    let (state, ctx) = (Arc::clone(state), Arc::clone(ctx));
    tokio::task::spawn_blocking(move || scope_of(&state, &ctx, project))
        .await
        .map_err(|error| {
            AppError::InternalError(format!("calibration scope task failed: {error}"))
        })?
        .map_err(|error| {
            AppError::InternalError(format!("working out the project's calibration: {error:#}"))
        })
}

#[derive(Debug, Deserialize)]
pub struct ScopeQuery {
    pub project: psf_stacking::ids::ProjectId,
}

/// GET /api/db/{db}/calibrations/project-scope?project= — what one
/// project's lights use from the library: its sessions, masters and rigs,
/// with how many lights' headers are still being read.
pub async fn get_project_scope<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Query(query): Query<ScopeQuery>,
) -> Result<Json<ApiResponse<ProjectScope>>, AppError> {
    let scope = scope_for(&state, &ctx.0, query.project).await?;
    Ok(Json(ApiResponse::success((*scope).clone())))
}

/// When the file was last modified, in nanoseconds, or 0 when it is not
/// there.
pub fn file_stamp(path: &std::path::Path) -> u128 {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::TestHost;
    use psf_guard_stack_preview::test_host::TestCatalog;

    #[test]
    fn the_oldest_scope_goes_first_with_the_headers_read_for_it() {
        let job = Job::<TestHost>::default();
        for project in 0..KEPT_SCOPES as i32 {
            keep(
                &job,
                psf_stacking::ids::ProjectId(project),
                "r".into(),
                Arc::default(),
            );
        }
        job.queue()
            .read
            .entry(psf_stacking::ids::ProjectId(1))
            .or_default()
            .insert(
                psf_stacking::ids::ImageId(1),
                (PathBuf::from("a.fits"), FrameMeta::default()),
            );
        assert!(
            kept(&job, psf_stacking::ids::ProjectId(0)).is_some(),
            "used again, so kept longest"
        );
        keep(
            &job,
            psf_stacking::ids::ProjectId(999),
            "r".into(),
            Arc::default(),
        );
        assert!(kept(&job, psf_stacking::ids::ProjectId(0)).is_some());
        assert!(
            kept(&job, psf_stacking::ids::ProjectId(1)).is_none(),
            "the least recently used went"
        );
        assert_eq!(
            read_count(&job, psf_stacking::ids::ProjectId(1)),
            0,
            "and its headers with it"
        );
    }

    fn light(image_id: psf_stacking::ids::ImageId, path: &str) -> ProjectLight {
        ProjectLight {
            image_id,
            path: PathBuf::from(path),
            night: "2026-09-10".into(),
            filter: "Ha".into(),
        }
    }

    #[test]
    fn refreshes_go_before_header_reads_which_run_in_chunks_until_no_view_asks() {
        let state = TestHost::new_for_test(Connection::open_in_memory().unwrap());
        let ctx = Arc::new(TestCatalog::new_for_test(
            Connection::open_in_memory().unwrap(),
        ));
        let start = Instant::now();
        let mut queue = Queue::default();
        queue.reading.insert(
            psf_stacking::ids::ProjectId(7),
            Reading {
                lights: (0..READ_CHUNK as i32 + 5)
                    .map(|id| light(psf_stacking::ids::ImageId(id), "a.fits"))
                    .collect(),
                total: READ_CHUNK + 5,
                asked: start,
            },
        );
        queue.refreshing.insert(psf_stacking::ids::ProjectId(7));
        queue
            .refreshes
            .push_back((psf_stacking::ids::ProjectId(7), ctx));
        let next = |queue: &mut Queue, now| ScopeWork::<TestHost>::next(&state, "c", queue, now);
        assert!(matches!(
            next(&mut queue, start),
            Step::Run(Item::Refresh(psf_stacking::ids::ProjectId(7), _))
        ));
        match next(&mut queue, start) {
            Step::Run(Item::Read {
                project: psf_stacking::ids::ProjectId(7),
                lights,
            }) => assert_eq!(lights.len(), READ_CHUNK),
            _ => panic!("the first chunk was not read"),
        }
        // No view has asked for a minute: the rest is dropped.
        assert!(matches!(
            next(&mut queue, start + IDLE_STOP + Duration::from_secs(1)),
            Step::Exit
        ));
        assert!(!ScopeWork::<TestHost>::has_work(&queue));
    }

    #[test]
    fn a_failed_runner_forgets_the_work_in_hand() {
        let ctx = Arc::new(TestCatalog::new_for_test(
            Connection::open_in_memory().unwrap(),
        ));
        let mut queue = Queue::default();
        queue.refreshing.insert(psf_stacking::ids::ProjectId(3));
        queue
            .refreshes
            .push_back((psf_stacking::ids::ProjectId(3), ctx));
        ScopeWork::<TestHost>::runner_failed(&mut queue, &mut ());
        assert!(queue.refreshing.is_empty() && queue.refreshes.is_empty());
    }

    #[test]
    fn a_light_is_read_only_when_no_header_is_known_where_its_file_is() {
        let readable = FrameMeta {
            readable: true,
            ..FrameMeta::default()
        };
        let kept = BTreeMap::from([(
            psf_stacking::ids::ImageId(1),
            KeptHeader {
                path: PathBuf::from("one.fits"),
                size: 1,
                modified_ns: 1,
                meta: readable.clone(),
            },
        )]);
        let read = BTreeMap::from([
            (
                psf_stacking::ids::ImageId(2),
                (PathBuf::from("two.fits"), readable.clone()),
            ),
            (
                psf_stacking::ids::ImageId(3),
                (PathBuf::from("three.fits"), FrameMeta::default()),
            ),
            (
                psf_stacking::ids::ImageId(4),
                (PathBuf::from("old/four.fits"), readable),
            ),
        ]);
        let lights = [
            light(psf_stacking::ids::ImageId(1), "one.fits"),
            light(psf_stacking::ids::ImageId(2), "two.fits"),
            light(psf_stacking::ids::ImageId(3), "three.fits"),
            light(psf_stacking::ids::ImageId(4), "new/four.fits"),
            light(psf_stacking::ids::ImageId(5), "five.fits"),
        ];
        let (metas, unread, wanted) = light_headers(&lights, &kept, &read);
        assert_eq!(metas.len(), 2, "kept by the pass, and read by the job");
        assert_eq!(
            unread, 1,
            "a header that could not be read is not read again"
        );
        let wanted: Vec<psf_stacking::ids::ImageId> =
            wanted.iter().map(|light| light.image_id).collect();
        assert_eq!(
            wanted,
            [4, 5].map(psf_stacking::ids::ImageId),
            "a moved file, and one never read"
        );
    }
}
