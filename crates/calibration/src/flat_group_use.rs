//! What each flat group feeds: the recorded flat masters built from it,
//! and the lights whose flat master it is, counted by how their flats were
//! chosen. The Calibration page's group detail, and the Images filter for
//! one group's lights, read it.
//!
//! Each light is matched the way a stack matches it
//! ([`psf_stacking::calibration::project_scope::master_frames`]), from the headers
//! the calibration health pass keeps: no request reads a header, and a
//! light the pass has not reached is counted as pending. Flats join groups
//! through the measured sessions' own frames
//! ([`super::flat_groups::build_view_with_frames`]), so this follows
//! however the groups are formed.
//!
//! No request works anything out. The answer is kept in memory under a
//! revision of what it depends on ([`revision`]); a request that finds none,
//! or an older one, starts one background refresh and is answered with
//! what is kept, marked `refreshing` (with `computed` false when nothing is
//! kept yet), and the page asks again. The refresh reads its own read-only
//! connection and matches lights on a pool sized at background priority
//! ([`psf_stacking::concurrency`]), waiting while interactive work runs. One
//! runner per catalog ([`CatalogJobs`]) runs the refreshes and keeps the
//! answer.

use crate::flat_groups::FrameGroups;
use crate::host::CalibrationHost;
use axum::extract::{Query, State};
use axum::Json;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_guard_stack_preview::catalog::{RouteCatalog, StackCatalog};
use psf_stacking::calibration::browse::{self, RecordedLibraryMaster};
use psf_stacking::calibration::flat_groups::FlatBasis;
use psf_stacking::calibration::project_scope::{master_frames, MasterFrames};
use psf_stacking::calibration::{CalibrationKind, LibrarySnapshot};
use psf_stacking::concurrency::Stop;
use psf_stacking::concurrency::{ComputePool, Priority};
use psf_stacking::frame_headers::FrameMeta;
use psf_stacking::ids::{ImageId, ProjectId};
use rayon::prelude::*;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often a refresh looks again while interactive work runs.
const YIELD_POLL: Duration = Duration::from_millis(250);

/// Lights by how their flats were chosen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "FlatGroupLightCounts")]
pub struct LightCounts {
    pub total: usize,
    /// The nearest flats, or its own side of each change.
    pub own: usize,
    /// None at its angle on its side: this group's flats at another angle.
    pub other_angle: usize,
    /// Carried across a change by the change's map.
    pub corrected: usize,
    /// Shot during a change, side unknown: the nearest flats, flagged.
    pub undetermined: usize,
    /// Every flat from the other side of a change, flagged.
    pub no_same_side: usize,
    /// A person chose this group's flats for it.
    pub chosen: usize,
}

impl LightCounts {
    fn add(&mut self, basis: &FlatBasis) {
        self.total += 1;
        match basis {
            FlatBasis::Group { .. } => self.chosen += 1,
            FlatBasis::Nearest | FlatBasis::SameSide { .. } => self.own += 1,
            FlatBasis::OtherAngle { .. } => self.other_angle += 1,
            FlatBasis::Corrected { .. } => self.corrected += 1,
            FlatBasis::Undetermined { .. } => self.undetermined += 1,
            FlatBasis::NoSameSide { .. } => self.no_same_side += 1,
        }
    }
}

/// One project's lights that take a group's flats.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "FlatGroupProjectLights")]
pub struct ProjectLights {
    pub project_id: ProjectId,
    pub name: Option<String>,
    pub lights: LightCounts,
    /// The lights, by id: sent only when one group is asked for, for the
    /// Images filter.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub image_ids: Vec<ImageId>,
    /// Of them, those flagged for their flats (undetermined, or every flat
    /// from the other side of a change). Sent as `image_ids` is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub flagged_ids: Vec<ImageId>,
}

/// A recorded flat master with sources in a group.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "FlatGroupMaster")]
pub struct GroupMaster {
    pub id: String,
    pub label: String,
    pub created_at: i64,
    pub sources: usize,
    /// Of its sources, how many are this group's.
    pub in_group: usize,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "FlatGroupUse")]
pub struct GroupUse {
    /// The group's key, as the flat-groups view gives it.
    pub key: String,
    pub masters: Vec<GroupMaster>,
    pub lights: LightCounts,
    pub projects: Vec<ProjectLights>,
}

#[derive(Debug, Clone, Default, Serialize, ts_rs::TS)]
pub struct FlatGroupUseView {
    /// False until the first answer is worked out: nothing below is known.
    pub computed: bool,
    /// Groups something uses; a group not listed feeds nothing.
    pub groups: Vec<GroupUse>,
    /// Lights matched.
    pub lights: usize,
    /// Lights the calibration check has not read yet.
    pub pending: usize,
    /// Lights whose file was not found or whose header could not be read.
    pub unread: usize,
    /// A newer answer is being worked out; this one is the last kept.
    pub refreshing: bool,
    /// Why the last attempt at the current answer failed. Another is made
    /// after a growing wait, not on every request.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    /// Asked for one group: whether the key names a group the flat groups
    /// hold now, by its own key or one of its sessions. Absent when no
    /// group was asked for, or nothing is known yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub group_found: Option<bool>,
    /// The key of the group `group` names, when it is found.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub group_key: Option<String>,
    /// Every group's key, and each of its sessions and response keys, to
    /// the group's key.
    #[serde(skip)]
    pub aliases: HashMap<String, String>,
}

/// One light, matched against the library.
pub struct MatchedLight {
    pub project: ProjectId,
    pub image_id: ImageId,
    /// What its flat master is made from.
    pub flats: MasterFrames,
    pub basis: FlatBasis,
}

/// Match one light the way a stack does.
pub fn match_light(
    snapshot: &LibrarySnapshot,
    project: ProjectId,
    image_id: ImageId,
    meta: &FrameMeta,
) -> MatchedLight {
    let selected = snapshot.select(meta);
    MatchedLight {
        project,
        image_id,
        flats: master_frames(&selected, CalibrationKind::Flat),
        basis: selected.flat_basis,
    }
}

/// Each group's masters and lights, from the group each measured flat is
/// in. A light whose master takes flats of two groups counts in both; one
/// calibrated with a master from other software counts in none.
pub fn tally(
    frame_groups: &FrameGroups,
    masters: &[RecordedLibraryMaster],
    names: &HashMap<ProjectId, String>,
    lights: impl IntoIterator<Item = MatchedLight>,
) -> (Vec<GroupUse>, usize) {
    let groups_of = |uuids: &mut dyn Iterator<Item = &String>| -> BTreeMap<&str, usize> {
        let mut out: BTreeMap<&str, usize> = BTreeMap::new();
        for uuid in uuids {
            if let Some(group) = frame_groups.get(uuid) {
                *out.entry(group.as_str()).or_default() += 1;
            }
        }
        out
    };

    #[derive(Default)]
    struct Use {
        masters: Vec<GroupMaster>,
        lights: LightCounts,
        projects: BTreeMap<ProjectId, ProjectLights>,
    }
    let mut uses: BTreeMap<String, Use> = BTreeMap::new();
    for master in masters
        .iter()
        .filter(|master| master.kind == CalibrationKind::Flat)
    {
        for (group, in_group) in groups_of(&mut master.source_uuids.iter()) {
            uses.entry(group.to_string())
                .or_default()
                .masters
                .push(GroupMaster {
                    id: master.master_uuid.clone(),
                    label: master
                        .cache_path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    created_at: master.created_at,
                    sources: master.source_count,
                    in_group,
                });
        }
    }
    let mut matched = 0;
    for light in lights {
        matched += 1;
        let MasterFrames::Raw(flats) = &light.flats else {
            continue;
        };
        for group in groups_of(&mut flats.iter()).into_keys() {
            let entry = uses.entry(group.to_string()).or_default();
            entry.lights.add(&light.basis);
            let project = entry
                .projects
                .entry(light.project)
                .or_insert_with(|| ProjectLights {
                    project_id: light.project,
                    name: names.get(&light.project).cloned(),
                    lights: LightCounts::default(),
                    image_ids: Vec::new(),
                    flagged_ids: Vec::new(),
                });
            project.lights.add(&light.basis);
            project.image_ids.push(light.image_id);
            if light.basis.flags() {
                project.flagged_ids.push(light.image_id);
            }
        }
    }
    let groups = uses
        .into_iter()
        .map(|(key, entry)| GroupUse {
            key,
            masters: entry.masters,
            lights: entry.lights,
            projects: entry.projects.into_values().collect(),
        })
        .collect();
    (groups, matched)
}

/// The catalog's projects, by id; none when it has no project table.
fn project_ids(conn: &Connection) -> Vec<ProjectId> {
    conn.prepare("SELECT Id FROM project ORDER BY Id")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<ProjectId>>>()
        })
        .unwrap_or_default()
}

/// What an answer is worked out from: the library as matching reads it
/// (each frame's identity, file, validity mark and whether it is kept out;
/// the recorded masters; flat grouping's measurements; the settings),
/// every project's lights and names
/// ([`psf_stacking::calibration::project_scope::catalog_revision`]), and when each
/// project's headers were kept. Grading the library in the background
/// moves it only where a grade keeps a frame out or lets one back in.
fn revision(conn: &Connection, ctx: &dyn StackCatalog) -> anyhow::Result<String> {
    let mut hasher = Sha256::new();
    hasher.update(psf_stacking::calibration::project_scope::catalog_revision(
        conn,
    )?);
    for project in project_ids(conn) {
        let stamp = crate::health::headers_stamp(&ctx.catalog().cache_dir_path, project);
        hasher.update(format!("\x1e{project}\x1f{stamp}"));
    }
    Ok(hasher.finalize()[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// What [`work_out`] reads from the catalog.
struct UseRead {
    aliases: HashMap<String, String>,
    frame_groups: crate::flat_groups::FrameGroups,
    snapshot: LibrarySnapshot,
    masters: Vec<psf_stacking::calibration::browse::RecordedLibraryMaster>,
    names: HashMap<ProjectId, String>,
    pending: usize,
    unread: usize,
    kept: Vec<(ProjectId, ImageId, FrameMeta)>,
}

/// The flat groups, the library and each project's lights with a kept
/// header; `None` when the catalog has no flat groups.
fn read_use(
    ctx: &dyn StackCatalog,
    conn: &Connection,
    tree: &psf_stacking::directory_tree::DirectoryTree,
) -> anyhow::Result<Option<UseRead>> {
    let (view, frame_groups) = crate::flat_groups::build_view_with_frames(conn)?;
    if !view.available {
        return Ok(None);
    }
    let aliases = crate::flat_groups::aliases_of(&view);
    let snapshot = LibrarySnapshot::load(conn)?;
    let masters = browse::recorded_masters(conn)?;
    let names = crate::project_names(conn);
    // Lights' nights as Images names them, at the server's setting.
    let nights = psf_stacking::calibration::LightNights::load(conn, None);
    let mut pending = 0;
    let mut unread = 0;
    let mut kept: Vec<(ProjectId, ImageId, FrameMeta)> = Vec::new();
    for project in project_ids(conn) {
        let (lights, missing) =
            psf_stacking::calibration::project_lights(conn, project, tree, &nights)?;
        unread += missing;
        let headers = crate::health::kept_headers(&ctx.catalog().cache_dir_path, project);
        for light in lights {
            match headers.get(&light.image_id) {
                Some(header) if header.path == light.path && header.meta.readable => {
                    kept.push((project, light.image_id, header.meta.clone()));
                }
                Some(header) if header.path == light.path => unread += 1,
                _ => pending += 1,
            }
        }
    }
    Ok(Some(UseRead {
        aliases,
        frame_groups,
        snapshot,
        masters,
        names,
        pending,
        unread,
        kept,
    }))
}

/// Work the answer out. Blocking; for the background refresh only.
fn work_out<H: CalibrationHost>(
    state: &H,
    ctx: &dyn StackCatalog,
) -> anyhow::Result<FlatGroupUseView> {
    let tree = ctx.directory_tree()?;
    // The catalog's part in one read; lights are matched after it.
    let Some(read) = ctx
        .catalog()
        .read_blocking(|conn| read_use(ctx, conn, &tree))?
    else {
        return Ok(FlatGroupUseView {
            computed: true,
            ..FlatGroupUseView::default()
        });
    };
    let UseRead {
        aliases,
        frame_groups,
        snapshot,
        masters,
        names,
        pending,
        unread,
        kept,
    } = read;
    let budget = psf_stacking::concurrency::plan_workers(
        None,
        &state.worker_policy(),
        Priority::Background,
        None,
    );
    let lease = state.lease_workers(Priority::Background, budget.workers);
    let pool = ComputePool::take("flat-group-use", lease.workers)?;
    let matched: Vec<MatchedLight> = pool.install(|| {
        kept.par_iter()
            .map(|(project, image_id, meta)| {
                while state.interactive_job_active() && !state.shutdown().is_stopping() {
                    std::thread::sleep(YIELD_POLL);
                }
                anyhow::ensure!(!state.shutdown().is_stopping(), "the server is stopping");
                Ok(match_light(&snapshot, *project, *image_id, meta))
            })
            .collect::<anyhow::Result<_>>()
    })?;
    let (groups, lights) = tally(&frame_groups, &masters, &names, matched);
    Ok(FlatGroupUseView {
        computed: true,
        groups,
        lights,
        pending,
        unread,
        aliases,
        ..FlatGroupUseView::default()
    })
}

/// How an answer is worked out: [`work_out`], or a stand-in in tests.
type Work<H> = Arc<dyn Fn(&H, &dyn StackCatalog) -> anyhow::Result<FlatGroupUseView> + Send + Sync>;

/// A kept answer, with the revision it was worked out at.
type Kept = (String, Arc<FlatGroupUseView>);

/// The last failure to work out an answer at one revision.
#[derive(Debug, Clone)]
struct Failure {
    revision: String,
    error: String,
    at: Instant,
    /// Failures in a row at this revision.
    attempts: u32,
}

impl Failure {
    /// How long to wait before trying this revision again: doubling from
    /// [`RETRY_FIRST`] up to [`RETRY_MOST`].
    fn wait(&self) -> Duration {
        RETRY_FIRST
            .saturating_mul(1 << self.attempts.saturating_sub(1).min(8))
            .min(RETRY_MOST)
    }
}

/// The first wait after a failed refresh, and the longest.
const RETRY_FIRST: Duration = Duration::from_secs(10);
const RETRY_MOST: Duration = Duration::from_secs(10 * 60);

/// Refreshes of what the flat groups feed, run on one thread per catalog.
pub struct FlatGroupUse<H>(PhantomData<fn() -> H>);

type Job<H> = CatalogJob<FlatGroupUse<H>>;

/// One catalog's answer and the refresh that keeps it current.
pub struct Queue<H> {
    /// The answer, with the revision it was worked out at.
    kept: Option<Kept>,
    /// The last failure, until an answer is worked out.
    failed: Option<Failure>,
    /// The refresh asked for, until the runner starts it.
    pending: Option<Refresh<H>>,
    /// A refresh is queued or running.
    refreshing: bool,
}

impl<H> Default for Queue<H> {
    fn default() -> Self {
        Self {
            kept: None,
            failed: None,
            pending: None,
            refreshing: false,
        }
    }
}

/// A refresh at one revision.
pub struct Refresh<H> {
    revision: String,
    ctx: Arc<dyn StackCatalog>,
    work: Work<H>,
}

impl<H: CalibrationHost> CatalogWork for FlatGroupUse<H> {
    type Host = H;
    type Key = psf_guard_core::catalog::CatalogKey;
    type Queue = Queue<H>;
    type Status = ();
    type Item = Refresh<H>;
    const RUNNER: &'static str = "flat-group-use";
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = Some("flat group use");

    fn next(
        _: &H,
        _: &psf_guard_core::catalog::CatalogKey,
        queue: &mut Queue<H>,
        _: Instant,
    ) -> Step<Refresh<H>> {
        queue.pending.take().map_or(Step::Exit, Step::Run)
    }

    fn run(
        state: &Arc<H>,
        path: &psf_guard_core::catalog::CatalogKey,
        job: &Job<H>,
        refresh: Refresh<H>,
        _: &Stop,
    ) {
        let outcome = (refresh.work)(state, &refresh.ctx);
        let mut queue = job.queue();
        settle(
            &mut queue,
            &psf_guard_core::catalog::CatalogKey::from_registry(path),
            refresh.revision,
            outcome,
        );
        queue.refreshing = false;
    }

    fn has_work(queue: &Queue<H>) -> bool {
        queue.pending.is_some()
    }

    fn runner_failed(queue: &mut Queue<H>, _: &mut ()) {
        queue.pending = None;
        queue.refreshing = false;
    }
}

/// The job of the catalog at `path`.
fn job<H: CalibrationHost>(state: &H, path: &psf_guard_core::catalog::CatalogKey) -> Arc<Job<H>> {
    state.calibration_jobs().flat_group_use.job(path)
}

fn kept<H: CalibrationHost>(state: &H, path: &psf_guard_core::catalog::CatalogKey) -> Option<Kept> {
    job(state, path).queue().kept.clone()
}

fn failure<H: CalibrationHost>(
    state: &H,
    path: &psf_guard_core::catalog::CatalogKey,
) -> Option<Failure> {
    job(state, path).queue().failed.clone()
}

/// Whether a refresh of what the flat groups feed in the catalog at `path`
/// runs now.
pub fn refreshing<H: CalibrationHost>(
    state: &H,
    path: &psf_guard_core::catalog::CatalogKey,
) -> bool {
    state
        .calibration_jobs()
        .flat_group_use
        .existing(path)
        .is_some_and(|job| job.queue().running())
}

/// Keep what one refresh came to: its answer, or its failure at `revision`.
fn settle<H>(
    queue: &mut Queue<H>,
    path: &psf_guard_core::catalog::CatalogKey,
    revision: String,
    outcome: anyhow::Result<FlatGroupUseView>,
) {
    match outcome {
        Ok(view) => {
            queue.kept = Some((revision, Arc::new(view)));
            queue.failed = None;
        }
        Err(error) => {
            let error = format!("{error:#}");
            let attempts = queue
                .failed
                .as_ref()
                .filter(|last| last.revision == revision)
                .map_or(1, |last| last.attempts + 1);
            tracing::warn!(
                "Could not work out what the flat groups feed in {path} (attempt {attempts}): {error}"
            );
            queue.failed = Some(Failure {
                revision,
                error,
                at: Instant::now(),
                attempts,
            });
        }
    }
}

/// Work out the answer at `revision` in the background, unless a refresh
/// is queued or runs, or the server is stopping. Whether one is queued or
/// runs now.
fn start_refresh<H: CalibrationHost>(
    state: &Arc<H>,
    ctx: &Arc<dyn StackCatalog>,
    revision: String,
    work: Work<H>,
) -> bool {
    if state.shutdown().is_stopping() {
        return false;
    }
    let uses = &state.calibration_jobs().flat_group_use;
    uses.request(state, &ctx.catalog().key(), |queue| {
        if !queue.refreshing {
            queue.refreshing = true;
            queue.pending = Some(Refresh {
                revision,
                ctx: Arc::clone(ctx),
                work,
            });
        }
        true
    })
}

/// The kept answer when current. Otherwise the last one, or a pending one,
/// marked `refreshing` while one background refresh works out the next;
/// after a failure at this revision, with its error, and no new attempt
/// until a growing wait has passed. Blocking, but never long: it reads
/// only what the revision needs.
fn use_of_with<H: CalibrationHost>(
    state: &Arc<H>,
    ctx: &Arc<dyn StackCatalog>,
    work: Work<H>,
) -> anyhow::Result<FlatGroupUseView> {
    let revision = ctx.catalog().read_blocking(|conn| revision(conn, ctx))?;
    let kept = kept(&**state, &ctx.catalog().key());
    if let Some((kept_revision, view)) = &kept
        && *kept_revision == revision
    {
        return Ok((**view).clone());
    }
    let failed =
        failure(&**state, &ctx.catalog().key()).filter(|failed| failed.revision == revision);
    let waiting = failed
        .as_ref()
        .is_some_and(|failed| failed.at.elapsed() < failed.wait());
    let refreshing = !waiting && start_refresh(state, ctx, revision, work);
    let mut view = kept.map(|(_, view)| (*view).clone()).unwrap_or_default();
    view.refreshing = refreshing;
    view.error = failed.map(|failed| failed.error);
    Ok(view)
}

fn use_of<H: CalibrationHost>(
    state: &Arc<H>,
    ctx: &Arc<dyn StackCatalog>,
) -> anyhow::Result<FlatGroupUseView> {
    use_of_with(state, ctx, Arc::new(work_out))
}

#[derive(Debug, Default, Deserialize)]
pub struct UseQuery {
    /// Send the lights of this group, by id.
    pub group: Option<String>,
}

/// Leave the lights' ids only on the group `group` names, found as the
/// Calibration page finds it: by its own key or one of its sessions. Say
/// whether it was found, once anything is known.
fn keep_ids_of(view: &mut FlatGroupUseView, group: Option<&str>) {
    let found = group.and_then(|key| {
        view.aliases.get(key).cloned().or_else(|| {
            view.groups
                .iter()
                .any(|entry| entry.key == key)
                .then(|| key.to_string())
        })
    });
    // While a newer answer is worked out, a key the last one does not know
    // may be a group a regroup has just made: nothing is said of it yet.
    if group.is_some() && view.computed && (found.is_some() || !view.refreshing) {
        view.group_found = Some(found.is_some());
        view.group_key = found.clone();
    }
    for entry in &mut view.groups {
        if found.as_deref() == Some(entry.key.as_str()) {
            continue;
        }
        for project in &mut entry.projects {
            project.image_ids = Vec::new();
            project.flagged_ids = Vec::new();
        }
    }
}

/// `GET /api/db/{db}/calibrations/flat-groups/use?group=` — each group's
/// flat masters and the lights that take its flats, by project and by how
/// the flats were chosen; with `group`, that group's lights by id.
pub async fn get_flat_group_use<H: CalibrationHost>(
    State(state): State<Arc<H>>,
    ctx: RouteCatalog,
    Query(query): Query<UseQuery>,
) -> Result<Json<ApiResponse<FlatGroupUseView>>, AppError> {
    let ctx = Arc::clone(&ctx.0);
    let mut view = tokio::task::spawn_blocking(move || use_of(&state, &ctx))
        .await
        .map_err(|error| AppError::InternalError(format!("flat group use task failed: {error}")))?
        .map_err(|error| {
            AppError::InternalError(format!("working out what the flat groups feed: {error:#}"))
        })?;
    keep_ids_of(&mut view, query.group.as_deref());
    Ok(Json(ApiResponse::success(view)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::TestHost;
    use psf_guard_stack_preview::test_host::TestCatalog;
    use psf_stacking::test_support::write_frame;
    use psf_stacking::test_support::POLICY_LOCK;

    #[test]
    fn each_group_counts_the_lights_that_take_its_flats_and_the_masters_built_from_it() {
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        // 09-10 and 09-14 split at new dust.
        let conn = crate::flat_groups::tests::catalog_of(
            temp.path(),
            &["2026-09-10T14:0", "2026-09-14T14:0"],
            |a, b| if a.night == b.night { 0.0 } else { 0.02 },
        );
        let light = |name: &str, at: &str| {
            let path = temp.path().join(format!("{name}.fits"));
            write_frame(&path, "LIGHT", (32, 32), at, |_, _| 1_000.0);
            psf_stacking::frame_headers::read_frame_meta(&path)
        };
        // Before the change, after it, and during it with nothing to place it.
        let before = light("before", "2026-09-09T03:00:00");
        let after = light("after", "2026-09-16T03:00:00");
        let during = light("during", "2026-09-12T03:00:00");

        let (view, frame_groups) = crate::flat_groups::build_view_with_frames(&conn).unwrap();
        let family = &view.rigs[0].families[0];
        let (newer, older) = (family.groups[0].key.clone(), family.groups[1].key.clone());
        let library = browse::library_frames(&conn).unwrap();
        let snapshot = LibrarySnapshot::load(&conn).unwrap();
        let night = |night: &str| -> Vec<String> {
            library
                .frames
                .iter()
                .filter(|row| row.night.as_deref() == Some(night))
                .map(|row| row.frame.frame_uuid.clone())
                .collect()
        };
        // A master of the older night's flats.
        let sources = night("2026-09-10");
        let master = RecordedLibraryMaster {
            master_uuid: "m1".into(),
            kind: CalibrationKind::Flat,
            rig_uuid: library.frames[0].frame.rig_uuid.clone(),
            rig_name: None,
            cache_path: "/cache/flat-m1.fits".into(),
            created_at: 1,
            source_count: sources.len(),
            exposure_s: None,
            filter: None,
            camera_temp: None,
            sources: None,
            statistics: serde_json::Value::Null,
            source_uuids: sources,
        };
        let names = HashMap::from([(ProjectId(7), "M 44".to_string())]);
        let mut lights: Vec<MatchedLight> = [(1, &before), (2, &after), (3, &during)]
            .into_iter()
            .map(|(id, meta)| match_light(&snapshot, ProjectId(7), ImageId(id), meta))
            .collect();
        // A master that takes both nights' flats counts in both groups; one
        // from other software counts in none.
        let both: std::collections::BTreeSet<String> = night("2026-09-10")
            .into_iter()
            .chain(night("2026-09-14"))
            .collect();
        lights.push(MatchedLight {
            project: ProjectId(8),
            image_id: ImageId(4),
            flats: MasterFrames::Raw(both),
            basis: FlatBasis::Nearest,
        });
        lights.push(MatchedLight {
            project: ProjectId(8),
            image_id: ImageId(5),
            flats: MasterFrames::External("ext".into()),
            basis: FlatBasis::Nearest,
        });
        let (groups, matched) = tally(&frame_groups, &[master], &names, lights);
        assert_eq!(matched, 5);
        let of = |key: &str| groups.iter().find(|group| group.key == key).unwrap();
        let older = of(&older);
        assert_eq!(
            older.lights,
            LightCounts {
                total: 3,
                own: 2,
                undetermined: 1,
                ..Default::default()
            },
            "the light before, the one during the change, which keeps the nearest, and the \
             one whose master spans both"
        );
        assert_eq!(older.masters.len(), 1);
        assert_eq!(older.masters[0].in_group, 3);
        assert_eq!(older.projects.len(), 2);
        let project = &older.projects[0];
        assert_eq!(project.name.as_deref(), Some("M 44"));
        assert_eq!(project.image_ids, [1, 3].map(ImageId));
        assert_eq!(project.flagged_ids, [ImageId(3)], "the undetermined light");
        let newer = of(&newer);
        assert_eq!((newer.lights.total, newer.lights.own), (2, 2));
        assert_eq!(newer.projects[1].image_ids, [ImageId(4)]);
        assert!(newer.masters.is_empty());
    }

    /// A flat held back from the far side of a change is never in a
    /// light's master, and a master from other software the policy prefers
    /// stands in for the raw flats.
    #[test]
    fn a_lights_flat_master_leaves_out_held_back_flats_and_takes_an_adopted_master() {
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let conn = crate::flat_groups::tests::catalog_of(
            temp.path(),
            &["2026-09-10T14:0", "2026-09-14T14:0"],
            |a, b| if a.night == b.night { 0.0 } else { 0.02 },
        );
        let snapshot = LibrarySnapshot::load(&conn).unwrap();
        let mut flats: Vec<psf_stacking::calibration::CalibrationFrame> = snapshot
            .frames()
            .iter()
            .filter(|frame| frame.kind == CalibrationKind::Flat)
            .cloned()
            .collect();
        flats.sort_by_key(|frame| frame.captured_at);
        assert_eq!(flats.len(), 6);
        let (early, late) = flats.split_at(3);
        let held: Vec<String> = early.iter().map(|frame| frame.frame_uuid.clone()).collect();
        let selected = psf_stacking::calibration::CalibrationSelection {
            flat: flats.clone(),
            flat_held_back: held.clone(),
            ..Default::default()
        };
        let MasterFrames::Raw(used) = master_frames(&selected, CalibrationKind::Flat) else {
            panic!("raw flats");
        };
        assert!(!used.is_empty());
        assert!(used.iter().all(|uuid| !held.contains(uuid)), "{used:?}");
        assert!(used
            .iter()
            .all(|uuid| late.iter().any(|frame| &frame.frame_uuid == uuid)));

        let mut external = late[0].clone();
        external.frame_uuid = "external".into();
        external.is_master = true;
        let mut rules = psf_stacking::calibration::Rules::default();
        rules.external_masters = psf_stacking::calibration::ExternalMasterPolicy::Prefer;
        let selected = psf_stacking::calibration::CalibrationSelection {
            flat: [flats.clone(), vec![external]].concat(),
            rules: Arc::new(rules),
            ..Default::default()
        };
        assert_eq!(
            master_frames(&selected, CalibrationKind::Flat),
            MasterFrames::External("external".into())
        );
    }

    /// Just the Target Scheduler tables the health keys read.
    const MINIMAL_TS: &str = "
        CREATE TABLE project (Id INTEGER PRIMARY KEY, profileId TEXT, name TEXT, guid TEXT);
        CREATE TABLE target (Id INTEGER PRIMARY KEY, name TEXT, active INTEGER,
            epochcode INTEGER, projectId INTEGER, guid TEXT);
        CREATE TABLE acquiredimage (Id INTEGER PRIMARY KEY, projectId INTEGER, targetId INTEGER,
            acquireddate INTEGER, filtername TEXT, gradingStatus INTEGER, metadata TEXT,
            profileId TEXT);";

    /// Review repro: a flat master recorded after a result was kept must
    /// move the revision, or "What it feeds" never lists it.
    #[test]
    fn review_recording_a_flat_master_moves_the_revision() {
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let conn = crate::flat_groups::tests::catalog_of(
            temp.path(),
            &["2026-09-10T14:0", "2026-09-14T14:0"],
            |a, b| if a.night == b.night { 0.0 } else { 0.02 },
        );
        conn.execute_batch(MINIMAL_TS).unwrap();
        conn.execute_batch(
            "INSERT INTO project (Id, profileId, name, guid) VALUES (1, 'p', 'M42', 'pg');
             INSERT INTO target (Id, name, active, epochcode, projectId, guid)
                 VALUES (1, 'M42', 1, 0, 1, 'tg');
             INSERT INTO acquiredimage (Id, projectId, targetId, acquireddate, filtername,
                 gradingStatus, metadata, profileId)
                 VALUES (1, 1, 1, 1789000000, 'Ha', 0, '{\"FileName\":\"l.fits\"}', 'p');",
        )
        .unwrap();
        let ctx = TestCatalog::new_for_test(Connection::open_in_memory().unwrap());
        let before = revision(&conn, &ctx).unwrap();
        conn.execute(
            "INSERT INTO psf_guard_calibration_master (master_uuid, rig_uuid, kind, cache_path,
                 source_set_hash, source_count, source_frame_uuids, created_at, seiza_version,
                 cache_version, statistics_json)
             VALUES ('m1', 'r', 'flat', '/cache/m1.fits', 'h', 3, '[]', 5, 'x', 1, '{}')",
            [],
        )
        .unwrap();
        assert_ne!(
            revision(&conn, &ctx).unwrap(),
            before,
            "a new flat master leaves the kept result current"
        );
    }

    /// Review repro: a catalog with no projects has a constant revision, so
    /// a regroup never refreshes the kept masters' group keys.
    #[test]
    fn review_a_regroup_moves_the_revision_without_projects() {
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let conn = crate::flat_groups::tests::catalog_of(
            temp.path(),
            &["2026-09-10T14:0", "2026-09-14T14:0"],
            |a, b| if a.night == b.night { 0.0 } else { 0.02 },
        );
        conn.execute_batch(MINIMAL_TS).unwrap();
        let ctx = TestCatalog::new_for_test(Connection::open_in_memory().unwrap());
        let before = revision(&conn, &ctx).unwrap();
        // Measured again, now alike: one group instead of two.
        psf_stacking::calibration::flat_groups::testing::measure_as(&conn, |_, _| 0.0);
        assert_ne!(revision(&conn, &ctx).unwrap(), before);
    }

    /// Grading the library again in the background touches each frame's
    /// row and measurements, but keeps out no other frame: the answer stays.
    #[test]
    fn grading_that_keeps_out_nothing_new_leaves_the_revision() {
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let conn = crate::flat_groups::tests::catalog_of(
            temp.path(),
            &["2026-09-10T14:0", "2026-09-14T14:0"],
            |a, b| if a.night == b.night { 0.0 } else { 0.02 },
        );
        conn.execute_batch(MINIMAL_TS).unwrap();
        let ctx = TestCatalog::new_for_test(Connection::open_in_memory().unwrap());
        let quality = |grade: &str, at: i64| {
            conn.execute(
                "INSERT OR REPLACE INTO psf_guard_calibration_frame_quality
                     (frame_uuid, grade, findings_json, measured_at, graded_at, updated_at)
                 SELECT frame_uuid, ?1, ?2, ?3, ?3, ?3 FROM psf_guard_calibration_frame",
                rusqlite::params![grade, format!("[{at}]"), at],
            )
            .unwrap();
        };
        quality("ok", 1);
        let before = revision(&conn, &ctx).unwrap();
        conn.execute(
            "UPDATE psf_guard_calibration_frame SET updated_at = updated_at + 1",
            [],
        )
        .unwrap();
        quality("suspect", 2);
        assert_eq!(revision(&conn, &ctx).unwrap(), before);
        // A grade that keeps flats out does move it.
        quality("poor", 3);
        assert_ne!(revision(&conn, &ctx).unwrap(), before);
    }

    /// A regrade that keeps out nothing new moves every project's health key
    /// (a suspect grade is a finding of its own), so the health pass judges
    /// each project again and writes back the headers it read. The answer
    /// stays current: the headers keep their stamp.
    #[test]
    fn a_regrade_the_health_pass_judges_again_leaves_the_answer_current() {
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let conn = crate::flat_groups::tests::catalog_of(
            temp.path(),
            &["2026-09-10T14:0", "2026-09-14T14:0"],
            |a, b| if a.night == b.night { 0.0 } else { 0.02 },
        );
        conn.execute_batch(MINIMAL_TS).unwrap();
        conn.execute_batch(
            "INSERT INTO project (Id, profileId, name, guid) VALUES (1, 'p', 'M42', 'pg');
             INSERT INTO target (Id, name, active, epochcode, projectId, guid)
                 VALUES (1, 'M42', 1, 0, 1, 'tg');
             INSERT INTO acquiredimage (Id, projectId, targetId, acquireddate, filtername,
                 gradingStatus, metadata, profileId)
                 VALUES (1, 1, 1, 1789000000, 'Ha', 0, '{\"FileName\":\"l.fits\"}', 'p');",
        )
        .unwrap();
        let quality = |grade: &str, at: i64| {
            conn.execute(
                "INSERT OR REPLACE INTO psf_guard_calibration_frame_quality
                     (frame_uuid, grade, findings_json, measured_at, graded_at, updated_at)
                 SELECT frame_uuid, ?1, ?2, ?3, ?3, ?3 FROM psf_guard_calibration_frame",
                rusqlite::params![grade, format!("[{at}]"), at],
            )
            .unwrap();
        };
        quality("ok", 1);
        let mut ctx = TestCatalog::new_for_test(Connection::open_in_memory().unwrap());
        ctx.cache_dir_path = temp.path().join("cache");
        // The health pass keeps the light's header.
        let header = |path: &str| psf_stacking::calibration::KeptHeader {
            path: path.into(),
            size: 1,
            modified_ns: 2,
            meta: FrameMeta::default(),
        };
        let pass = |headers: BTreeMap<ImageId, psf_stacking::calibration::KeptHeader>| {
            crate::health::write_headers(&ctx.catalog().cache_dir_path, ProjectId(1), headers)
                .unwrap();
        };
        pass(BTreeMap::from([(ImageId(1), header("l.fits"))]));
        let keys = psf_stacking::calibration::health_keys(&conn).unwrap();
        let before = revision(&conn, &ctx).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        quality("suspect", 2);
        assert_ne!(
            psf_stacking::calibration::health_keys(&conn).unwrap(),
            keys,
            "the health pass judges the project again"
        );
        pass(BTreeMap::from([(ImageId(1), header("l.fits"))]));
        assert_eq!(revision(&conn, &ctx).unwrap(), before);
        // A light it reads anew does move it.
        pass(BTreeMap::from([
            (ImageId(1), header("l.fits")),
            (ImageId(2), header("m.fits")),
        ]));
        assert_ne!(revision(&conn, &ctx).unwrap(), before);
    }

    /// A `group` key the answer does not hold, as after a regroup merged
    /// its group into an older one, is said to be unknown rather than sent
    /// as a group that feeds nothing; one of a group's sessions finds it.
    #[test]
    fn an_unknown_group_key_is_told_apart_from_a_group_with_no_lights() {
        let project = ProjectLights {
            project_id: ProjectId(1),
            name: None,
            lights: LightCounts::default(),
            image_ids: vec![ImageId(7), ImageId(8)],
            flagged_ids: vec![ImageId(8)],
        };
        let view = || FlatGroupUseView {
            computed: true,
            groups: vec![
                GroupUse {
                    key: "s-new".into(),
                    masters: Vec::new(),
                    lights: LightCounts::default(),
                    projects: vec![project.clone()],
                },
                GroupUse {
                    key: "s-other".into(),
                    masters: Vec::new(),
                    lights: LightCounts::default(),
                    projects: vec![project.clone()],
                },
            ],
            aliases: HashMap::from([
                ("s-new".to_string(), "s-new".to_string()),
                ("s-merged".to_string(), "s-new".to_string()),
                ("r-merged".to_string(), "s-new".to_string()),
                ("s-other".to_string(), "s-other".to_string()),
            ]),
            ..Default::default()
        };

        let mut unknown = view();
        keep_ids_of(&mut unknown, Some("s-old"));
        let json = serde_json::to_value(&unknown).unwrap();
        assert_eq!(json["group_found"], serde_json::json!(false), "{json}");
        assert!(unknown
            .groups
            .iter()
            .all(|group| group.projects[0].image_ids.is_empty()));

        // While a newer answer is worked out, the key may be a group a
        // regroup has just made: nothing is said of it until then.
        let mut newer = view();
        newer.refreshing = true;
        keep_ids_of(&mut newer, Some("s-old"));
        assert_eq!(newer.group_found, None);
        let mut known = view();
        known.refreshing = true;
        keep_ids_of(&mut known, Some("s-new"));
        assert_eq!(known.group_found, Some(true));

        // The key of a session the group holds now: its ids, under its key.
        let mut merged = view();
        keep_ids_of(&mut merged, Some("s-merged"));
        assert_eq!(merged.group_found, Some(true));
        assert_eq!(merged.group_key.as_deref(), Some("s-new"));
        assert_eq!(merged.groups[0].projects[0].image_ids, [7, 8].map(ImageId));
        assert!(merged.groups[1].projects[0].image_ids.is_empty());

        // No group asked for: every id goes, and nothing is said.
        let mut none = view();
        keep_ids_of(&mut none, None);
        assert_eq!(none.group_found, None);
        assert!(none
            .groups
            .iter()
            .all(|g| g.projects[0].flagged_ids.is_empty()));

        // Nothing known yet: whether it is found is not said either.
        let mut pending = FlatGroupUseView::default();
        keep_ids_of(&mut pending, Some("s-new"));
        assert_eq!(pending.group_found, None);
    }

    /// A catalog on disk, with a server state and a context reading it.
    fn on_disk(temp: &std::path::Path) -> (Arc<TestHost>, Arc<dyn StackCatalog>) {
        let conn = crate::flat_groups::tests::catalog_of(
            temp,
            &["2026-09-10T14:0", "2026-09-14T14:0"],
            |a, b| if a.night == b.night { 0.0 } else { 0.02 },
        );
        let path = temp.join("catalog.sqlite");
        conn.execute("VACUUM INTO ?1", [path.to_string_lossy()])
            .unwrap();
        let mut ctx = TestCatalog::new_for_test(Connection::open_in_memory().unwrap());
        ctx.database_path = path.to_string_lossy().into_owned();
        ctx.cache_dir_path = temp.join("cache");
        let state = Arc::new(TestHost::new_for_test(
            Connection::open_in_memory().unwrap(),
        ));
        (state, Arc::new(ctx))
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..1_000 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting until {what}");
    }

    /// Holds a stand-in refresh until the test opens it.
    #[derive(Clone, Default)]
    struct Release(Arc<std::sync::atomic::AtomicBool>);

    impl Release {
        fn opened() -> Self {
            let release = Self::default();
            release.open();
            release
        }

        fn open(&self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }

        fn is_open(&self) -> bool {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn refresh_running(state: &TestHost, path: &str) -> bool {
        job(state, &psf_guard_core::catalog::CatalogKey::of(path))
            .queue()
            .refreshing
    }

    /// A stand-in for working the answer out: counts its calls, and waits
    /// for `release` before answering `outcome`.
    fn stand_in(
        calls: &Arc<std::sync::atomic::AtomicUsize>,
        release: &Release,
        fail: bool,
    ) -> Work<TestHost> {
        let (calls, release) = (Arc::clone(calls), release.clone());
        Arc::new(move |_, _| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            while !release.is_open() {
                std::thread::sleep(Duration::from_millis(2));
            }
            anyhow::ensure!(!fail, "the catalog could not be read");
            Ok(FlatGroupUseView {
                computed: true,
                lights: 3,
                ..Default::default()
            })
        })
    }

    #[test]
    fn the_first_answer_is_worked_out_once_in_the_background_and_kept() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let (state, ctx) = on_disk(temp.path());
        let calls = Arc::new(AtomicUsize::new(0));
        let release = Release::default();
        let work = stand_in(&calls, &release, false);

        // Nothing kept: answered at once, pending, with one refresh started.
        let first = use_of_with(&state, &ctx, Arc::clone(&work)).unwrap();
        assert!(!first.computed && first.refreshing && first.error.is_none());
        wait_until("the refresh starts", || calls.load(Ordering::SeqCst) == 1);
        // Asked again while it runs: no second refresh.
        let again = use_of_with(&state, &ctx, Arc::clone(&work)).unwrap();
        assert!(!again.computed && again.refreshing);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one refresh at a time");

        release.open();
        wait_until("the answer is kept", || {
            kept(&*state, &ctx.catalog().key()).is_some()
        });
        wait_until("the refresh ends", || {
            !refresh_running(&state, &ctx.catalog().database_path)
        });
        let answer = use_of_with(&state, &ctx, Arc::clone(&work)).unwrap();
        assert!(answer.computed && !answer.refreshing);
        assert_eq!(answer.lights, 3);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the kept answer is current"
        );
    }

    #[test]
    fn a_stopping_server_starts_no_refresh() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let (state, ctx) = on_disk(temp.path());
        let calls = Arc::new(AtomicUsize::new(0));
        let release = Release::opened();
        state.shutdown.begin();
        let answer = use_of_with(&state, &ctx, stand_in(&calls, &release, false)).unwrap();
        assert!(!answer.computed && !answer.refreshing);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_failed_refresh_is_said_and_tried_again_only_after_a_growing_wait() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let _lock = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let (state, ctx) = on_disk(temp.path());
        let calls = Arc::new(AtomicUsize::new(0));
        let release = Release::opened();
        let work = stand_in(&calls, &release, true);
        let path = ctx.catalog().database_path.clone();

        assert!(
            use_of_with(&state, &ctx, Arc::clone(&work))
                .unwrap()
                .refreshing
        );
        wait_until("the failure is kept", || {
            failure(&*state, &psf_guard_core::catalog::CatalogKey::of(&path)).is_some()
        });
        wait_until("the refresh ends", || !refresh_running(&state, &path));
        // Polled again at once: the error, and no new attempt.
        let answer = use_of_with(&state, &ctx, Arc::clone(&work)).unwrap();
        assert!(!answer.refreshing);
        assert_eq!(
            answer.error.as_deref(),
            Some("the catalog could not be read")
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Once the wait has passed it tries again, and waits longer after.
        job(&*state, &psf_guard_core::catalog::CatalogKey::of(&path))
            .queue()
            .failed
            .as_mut()
            .unwrap()
            .at = Instant::now() - Duration::from_secs(3600);
        assert!(
            use_of_with(&state, &ctx, Arc::clone(&work))
                .unwrap()
                .refreshing
        );
        wait_until("the second failure", || {
            failure(&*state, &psf_guard_core::catalog::CatalogKey::of(&path))
                .is_some_and(|failed| failed.attempts == 2)
        });
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let failed = failure(&*state, &psf_guard_core::catalog::CatalogKey::of(&path)).unwrap();
        assert_eq!(failed.wait(), RETRY_FIRST * 2);
        assert_eq!(
            Failure {
                attempts: 20,
                ..failed
            }
            .wait(),
            RETRY_MOST,
            "the wait stops growing"
        );
    }
}
