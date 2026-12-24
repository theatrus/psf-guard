//! The build set: what Build stacks and Build channel ask for, prepared
//! into stack builds. Preparing reads the project's frames, scores them and
//! matches each light to the calibration library, then queues each build,
//! or hands back the same build already queued, running or finished.

use crate::catalog::StackCatalog;
use crate::host::StackHost;
use psf_stacking::ids::{ImageId, ProjectId, StackTarget, TargetId};
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use psf_guard_core::job_line::catalog::{CatalogJob, CatalogJobs, CatalogWork, Step};

use super::*;
use psf_stacking::ids::DatabaseId;

/// `POST /api/db/{db}/projects/{project}/stack-previews` — one build of
/// the request's images, or of the one `channel` it names. It joins the
/// line at once, as a build being prepared: `202` and that build, which a
/// client follows through `replaced_by` once it is prepared.
pub async fn start_stack_previews<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
    Json(request): Json<StackPreviewRequest>,
) -> Result<(StatusCode, Json<ApiResponse<StackPreviewJob>>), AppError> {
    validate_request(&request)?;
    let job = queue_preparation(&state, &ctx.stack_catalog(), project_id, request, false)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(ApiResponse::success(job.for_client())),
    ))
}

/// `POST /api/db/{db}/projects/{project}/stack-previews/channels` — the
/// request's images split into one build per channel, queued in channel
/// order so the header's queue lists each channel on its own. Each carries
/// its siblings' reference frames, so an unsolved channel still faces the
/// way the solved ones do; a request naming one `channel` on the single
/// route makes the same build, so the two share a cache. Channels with too
/// few frames come back together as one build that settles at once, and a
/// channel already built for this request comes back as it is.
///
/// The split happens as the request is prepared, off the request: `202` and
/// one build being prepared, whose `replaced_by` names the channel builds.
pub async fn start_stack_preview_channels<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, project_id)): Path<(DatabaseId, ProjectId)>,
    Json(request): Json<StackPreviewRequest>,
) -> Result<(StatusCode, Json<ApiResponse<Vec<StackPreviewJob>>>), AppError> {
    validate_request(&request)?;
    let job = queue_preparation(&state, &ctx.stack_catalog(), project_id, request, true)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(ApiResponse::success(vec![job.for_client()])),
    ))
}

/// Builds and compositions waiting to be previewed: one queue and one
/// runner thread per catalog, so a long preparation in one catalog never
/// holds up another's.
pub(super) struct Preparations<S>(std::marker::PhantomData<fn() -> S>);

/// One catalog's requests, in the order they were made, and those waiting
/// to be tried again.
#[derive(Default)]
pub(super) struct PreparationQueue {
    pending: VecDeque<Preparation>,
    /// Requests whose storage was not readable yet, with when to try again.
    retries: Vec<(Instant, Preparation)>,
}

impl<S: StackHost> CatalogWork for Preparations<S> {
    type Host = S;
    type Key = DatabaseId;
    type Queue = PreparationQueue;
    type Status = ();
    type Item = Preparation;
    const RUNNER: &'static str = "stack-preparation";
    /// Each preparation registers its own shutdown hold.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = None;

    fn next(
        _: &S,
        _: &DatabaseId,
        queue: &mut PreparationQueue,
        now: Instant,
    ) -> Step<Preparation> {
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut queue.retries)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        queue.retries = waiting;
        queue
            .pending
            .extend(due.into_iter().map(|(_, preparation)| preparation));
        if let Some(preparation) = queue.pending.pop_front() {
            return Step::Run(preparation);
        }
        match queue.retries.iter().map(|(at, _)| *at).min() {
            Some(at) => Step::Sleep(at - now),
            None => Step::Exit,
        }
    }

    fn run(
        state: &Arc<S>,
        _: &DatabaseId,
        _: &CatalogJob<Self>,
        preparation: Preparation,
        _: &Stop,
    ) {
        // Queueing what it prepares starts work on the async runtime.
        let _runtime = preparation.runtime.enter();
        prepare_one(state, preparation);
    }

    /// The requests stay queued; the next request starts a new runner.
    fn runner_failed(_: &mut PreparationQueue, _: &mut ()) {}
}

/// The preparation line of every catalog, and the build each request
/// waiting or being prepared became, by request, so the same click twice
/// joins one build.
pub(super) struct PreparationLine<S: StackHost> {
    catalogs: CatalogJobs<Preparations<S>>,
    by_request: Mutex<HashMap<String, String>>,
}

impl<S: StackHost> Default for PreparationLine<S> {
    fn default() -> Self {
        Self {
            catalogs: Default::default(),
            by_request: Default::default(),
        }
    }
}

impl<S: StackHost> PreparationLine<S> {
    fn by_request(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.by_request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether a catalog's runner has nothing in hand or waiting.
    #[cfg(test)]
    pub(super) fn is_idle(&self, database_id: &DatabaseId) -> bool {
        self.catalogs.existing(database_id).is_none_or(|job| {
            let queue = job.queue();
            !queue.has_runner() && queue.pending.is_empty() && queue.retries.is_empty()
        })
    }
}

/// What a request asks for.
pub(super) enum What {
    /// Stack builds: one per channel (Build stacks), or one.
    Mono {
        request: Box<StackPreviewRequest>,
        split: bool,
    },
    /// A color composition of a target's channel stacks.
    Color(Box<color::StackColorRequest>),
}

impl What {
    /// What identifies a request: the same click twice is one build.
    fn key(&self, database_id: &DatabaseId, project_id: ProjectId) -> String {
        let mut hasher = Sha256::new();
        hasher.update(database_id.as_str().as_bytes());
        hasher.update(project_id.to_le_bytes());
        match self {
            Self::Mono { request, split } => {
                let mut request = request.clone();
                request.image_ids.sort_unstable();
                hasher.update([u8::from(*split)]);
                hasher.update(serde_json::to_vec(&request).unwrap_or_default());
            }
            Self::Color(request) => {
                hasher.update(b"color");
                hasher.update(serde_json::to_vec(request).unwrap_or_default());
            }
        }
        hex_digest(hasher)
    }

    /// Its journal entry, under the id the browser follows.
    fn origin(
        &self,
        database_id: &DatabaseId,
        project_id: ProjectId,
        job_id: &str,
        automatic: bool,
    ) -> journal::JournaledStackJob {
        match self {
            Self::Mono { request, split } => journal::JournaledStackJob::requested(
                database_id,
                project_id,
                request,
                *split,
                job_id,
                automatic,
            ),
            Self::Color(request) => journal::JournaledStackJob::color(
                database_id,
                project_id,
                request,
                Some(job_id),
                automatic,
            ),
        }
    }
}

pub(super) struct Preparation {
    job_id: String,
    request_key: String,
    ctx: Arc<dyn StackCatalog>,
    project_id: ProjectId,
    what: What,
    /// Asked for by the automatic refresh, not a person.
    automatic: bool,
    /// Until when a preparation that fails is tried again; see
    /// [`Asked::retry_until`].
    retry_until: Option<Instant>,
    cancel: Stop,
    /// The channel families of the stacks a composition names, read before
    /// it waited for its channels; see [`color::with_newest_sources`].
    families: Option<BTreeMap<color::StackColorRole, color::SourceFamily>>,
    /// It waited for its target's channels to build.
    waited: bool,
    /// The server's async runtime: queueing what it prepares starts work
    /// there.
    runtime: tokio::runtime::Handle,
}

/// A build or composition asked for: by a click, or by the job journal after
/// a restart.
pub(super) struct Asked {
    pub(super) project_id: ProjectId,
    pub(super) what: What,
    /// Asked for by the automatic refresh, not a person.
    pub(super) automatic: bool,
    /// The id the browser follows, for one the journal puts back.
    pub(super) job_id: Option<String>,
    /// Until when a preparation that fails is tried again. One the journal
    /// puts back may find its storage not mounted yet; a click fails at
    /// once and says why.
    pub(super) retry_until: Option<Instant>,
}

/// Put a person's build in the line as being prepared, and see that a
/// runner prepares it. Nothing is read from the catalog or storage here.
pub(super) fn queue_preparation<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
    request: StackPreviewRequest,
    split: bool,
) -> Result<StackPreviewJob, AppError> {
    let job_id = queue(
        state,
        ctx,
        Asked {
            project_id,
            what: What::Mono {
                request: Box::new(request),
                split,
            },
            automatic: false,
            job_id: None,
            retry_until: None,
        },
    )?;
    state
        .stack_previews()
        .get(&job_id)
        .ok_or_else(|| AppError::InternalError("the queued build is gone".into()))
}

/// Put a person's color composition in the line as being prepared, as
/// [`queue_preparation`] does a build.
pub(super) fn queue_color_preparation<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
    request: color::StackColorRequest,
) -> Result<color::StackColorJob, AppError> {
    let job_id = queue(
        state,
        ctx,
        Asked {
            project_id,
            what: What::Color(Box::new(request)),
            automatic: false,
            job_id: None,
            retry_until: None,
        },
    )?;
    state
        .stack_previews()
        .get_color(&job_id)
        .ok_or_else(|| AppError::InternalError("the queued composition is gone".into()))
}

/// Put a build or composition in the line as being prepared: its place in
/// the line and its journal entry are kept from now on, so a restart puts
/// it back where it was. A runner prepares it, and what it becomes takes
/// its place. Returns its id.
pub(super) fn queue<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    asked: Asked,
) -> Result<String, AppError> {
    let manager = state.stack_previews();
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|_| AppError::InternalError("No runtime to prepare the stack build on".into()))?;
    let request_key = asked.what.key(&ctx.catalog().id, asked.project_id);
    let mut line = manager.preparing.by_request();
    if let Some(job_id) = line
        .get(&request_key)
        .filter(|job_id| manager.job_state(job_id) == Some(StackJobState::Preparing))
    {
        return Ok(job_id.clone());
    }
    let job_id = asked
        .job_id
        .clone()
        .unwrap_or_else(|| slot_id(&request_key));
    let inserted = match &asked.what {
        What::Mono { request, .. } => {
            let mut job =
                preparing_job(&ctx.catalog().id, asked.project_id, request, job_id.clone());
            job.automatic = asked.automatic;
            manager.insert(job)
        }
        What::Color(request) => {
            let mut job = color::preparing_color_job(
                &ctx.catalog().id,
                asked.project_id,
                request,
                job_id.clone(),
            );
            job.automatic = asked.automatic;
            manager.insert_color(job)
        }
    };
    if !inserted {
        return Err(AppError::BadRequest(format!(
            "At most {MAX_QUEUED_JOBS} stack builds may wait at once, and \
             {MAX_REMEMBERED_JOBS} may be running or kept"
        )));
    }
    let cancel = manager.track_job(&job_id);
    manager.remember_origin(
        &job_id,
        asked.what.origin(
            &ctx.catalog().id,
            asked.project_id,
            &job_id,
            asked.automatic,
        ),
    );
    // A build being prepared holds every target of its project: which
    // channels it stacks is not known yet.
    let holds = match &asked.what {
        What::Mono { .. } => vec![project_channels_key(&ctx.catalog().id, asked.project_id)],
        What::Color(_) => Vec::new(),
    };
    manager.hold_place(&job_id, holds, asked.automatic);
    line.insert(request_key.clone(), job_id.clone());
    drop(line);
    line_up(
        state,
        Preparation {
            job_id: job_id.clone(),
            request_key,
            ctx: Arc::clone(ctx),
            project_id: asked.project_id,
            what: asked.what,
            automatic: asked.automatic,
            retry_until: asked.retry_until,
            cancel,
            families: None,
            waited: false,
            runtime,
        },
    );
    Ok(job_id)
}

/// Put a preparation at the back of its catalog's line, and start the
/// catalog's runner if none runs.
fn line_up<S: StackHost>(state: &Arc<S>, preparation: Preparation) {
    let database_id = preparation.ctx.catalog().id.clone();
    state
        .stack_previews()
        .preparing
        .catalogs
        .request(state, &database_id, |queue| {
            queue.pending.push_back(preparation)
        });
}

/// A request's own id while it is prepared: not the id what it becomes
/// gets, which depends on what preparing reads.
fn slot_id(request_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(request_key.as_bytes());
    hasher.update(new_artifact_revision().as_bytes());
    hex_digest(hasher)
}

/// The build a request is while it is prepared, under `job_id`.
fn preparing_job(
    database_id: &DatabaseId,
    project_id: ProjectId,
    request: &StackPreviewRequest,
    job_id: String,
) -> StackPreviewJob {
    let frames = format!("{} frames", request.image_ids.len());
    let label = match &request.channel {
        Some(channel) if !channel.filter_name.is_empty() => {
            format!("{} · {frames}", channel.filter_name)
        }
        _ => frames,
    };
    StackPreviewJob {
        schema_version: 2,
        job_id,
        database_id: database_id.clone(),
        project_id,
        state: StackJobState::Preparing,
        accepted_only: request.accepted_only,
        created_unix_seconds: chrono::Utc::now().timestamp(),
        artifact_revision: String::new(),
        cache_version: STACK_PREVIEW_CACHE_VERSION,
        stacking_version: SEIZA_STACKING_OUTPUT_VERSION.into(),
        order: request.order,
        scoring: scoring_from_overrides(&request.scoring),
        method: None,
        groups: Vec::new(),
        error: None,
        color_defaults: request.color_defaults.clone(),
        automatic: false,
        preparing: Some(label),
        replaced_by: Vec::new(),
    }
}

/// Preview one request: wait for its channels when it is a composition
/// whose channels still build, then prepare it and queue what it became.
/// A request whose storage is not readable yet is tried again later.
fn prepare_one<S: StackHost>(state: &Arc<S>, preparation: Preparation) {
    let Some(preparation) = wait_for_channels(state, preparation) else {
        return;
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        prepare_and_queue(state, &preparation)
    }))
    .unwrap_or_else(|_| Err("Preparing the build failed unexpectedly".into()));
    if let Err(error) = &outcome
        && preparation
            .retry_until
            .is_some_and(|until| Instant::now() < until)
        && !preparation_stopped(state.as_ref(), &preparation)
    {
        tracing::info!("A queued stack build will be prepared again: {error}");
        retry_later(state, preparation);
        return;
    }
    end_preparation(state, &preparation, outcome);
}

/// Hold a composition back while builds of its target's channels are
/// queued, running or being prepared, so it composes from their new stacks.
/// Returns `None` when the composition waits: it joins the quick lane,
/// blocked by its target's channel keys, and goes back to its catalog's
/// preparation line when no build holds them.
fn wait_for_channels<S: StackHost>(
    state: &Arc<S>,
    mut preparation: Preparation,
) -> Option<Preparation> {
    let What::Color(request) = &preparation.what else {
        return Some(preparation);
    };
    let manager = state.stack_previews();
    let database_id = preparation.ctx.catalog().id.clone();
    let keys = vec![
        channel_key(&database_id, preparation.project_id, request.target_id),
        project_channels_key(&database_id, preparation.project_id),
    ];
    if preparation_stopped(state.as_ref(), &preparation) || !manager.line.holds_any(&keys) {
        return Some(preparation);
    }
    // The stacks it names, as they stand before their channels rebuild.
    if preparation.families.is_none() {
        preparation.families = Some(color::named_families(
            &preparation.ctx,
            preparation.project_id,
            request,
        ));
    }
    manager.update_color(&preparation.job_id, |job| {
        job.phase = "Waiting for the channel builds to finish".into();
    });
    // A person waits for these builds: automatic ones among them become
    // the person's, so they run ahead of other automatic work and while
    // the person's other work runs.
    if !preparation.automatic {
        for holder in manager.line.holders_of(&keys) {
            if manager.is_automatic(&holder) {
                manager.adopt(&holder);
            }
        }
    }
    let tier = super::tier_of(preparation.automatic);
    let entry = super::Entry::new(
        preparation.job_id.clone(),
        super::Lane::Quick,
        preparation.cancel.clone(),
        Box::new(ChannelWait::<S>(preparation, std::marker::PhantomData)),
    )
    .blocked_by(keys)
    .tier(tier);
    super::submit_entry(state, entry, None);
    None
}

/// A composition waiting in the quick lane for its target's channel builds.
/// When the line runs it, no build holds the channels, and the composition
/// goes back to its catalog's preparation line to be prepared from the new
/// stacks. A stopped composition goes back too, and preparation ends it.
struct ChannelWait<S>(Preparation, std::marker::PhantomData<fn() -> S>);

impl<S: StackHost> super::Task<S> for ChannelWait<S> {
    fn what(&self) -> &'static str {
        "a color composition"
    }

    fn run(self: Box<Self>, state: &Arc<S>, _worker: &super::Worker<'_, S>) {
        let mut preparation = self.0;
        preparation.waited = true;
        line_up(state, preparation);
    }

    fn stopped(self: Box<Self>, state: &Arc<S>) {
        line_up(state, self.0);
    }
}

/// Prepare it again in a minute, keeping its place and journal entry
/// meanwhile. A stop leaves it in the journal for the next start.
fn retry_later<S: StackHost>(state: &Arc<S>, preparation: Preparation) {
    let database_id = preparation.ctx.catalog().id.clone();
    let due = Instant::now() + journal::RETRY_EVERY;
    state
        .stack_previews()
        .preparing
        .catalogs
        .request(state, &database_id, |queue| {
            queue.retries.push((due, preparation))
        });
}

/// Whether a preparation was stopped, or the server is stopping.
fn preparation_stopped<S: StackHost>(state: &S, preparation: &Preparation) -> bool {
    preparation.cancel.requested() || state.shutdown().is_stopping()
}

/// Prepare one request and queue what it became, or hand back the same
/// builds already queued, running or finished. `None` when it was stopped.
fn prepare_and_queue<S: StackHost>(
    state: &Arc<S>,
    preparation: &Preparation,
) -> Result<Option<Vec<String>>, String> {
    if preparation_stopped(state.as_ref(), preparation) {
        return Ok(None);
    }
    // A person is waiting on it, and the server's stop waits for it.
    let _person = (!preparation.automatic)
        .then(|| state.begin_named_interactive_job("preparing a stack build"));
    let _hold = state.shutdown().hold("preparing a stack build");
    let placement = Placement {
        automatic: preparation.automatic,
        slot: Some(&preparation.job_id),
        preview: PreviewChannels::Single,
    };
    let (ctx, project_id) = (&preparation.ctx, preparation.project_id);
    let (request, split) = match &preparation.what {
        What::Mono { request, split } => (request, *split),
        What::Color(request) => {
            // One that waited for its channels takes the stacks they made.
            let request = match &preparation.families {
                Some(families) if preparation.waited => {
                    color::with_newest_sources(ctx, project_id, request, families)
                }
                _ => (**request).clone(),
            };
            let prepared = color::prepare_color_job_with_mosaic_solve(
                state.as_ref(),
                ctx,
                project_id,
                &request,
                super::job_priority(placement.automatic),
            )
            .map_err(|error| error.message())?;
            if preparation_stopped(state.as_ref(), preparation) {
                return Ok(None);
            }
            let job =
                color::start_prepared_color(state, ctx, project_id, &request, prepared, placement)
                    .map_err(|error| error.message())?;
            return Ok(Some(vec![job.job_id]));
        }
    };
    let comets = state.astrometry().minor_body_catalog().ok();
    let catalogs = Catalogs {
        comets: comets.as_deref(),
        stars: fused_channel::stars_installed(state.astrometry()),
    };
    let parts = if split {
        prepare_channels(ctx, project_id, request, None, catalogs)
    } else {
        prepare_job(ctx, project_id, request, catalogs)
            .map(|prepared| vec![((**request).clone(), prepared)])
    }
    .map_err(|error| error.message())?;
    if preparation_stopped(state.as_ref(), preparation) {
        return Ok(None);
    }
    let mut job_ids = Vec::with_capacity(parts.len());
    // The builds this request put in the line itself, not ones already there.
    let mut queued = Vec::new();
    let mut cached = Vec::new();
    for (part_request, prepared) in parts {
        if preparation_stopped(state.as_ref(), preparation) {
            break;
        }
        // A build prepared under the id its request held is new too.
        let new = state
            .stack_previews()
            .get(&prepared.public.job_id)
            .is_none_or(|job| job.state == StackJobState::Preparing);
        let placement = Placement {
            preview: if split {
                PreviewChannels::All
            } else {
                PreviewChannels::Single
            },
            ..placement.clone()
        };
        let started = start_prepared(state, ctx, project_id, &part_request, prepared, placement)
            .map_err(|error| error.message())?;
        if new {
            queued.push(started.job.job_id.clone());
        }
        job_ids.push(started.job.job_id);
        cached.extend(started.cached);
    }
    // A stop that came while the builds were queued stops the ones this
    // request queued; builds that were already in the line keep going.
    if preparation_stopped(state.as_ref(), preparation) {
        for job_id in &queued {
            state.stack_previews().request_cancel(job_id);
        }
        return Ok(None);
    }
    // Once every channel is in line, so color waits for the ones still to
    // build rather than composing from a half-queued set.
    for job in cached {
        automatic::compose_colors_after(state, ctx, &job);
    }
    Ok(Some(job_ids))
}

/// Settle what a request was while it was prepared: replaced by what it
/// became, failed with why, or stopped.
fn end_preparation<S: StackHost>(
    state: &Arc<S>,
    preparation: &Preparation,
    outcome: Result<Option<Vec<String>>, String>,
) {
    let manager = state.stack_previews();
    let slot = &preparation.job_id;
    // One the journal put back under its own id is that one again.
    let became_itself = matches!(&outcome, Ok(Some(job_ids)) if job_ids.contains(slot));
    if !became_itself {
        let settled = |state: &mut StackJobState,
                       replaced_by: &mut Vec<String>,
                       error: &mut Option<String>| {
            match &outcome {
                // Builds already queued are the person's to follow or stop,
                // even when the stop came as they were queued.
                Ok(Some(job_ids)) => {
                    *state = StackJobState::Replaced;
                    *replaced_by = job_ids.clone();
                }
                _ if *state == StackJobState::Cancelled => {}
                Ok(None) => *state = StackJobState::Cancelled,
                Err(why) => {
                    *state = StackJobState::Failed;
                    *error = Some(why.clone());
                }
            }
        };
        match preparation.what {
            What::Mono { .. } => manager.update(slot, |job| {
                job.preparing = None;
                settled(&mut job.state, &mut job.replaced_by, &mut job.error);
            }),
            What::Color(_) => manager.update_color(slot, |job| {
                job.preparing = None;
                settled(&mut job.state, &mut job.replaced_by, &mut job.error);
                job.phase = match job.state {
                    StackJobState::Replaced => "Queued".into(),
                    StackJobState::Failed => "Could not be prepared".into(),
                    _ => "Stopped before composing".into(),
                };
            }),
        }
    }
    // What it became holds its place now; one prepared under the slot's
    // own id took it.
    manager.release_place(slot);
    manager.forget_job_of(slot, &preparation.cancel);
    {
        let mut line = manager.preparing.by_request();
        if line.get(&preparation.request_key) == Some(&preparation.job_id) {
            line.remove(&preparation.request_key);
        }
    }
}

pub(super) struct Started {
    pub(super) job: StackPreviewJob,
    /// A completed build the request matched, whose color may need to
    /// follow it: its card can point back at an older build.
    pub(super) cached: Option<StackPreviewJob>,
}

/// Who a prepared build is for, and where it goes in the line.
#[derive(Clone, Default)]
pub(super) struct Placement<'a> {
    /// The automatic refresh's, not a person's: it takes no build from
    /// the refresh and stops none.
    pub(super) automatic: bool,
    /// The place its request held while it was prepared; `None` joins the
    /// back of the line.
    pub(super) slot: Option<&'a str>,
    /// Which channels the preview was prepared with, so the build is
    /// prepared the same way at its turn and keeps its id.
    pub(super) preview: PreviewChannels,
}

/// Which channels a build's preview was prepared with. A channel's id
/// depends on its siblings' reference frames, so the build is prepared at
/// its turn with the same set of channels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PreviewChannels {
    /// The request alone (`prepare_job`).
    #[default]
    Single,
    /// Every channel of the request (`prepare_channels` with no subset), as
    /// Build stacks splits it.
    All,
    /// These channels of the request, as an automatic refresh plans them.
    These(Vec<StackChannelKey>),
}

/// Prepare a build at its turn the way its preview was prepared. A request
/// for one channel is prepared beside the same sibling channels, and the
/// prepared build of that channel is returned.
pub(super) fn prepare_like_preview(
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
    request: &StackPreviewRequest,
    preview: &PreviewChannels,
    catalogs: Catalogs<'_>,
) -> Result<PreparedJob, AppError> {
    let (Some(channel), Some(only)) = (
        &request.channel,
        match preview {
            PreviewChannels::Single => None,
            PreviewChannels::All => Some(None),
            PreviewChannels::These(channels) => Some(Some(channels.as_slice())),
        },
    ) else {
        return prepare_job(ctx, project_id, request, catalogs);
    };
    let mut whole = request.clone();
    whole.channel = None;
    prepare_channels(ctx, project_id, &whole, only, catalogs)?
        .into_iter()
        .find(|(part, _)| part.channel.as_ref() == Some(channel))
        .map(|(_, prepared)| prepared)
        .map_or_else(|| prepare_job(ctx, project_id, request, catalogs), Ok)
}

/// Queue a prepared build, or hand back the same build already queued,
/// running, or finished.
pub(super) fn start_prepared<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
    request: &StackPreviewRequest,
    mut prepared: PreparedJob,
    placement: Placement,
) -> Result<Started, AppError> {
    let person = !placement.automatic;
    let manifest_path = manifest_path(&prepared.stack_root, &prepared.public.job_id);
    if let Some(existing) = state.stack_previews().get(&prepared.public.job_id)
        && (matches!(
            existing.state,
            StackJobState::Queued | StackJobState::Running
        ) || (!request.force && existing.state == StackJobState::Completed))
    {
        if existing.state == StackJobState::Completed
            && let Err(error) = persist_latest_and_reapply(state, ctx, &existing, person)
        {
            tracing::warn!("Failed to refresh latest stack preview index: {error}");
        }
        // The same build is already under way for the automatic refresh:
        // it is now the user's, and every other automatic build yields. It
        // takes the person's color defaults with it.
        let existing = if existing.automatic && person {
            state.stack_previews().adopt(&existing.job_id);
            if request.color_defaults.is_some() {
                let defaults = request.color_defaults.clone();
                state.stack_previews().update(&existing.job_id, |job| {
                    job.color_defaults = defaults;
                });
            }
            interrupt_automatic(state.as_ref());
            state
                .stack_previews()
                .get(&existing.job_id)
                .unwrap_or(existing)
        } else {
            existing
        };
        // A finished build whose previews are out of date renders them
        // again from its FITS rather than stacking again.
        if existing.state == StackJobState::Completed
            && let Some(rendering) = queue_preview_render(
                state,
                ctx,
                &existing,
                placement.automatic,
                request.color_defaults.clone(),
            )
        {
            return Ok(Started {
                job: rendering,
                cached: None,
            });
        }
        let cached = (existing.state == StackJobState::Completed).then(|| {
            let mut cached = existing.clone();
            cached.color_defaults = request.color_defaults.clone();
            cached
        });
        return Ok(Started {
            job: existing,
            cached,
        });
    }
    if !request.force
        && let Ok(bytes) = std::fs::read(&manifest_path)
        && let Ok(existing) = serde_json::from_slice::<StackPreviewJob>(&bytes)
        && existing.state == StackJobState::Completed
    {
        if let Err(error) = persist_latest_and_reapply(state, ctx, &existing, person) {
            tracing::warn!("Failed to refresh latest stack preview index: {error}");
        }
        let _ = state.stack_previews().insert(existing.clone());
        if let Some(rendering) = queue_preview_render(
            state,
            ctx,
            &existing,
            placement.automatic,
            request.color_defaults.clone(),
        ) {
            return Ok(Started {
                job: rendering,
                cached: None,
            });
        }
        let mut cached = existing.clone();
        cached.color_defaults = request.color_defaults.clone();
        return Ok(Started {
            job: existing,
            cached: Some(cached),
        });
    }

    // Real work is about to queue: the user's build takes the worker.
    if person {
        interrupt_automatic(state.as_ref());
    }
    prepared.public.automatic = placement.automatic;
    let response = prepared.public.clone();
    if !state.stack_previews().insert(response.clone()) {
        return Err(AppError::BadRequest(format!(
            "At most {MAX_QUEUED_JOBS} stack builds may wait at once, and \
             {MAX_REMEMBERED_JOBS} may be running or kept"
        )));
    }
    let origin = journal::JournaledStackJob::mono(
        &ctx.catalog().id,
        project_id,
        request,
        &response,
        placement.automatic,
    );
    enqueue_job(
        Arc::clone(state),
        prepared,
        request,
        origin,
        placement.slot,
        placement.preview,
    );
    Ok(Started {
        job: response,
        cached: None,
    })
}

pub(super) fn validate_request(request: &StackPreviewRequest) -> Result<(), AppError> {
    if request.mosaic && request.north_up {
        return Err(AppError::BadRequest(
            "Mosaics use Seiza's expanded canvas; north_up cannot be combined with mosaic".into(),
        ));
    }
    if request.image_ids.len() < 2 {
        return Err(AppError::BadRequest(
            "Stack previews require at least two image IDs".into(),
        ));
    }
    if request.image_ids.len() > MAX_REQUEST_IMAGES {
        return Err(AppError::BadRequest(format!(
            "Stack preview requests are limited to {MAX_REQUEST_IMAGES} images"
        )));
    }
    let unique = request.image_ids.iter().copied().collect::<HashSet<_>>();
    if unique.len() != request.image_ids.len() {
        return Err(AppError::BadRequest(
            "Stack preview image IDs must be unique".into(),
        ));
    }
    Ok(())
}

pub(super) fn prepare_job(
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
    request: &StackPreviewRequest,
    catalogs: Catalogs<'_>,
) -> Result<PreparedJob, AppError> {
    let Some(channel) = &request.channel else {
        return prepare_whole(ctx, project_id, request, None, catalogs).map(|(job, _)| job);
    };
    prepare_channels(
        ctx,
        project_id,
        request,
        Some(std::slice::from_ref(channel)),
        catalogs,
    )?
    .pop()
    .map(|(_, job)| job)
    .ok_or_else(|| AppError::BadRequest("No image in this request is in that channel".into()))
}

/// What one group hashes to, so its build can stand alone: the shared
/// settings and that group's own frames.
pub(super) struct GroupIdentity {
    key: StackChannelKey,
    hash: String,
}

/// The request split into one build per channel, each with the reference
/// frames of the same target's other channels for the pier-side vote.
/// Their image ids and source fingerprints are part of each build's
/// identity, since they can change which way an unsolved channel faces;
/// only the same target's channels count, so a build is the same whether
/// the request covered the project or that target. With `only`, just those
/// channels, even ones with too few frames to stack; without it, channels
/// with too few frames come back together in one build that settles at once.
pub(super) fn prepare_channels(
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
    request: &StackPreviewRequest,
    only: Option<&[StackChannelKey]>,
    catalogs: Catalogs<'_>,
) -> Result<Vec<(StackPreviewRequest, PreparedJob)>, AppError> {
    let mut whole_request = request.clone();
    whole_request.channel = None;
    let (whole, identities) = prepare_whole(ctx, project_id, &whole_request, only, catalogs)?;
    let buildable = whole
        .groups
        .iter()
        .map(|group| group.frames.len() >= 2)
        .collect::<Vec<_>>();
    let peer_frames = whole
        .groups
        .iter()
        .map(|group| group.frames.first().cloned())
        .collect::<Vec<_>>();
    let targets = identities
        .iter()
        .map(|identity| identity.key.target_id)
        .collect::<Vec<_>>();
    let PreparedJob {
        public,
        groups,
        orientation_peers: _,
        stack_root,
        calibration_root,
        north_up,
        order,
    } = whole;
    let mut channels = Vec::new();
    let mut skipped_images = Vec::new();
    for (((group, mut status), identity), position) in groups
        .into_iter()
        .zip(public.groups.iter().cloned())
        .zip(identities)
        .zip(0..)
    {
        if let Some(only) = only
            && !only.contains(&identity.key)
        {
            continue;
        }
        if only.is_none() && !buildable[position] {
            skipped_images.extend(status.input_images.iter().map(|image| image.image_id));
            continue;
        }
        let peers = peer_frames
            .iter()
            .enumerate()
            .filter(|(other, _)| {
                *other != position && buildable[*other] && targets[*other] == identity.key.target_id
            })
            .filter_map(|(_, frame)| frame.clone())
            .collect::<Vec<_>>();
        let mut hasher = Sha256::new();
        hasher.update(identity.hash.as_bytes());
        hasher.update(b"\0orientation-peers\0");
        for peer in &peers {
            hasher.update(peer.image_id.to_le_bytes());
            hasher.update(peer.source_fingerprint.as_bytes());
        }
        let job_id = hex_digest(hasher);
        status.index = 0;
        if status.state == StackGroupState::Queued {
            status.preview_url = Some(format!(
                "/api/db/{}/stack-previews/{job_id}/0/preview?v={}",
                ctx.catalog().id.as_str(),
                public.artifact_revision
            ));
            status.fits_url = Some(format!(
                "/api/db/{}/stack-previews/{job_id}/0/fits?v={}",
                ctx.catalog().id.as_str(),
                public.artifact_revision
            ));
        }
        let mut channel_public = public.clone();
        channel_public.job_id = job_id;
        channel_public.groups = vec![status];
        let mut channel_request = whole_request.clone();
        channel_request.channel = Some(identity.key);
        channels.push((
            channel_request,
            PreparedJob {
                public: channel_public,
                groups: vec![PreparedGroup { index: 0, ..group }],
                orientation_peers: peers,
                stack_root: stack_root.clone(),
                calibration_root: calibration_root.clone(),
                north_up,
                order,
            },
        ));
    }
    if !skipped_images.is_empty() {
        let mut skipped_request = whole_request.clone();
        skipped_request.image_ids = skipped_images;
        let skipped = prepare_whole(ctx, project_id, &skipped_request, None, catalogs)?.0;
        channels.push((skipped_request, skipped));
    }
    Ok(channels)
}

/// What a stack made on a comet records. 1: the comet's motion and the
/// moment the stack holds it, which a color picture needs.
const COMET_STACK_VERSION: u32 = 1;

/// The comet a target's frames are also stacked on.
struct TargetComet {
    name: String,
    /// The comet's orbit as the catalog gives it, so a catalog update that
    /// changes this comet's orbit builds its stacks again.
    catalog_fingerprint: String,
}

/// The comets of `target_ids` that the catalog has: a target someone marked
/// as a comet, or one named for a comet, unless someone marked it as not one.
fn target_comets(
    conn: &rusqlite::Connection,
    catalog: Option<&seiza::minor_bodies::MinorBodyCatalog>,
    target_ids: impl IntoIterator<Item = TargetId>,
) -> Result<HashMap<TargetId, TargetComet>, AppError> {
    let Some(catalog) = catalog else {
        return Ok(HashMap::new());
    };
    let mut comets = HashMap::new();
    for target_id in target_ids {
        let Some(name) =
            psf_guard_frames::comet_targets::target_comet(conn, Ok(catalog), target_id)?.comet
        else {
            continue;
        };
        // A marked comet the catalog no longer has is stacked on the stars
        // only; its card on the Stacks page explains why.
        let Ok(body) = psf_stacking::comet::find(catalog, &name) else {
            continue;
        };
        let catalog_fingerprint = format!(
            "{:?}",
            (
                body.epoch_jd,
                body.q_or_a,
                body.eccentricity,
                body.inclination_deg,
                body.node_deg,
                body.arg_perihelion_deg,
                body.mean_anomaly_deg,
            )
        );
        comets.insert(
            target_id,
            TargetComet {
                name: body.name.clone(),
                catalog_fingerprint,
            },
        );
    }
    Ok(comets)
}

/// Prepare every channel of the request as one build, and say what each
/// group hashes to on its own. With `fingerprint_only`, the costly
/// calibration fingerprint is taken for that channel alone: the others only
/// lend their reference frames.
pub(super) fn prepare_whole(
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
    request: &StackPreviewRequest,
    fingerprint_only: Option<&[StackChannelKey]>,
    catalogs: Catalogs<'_>,
) -> Result<(PreparedJob, Vec<GroupIdentity>), AppError> {
    let flat_star_masking = psf_stacking::calibration::flat_star_masking_enabled();
    let scoring = scoring_from_overrides(&request.scoring);
    let requested = request.image_ids.iter().copied().collect::<HashSet<_>>();
    let (project_images, framing_by_image, mapped_sources, exposure_groups, mosaic, target_comets) =
        ctx.catalog().read_blocking(|conn| {
            let db = Database::new(conn);
            let exposure_groups = ctx.exposure_groups(conn, project_id, request.mosaic)?;
            let mosaic = if request.mosaic {
                Some(
                    psf_guard_mosaic::scope::project_mosaic(conn, project_id)
                        .map_err(AppError::db)?
                        .ok_or_else(|| {
                            AppError::BadRequest("This project has no mosaic panels".into())
                        })?,
                )
            } else {
                None
            };
            let images =
                psf_stacking::db::images::by_project(&db, project_id).map_err(AppError::db)?;
            if images.is_empty() {
                return Err(AppError::BadRequest(format!(
                    "Project {project_id} has no images"
                )));
            }
            let found = images
                .iter()
                .filter(|(image, _, _)| requested.contains(&image.id))
                .count();
            if found != requested.len() {
                return Err(AppError::BadRequest(
                    "Every requested image must belong to the selected project".into(),
                ));
            }
            if let Some(mosaic) = &mosaic
                && images.iter().any(|(image, _, _)| {
                    requested.contains(&image.id)
                        && !mosaic
                            .panels
                            .iter()
                            .any(|panel| panel.target_id == image.target_id)
                })
            {
                return Err(AppError::BadRequest(
                    "Every mosaic image must belong to a panel".into(),
                ));
            }
            let selected_groups = images
                .iter()
                .filter(|(image, _, _)| requested.contains(&image.id))
                .map(|(image, _, _)| (image.target_id, image.filter_name.clone()))
                .collect::<HashSet<_>>();
            let relevant = images
                .into_iter()
                .filter(|(image, _, _)| {
                    selected_groups.contains(&(image.target_id, image.filter_name.clone()))
                })
                .collect::<Vec<_>>();
            let mut resolver = FramingResolver::new(conn).map_err(AppError::db)?;
            let framing = relevant
                .iter()
                .map(|(image, _, _)| {
                    let expected = resolver.expected_for_grading(conn, image)?;
                    let planned_rotation = resolver
                        .expected_framing(conn, image)?
                        .and_then(|framing| framing.rotation_deg);
                    Ok((
                        image.id,
                        GradingFraming {
                            expected,
                            planned_rotation,
                        },
                    ))
                })
                .collect::<rusqlite::Result<HashMap<_, _>>>()
                .map_err(AppError::db)?;
            let mapped_sources = psf_guard_frames::remote_mappings::mapped_light_sources(
                conn,
                ctx.catalog().image_dir_paths.as_slice(),
                relevant.iter().map(|(image, _, _)| image),
            )?;
            let target_comets = if mosaic.is_some() {
                HashMap::new()
            } else {
                target_comets(
                    conn,
                    catalogs.comets,
                    relevant
                        .iter()
                        .map(|(image, _, _)| image.target_id)
                        .collect::<HashSet<_>>(),
                )?
            };
            Ok::<_, AppError>((
                relevant,
                framing,
                mapped_sources,
                exposure_groups,
                mosaic,
                target_comets,
            ))
        })?;

    let quality = quality_results(
        ctx,
        &project_images,
        &framing_by_image,
        &mapped_sources,
        &scoring,
    );
    let quality_by_id = quality
        .into_iter()
        .map(|result| (result.image_id, result))
        .collect::<HashMap<_, _>>();

    type StackGroupKey = (StackTarget, String, String, Option<String>);
    type ScoredImages = Vec<(AcquiredImage, ImageQualityResult, String)>;
    let mut grouped: BTreeMap<StackGroupKey, ScoredImages> = BTreeMap::new();
    for (image, _project_name, target_name) in project_images {
        if !requested.contains(&image.id) {
            continue;
        }
        let scored = quality_by_id
            .get(&image.id)
            .cloned()
            .unwrap_or_else(|| fallback_quality(image.id));
        grouped
            .entry((
                StackTarget::new(project_id, image.target_id, request.mosaic),
                mosaic
                    .as_ref()
                    .map(|m| format!("{} mosaic", m.name))
                    .unwrap_or_else(|| target_name.clone()),
                image.filter_name.clone(),
                exposure_groups
                    .by_image
                    .get(&image.id)
                    .map(|group| group.key.clone()),
            ))
            .or_default()
            .push((image, scored, target_name));
    }

    let mut public_groups = Vec::new();
    let mut prepared_groups = Vec::new();
    let artifact_revision = new_artifact_revision();
    let method = request.method.unwrap_or_else(method::current);
    let mut hasher = Sha256::new();
    if exposure_groups.settings.split_exposure_groups {
        hasher.update(b"exposure-groups-v1\0");
    }
    hasher.update(ctx.catalog().id.as_str().as_bytes());
    hasher.update(project_id.to_le_bytes());
    hasher.update([request.accepted_only as u8]);
    hasher.update([request.north_up as u8]);
    hasher.update(STACK_PREVIEW_CACHE_VERSION.to_le_bytes());
    hasher.update(SEIZA_STACKING_OUTPUT_VERSION.as_bytes());
    hasher.update(seiza_stacking::SKY_ORIENTATION_VERSION.to_le_bytes());
    hasher.update(seiza_stacking::SKY_ORIENTATION_NAME.as_bytes());
    hasher.update(PREVIEW_MAX_DIMENSION.to_le_bytes());
    hasher.update(JOB_ID_STRETCH_VERSION.as_bytes());
    hasher.update(request.order.as_str().as_bytes());
    // Only a non-default scoring policy enters the id. Artifacts built before
    // the policy was recorded were built at the calibrated defaults, and this
    // keeps their ids — and their caches — valid rather than forcing every
    // user through one full re-integration on upgrade.
    if scoring != StackScoringSettings::default() {
        hasher.update(scoring.penalty_satellite.to_le_bytes());
        hasher.update(scoring.penalty_pointing.to_le_bytes());
        hasher.update(scoring.penalty_temporal.to_le_bytes());
        for limit in [scoring.hfr_reject_above, scoring.star_count_reject_below] {
            hasher.update([limit.is_some() as u8]);
            if let Some(limit) = limit {
                hasher.update(limit.to_le_bytes());
            }
        }
        // The HFR-rise and star-loss scales came later. They enter only
        // when one is off its default, so an artifact built under another
        // non-default policy before they existed keeps its id too.
        if scoring.penalty_hfr_rise != 1.0 || scoring.penalty_star_loss != 1.0 {
            hasher.update(b"relative-metric-scales");
            hasher.update(scoring.penalty_hfr_rise.to_le_bytes());
            hasher.update(scoring.penalty_star_loss.to_le_bytes());
        }
        // So did the star source; the default keeps earlier ids.
        if !scoring.star_source.is_default() {
            hasher.update(b"star-source");
            hasher.update(match scoring.star_source {
                psf_guard_quality::sequence_analysis::StarSource::Scan => b"scan".as_slice(),
                psf_guard_quality::sequence_analysis::StarSource::Capture => b"capture",
            });
        }
    }
    // The Seiza version above already changed every id when the method
    // became a choice, so the whole method enters every id.
    hasher.update(b"\0method\0");
    hasher.update(method.fingerprint().as_bytes());

    // Each group's own identity starts from the same settings.
    if let Some(mosaic) = &mosaic {
        hasher.update(b"\0expanded-mosaic-v1\0");
        let mut panels = mosaic
            .panels
            .iter()
            .map(|panel| panel.target_id)
            .collect::<Vec<_>>();
        panels.sort_unstable();
        for id in panels {
            hasher.update(id.to_le_bytes());
        }
    }
    let prefix = hasher.clone();
    let mut identities = Vec::new();
    // Read from the library once, for every group, when the first needs it.
    let mut matcher: Option<psf_stacking::calibration::LightMatcher> = None;
    let exclude_uncalibrated = psf_stacking::calibration::exclude_uncalibrated_enabled();
    for ((target_id, target_name, filter_name, exposure_group_key), mut entries) in grouped {
        // A comet target's channels each add a second group, stacked on
        // the comet, so groups are numbered as they are added.
        let index = public_groups.len();
        let comet = (!request.mosaic)
            .then(|| {
                target_id
                    .target()
                    .and_then(|target| target_comets.get(&target))
            })
            .flatten();
        let mut group_hasher = prefix.clone();
        // Hash the mode each channel actually stacks under, so the same
        // effective configuration lands on the same job whether it came from
        // the request-wide mode or an override.
        let group_calibration =
            request.calibration_for(target_id, &filter_name, exposure_group_key.as_deref());
        let exposure_group = entries
            .first()
            .and_then(|(image, _, _)| exposure_groups.by_image.get(&image.id))
            .cloned();
        hasher.update(target_id.to_le_bytes());
        group_hasher.update(target_id.to_le_bytes());
        hasher.update(target_name.as_bytes());
        group_hasher.update(target_name.as_bytes());
        hasher.update(filter_name.as_bytes());
        group_hasher.update(filter_name.as_bytes());
        hasher.update(group_calibration.as_str().as_bytes());
        group_hasher.update(group_calibration.as_str().as_bytes());
        if let Some(key) = &exposure_group_key {
            hasher.update(b"\0exposure-group\0");
            group_hasher.update(b"\0exposure-group\0");
            hasher.update(key.as_bytes());
            group_hasher.update(key.as_bytes());
        }
        entries.sort_by_key(|(image, _, _)| (image.acquired_date.unwrap_or(0), image.id));
        let total_candidates = entries.len();
        let input_images = entries
            .iter()
            .map(|(image, _, _)| StackInputImage {
                image_id: image.id,
                grading_status: image.grading_status,
            })
            .collect();
        let mut quality_excluded = 0usize;
        let mut missing_files = 0usize;
        let mut decisions = Vec::new();
        let mut frames = Vec::new();

        for (image, scored, source_target_name) in entries {
            if request.mosaic {
                hasher.update(image.target_id.to_le_bytes());
                group_hasher.update(image.target_id.to_le_bytes());
            }
            hasher.update(image.id.to_le_bytes());
            group_hasher.update(image.id.to_le_bytes());
            hasher.update(image.grading_status.to_le_bytes());
            group_hasher.update(image.grading_status.to_le_bytes());
            hasher.update(image.acquired_date.unwrap_or(0).to_le_bytes());
            group_hasher.update(image.acquired_date.unwrap_or(0).to_le_bytes());
            hasher.update(scored.quality_score.to_le_bytes());
            group_hasher.update(scored.quality_score.to_le_bytes());
            if let Some(reason) = scored.regrade_reason.as_deref() {
                hasher.update(reason.as_bytes());
                group_hasher.update(reason.as_bytes());
            }

            let exclusion = exclusion_reason(&image, &scored, request.accepted_only);
            if let Some(reason) = exclusion {
                quality_excluded += 1;
                decisions.push(excluded_decision(&image, &scored, reason));
                continue;
            }

            let Some(filename) =
                psf_guard_quality::nina_metadata::filename_from_metadata(&image.metadata)
            else {
                missing_files += 1;
                decisions.push(excluded_decision(
                    &image,
                    &scored,
                    "Metadata has no FITS filename".into(),
                ));
                continue;
            };
            let path = match ctx.find_frame_file(&image, &source_target_name, &filename) {
                Ok(path) => path,
                Err(AppError::Conflict(message)) => return Err(AppError::Conflict(message)),
                Err(AppError::NotFound) => {
                    missing_files += 1;
                    decisions.push(excluded_decision(
                        &image,
                        &scored,
                        "FITS file was not found".into(),
                    ));
                    continue;
                }
                Err(error) => return Err(error),
            };
            let source_fingerprint = source_fingerprint(&path);
            hasher.update(source_fingerprint.as_bytes());
            group_hasher.update(source_fingerprint.as_bytes());
            let exposure_seconds = exposure_seconds_from_metadata(&image.metadata);
            hasher.update(exposure_seconds.to_le_bytes());
            group_hasher.update(exposure_seconds.to_le_bytes());
            frames.push(PreparedFrame {
                image_id: image.id.get(),
                target_id: image.target_id.get(),
                acquired_date: image.acquired_date,
                quality_score: Some(scored.quality_score),
                path,
                source_fingerprint,
                expected_target: framing_by_image
                    .get(&image.id)
                    .and_then(|framing| framing.expected),
                exposure_seconds,
                read_fingerprint: None,
            });
        }

        let comet_exposure_group = comet.map(|_| {
            psf_guard_core::exposure_groups::ExposureGroup::on_the_comet(
                exposure_group.as_ref(),
                exposure_group_key.is_some(),
            )
        });
        let fingerprinted = fingerprint_only.is_none_or(|keys| {
            keys.iter().any(|key| {
                key.matches(target_id, &filter_name, exposure_group_key.as_deref())
                    || comet_exposure_group
                        .as_ref()
                        .is_some_and(|group| key.matches(target_id, &filter_name, Some(&group.key)))
            })
        });
        // Match each light against the library once: the fingerprint names
        // the masters for the job's identity, and, when the setting asks, a
        // light the library cannot calibrate properly is left out before the
        // reference is chosen, so it never mixes with frames that were. A channel only lending its
        // reference to a sibling's build skips both.
        let mut fingerprints: HashMap<i32, String> = HashMap::new();
        let mut headers: HashMap<i32, psf_stacking::frame_headers::FrameMeta> = HashMap::new();
        let mut uncalibrated: Vec<(i32, String)> = Vec::new();
        if !frames.is_empty() && fingerprinted {
            let directory_tree = ctx.directory_tree().map_err(AppError::db)?;
            // The library is read in one step: the header reads below go to
            // storage, which a busy server makes slow, and hold no reader.
            if matcher.is_none() {
                matcher = Some(ctx.catalog().read_blocking(|conn| {
                    psf_stacking::calibration::LightMatcher::load(conn, exclude_uncalibrated)
                        .map_err(AppError::db)
                })?);
            }
            let matcher = matcher.as_mut().expect("the library was read above");
            let gaps = group_calibration != psf_stacking::calibration::CalibrationMode::Off
                && exclude_uncalibrated;
            for frame in &frames {
                let found = matcher
                    .light_calibration(&frame.path, Some(&directory_tree), flat_star_masking, gaps)
                    .map_err(AppError::db)?;
                fingerprints.insert(frame.image_id, found.fingerprint);
                headers.insert(frame.image_id, found.light);
                if let Some(reason) = found.gap {
                    uncalibrated.push((frame.image_id, reason));
                }
            }
        }
        let calibration_excluded = uncalibrated.len();
        if calibration_excluded > 0 {
            let left_out: HashMap<i32, &str> = uncalibrated
                .iter()
                .map(|(image_id, reason)| (*image_id, reason.as_str()))
                .collect();
            frames.retain(|frame| {
                let Some(reason) = left_out.get(&frame.image_id) else {
                    return true;
                };
                decisions.push(StackFrameDecision {
                    quality_score: frame.quality_score,
                    ..excluded_decision_for(ImageId(frame.image_id), (*reason).to_string())
                });
                false
            });
        }

        frames.sort_by(|left, right| {
            right
                .quality_score
                .unwrap_or(0.0)
                .total_cmp(&left.quality_score.unwrap_or(0.0))
                .then_with(|| left.acquired_date.cmp(&right.acquired_date))
                .then_with(|| left.image_id.cmp(&right.image_id))
        });
        let reference_image_id = frames.first().map(|frame| ImageId::from(frame.image_id));
        // The best-graded frame is the registration reference either way. What
        // the order decides is the rest: chronological for a broad capture
        // trend after that reference, or best-first so the curve reads as the
        // frames you would keep before the ones you would throw away.
        if frames.len() > 1 && request.order == snr::StackFrameOrder::Capture {
            frames[1..].sort_by_key(|frame| (frame.acquired_date.unwrap_or(0), frame.image_id));
        }
        // Hashed in the order the frames stack, as before the calibration
        // check existed, so a channel with nothing left out keeps its
        // identity and its cached stack.
        for frame in &frames {
            if let Some(fingerprint) = fingerprints.get(&frame.image_id) {
                hasher.update(fingerprint.as_bytes());
                group_hasher.update(fingerprint.as_bytes());
            }
        }
        for (image_id, reason) in &uncalibrated {
            for digest in [&mut hasher, &mut group_hasher] {
                digest.update(b"\0uncalibrated\0");
                digest.update(image_id.to_le_bytes());
                digest.update(reason.as_bytes());
            }
        }
        // The lights' overscan, read once here so the job carries it to a
        // remote worker and a settings save cannot change a queued job. A
        // channel without overscan keeps its identity and its cached stack.
        let overscan = frames
            .first()
            .and_then(|frame| psf_stacking::calibration::overscan::geometry_for_path(&frame.path));
        if let Some(overscan) = &overscan {
            let key = psf_stacking::calibration::overscan::cache_key(Some(overscan));
            for digest in [&mut hasher, &mut group_hasher] {
                digest.update(b"\0overscan\0");
                digest.update(key.as_bytes());
            }
        }
        // The stack made on the comet is the same frames' stack with the
        // comet's name, and the catalog that places it, in its identity.
        let comet_identity = comet
            .zip(comet_exposure_group.as_ref())
            .map(|(comet, group)| {
                let mut comet_hasher = group_hasher.clone();
                comet_hasher.update(b"\0comet\0");
                comet_hasher.update(COMET_STACK_VERSION.to_le_bytes());
                comet_hasher.update(comet.name.as_bytes());
                comet_hasher.update(comet.catalog_fingerprint.as_bytes());
                hasher.update(b"\0comet\0");
                hasher.update(comet.name.as_bytes());
                hasher.update(comet.catalog_fingerprint.as_bytes());
                GroupIdentity {
                    key: StackChannelKey {
                        target_id,
                        filter_name: filter_name.clone(),
                        exposure_group_key: Some(group.key.clone()),
                    },
                    hash: hex_digest(comet_hasher),
                }
            });
        // The stack made on a comet is placed over the stack made on the
        // stars, frame for frame, so a comet's lights are stacked together.
        let telescopes = if comet.is_none() {
            let panels = mosaic.as_ref().map(|mosaic| {
                mosaic
                    .panels
                    .iter()
                    .map(|panel| {
                        let name = panel.panel_name.as_ref().unwrap_or(&panel.target_name);
                        (panel.target_id.get(), name.clone())
                    })
                    .collect::<Vec<_>>()
            });
            fused_channel::by_telescope(ctx.as_ref(), &frames, &headers, panels.as_deref())
        } else {
            Vec::new()
        };
        let planned = fused_channel::plan_fusion(telescopes, request.mosaic, catalogs.stars);
        if let Some(fusion) = &planned.fusion {
            for digest in [&mut hasher, &mut group_hasher] {
                fused_channel::hash_fusion(digest, fusion);
            }
        }
        identities.push(GroupIdentity {
            key: StackChannelKey {
                target_id,
                filter_name: filter_name.clone(),
                exposure_group_key: exposure_group_key.clone(),
            },
            hash: hex_digest(group_hasher),
        });
        let eligible_frames = frames.len();
        public_groups.push(StackGroupStatus {
            index,
            target_id,
            target_name,
            filter_name,
            exposure_group,
            state: if eligible_frames >= 2 {
                StackGroupState::Queued
            } else {
                StackGroupState::Skipped
            },
            phase: if eligible_frames >= 2 {
                "queued".into()
            } else {
                "skipped".into()
            },
            total_candidates,
            eligible_frames,
            quality_excluded,
            missing_files,
            calibration_excluded,
            processed_frames: 0,
            accepted_frames: 0,
            rejected_frames: 0,
            reused_frames: 0,
            resume_note: planned.note,
            output_channels: 0,
            sky_orientation: None,
            reference_image_id,
            color_calibration: None,
            color_calibration_basis: None,
            color_calibration_outdated: None,
            preview_stretch_version: None,
            preview_revision: None,
            live_preview: None,
            preview_render_failed: None,
            total_exposure_seconds: 0.0,
            preview_url: None,
            fits_url: None,
            snr: None,
            snr_url: None,
            final_pass: None,
            calibration_progress: None,
            error: (eligible_frames < 2).then(|| match uncalibrated.first() {
                Some((_, reason)) => format!(
                    "Fewer than two frames can be calibrated; {calibration_excluded} left out \
                     ({reason})"
                ),
                None => "Fewer than two eligible FITS frames".to_string(),
            }),
            calibration: psf_stacking::calibration::AppliedCalibration::default(),
            input_images,
            frames: decisions,
            comet: None,
            fusion: planned.fusion.as_ref().map(StackFusion::planned),
        });
        prepared_groups.push(PreparedGroup {
            flat_star_masking,
            overscan,
            filters: frames
                .first()
                .and_then(|frame| psf_stacking::calibration::rig_filters::for_path(&frame.path)),
            mosaic: request.mosaic,
            mosaic_anchor: None,
            mosaic_panels: mosaic
                .as_ref()
                .map(|m| m.panels.iter().map(|p| p.target_id.get()).collect())
                .unwrap_or_default(),
            index,
            calibration: group_calibration,
            frames,
            comet: None,
            fusion: planned.fusion,
        });
        if let (Some(comet), Some(identity), Some(exposure_group)) =
            (comet, comet_identity, comet_exposure_group)
        {
            identities.push(identity);
            let mut public = public_groups
                .last()
                .expect("the channel's own group was just added")
                .clone();
            public.index = index + 1;
            public.exposure_group = Some(exposure_group);
            public.comet = Some(StackGroupComet {
                name: comet.name.clone(),
                reference_nucleus: None,
                pixels_per_hour: None,
                from_site: false,
                median_nucleus_offset: None,
                measured_frames: 0,
                stacked: None,
            });
            public_groups.push(public);
            let mut prepared = prepared_groups
                .last()
                .expect("the channel's own group was just added")
                .clone();
            prepared.index = index + 1;
            prepared.comet = Some(PreparedComet {
                name: comet.name.clone(),
                track: None,
                reference_nucleus: None,
                reference_julian_date: None,
                placed: None,
            });
            prepared_groups.push(prepared);
        }
    }

    let digest = hasher.finalize();
    let mut job_id = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(&mut job_id, "{byte:02x}").expect("writing to a String cannot fail");
    }
    for group in &mut public_groups {
        if group.state == StackGroupState::Queued {
            group.preview_url = Some(format!(
                "/api/db/{}/stack-previews/{}/{}/preview?v={}",
                ctx.catalog().id.as_str(),
                job_id,
                group.index,
                artifact_revision
            ));
            group.fits_url = Some(format!(
                "/api/db/{}/stack-previews/{}/{}/fits?v={}",
                ctx.catalog().id.as_str(),
                job_id,
                group.index,
                artifact_revision
            ));
        }
    }
    let now = chrono::Utc::now().timestamp();
    Ok((
        PreparedJob {
            public: StackPreviewJob {
                automatic: false,
                schema_version: 2,
                job_id,
                database_id: ctx.catalog().id.clone(),
                project_id,
                state: StackJobState::Queued,
                accepted_only: request.accepted_only,
                created_unix_seconds: now,
                artifact_revision,
                cache_version: STACK_PREVIEW_CACHE_VERSION,
                stacking_version: SEIZA_STACKING_OUTPUT_VERSION.into(),
                order: request.order,
                scoring,
                method: Some(method),
                groups: public_groups,
                error: None,
                color_defaults: request.color_defaults.clone(),
                preparing: None,
                replaced_by: Vec::new(),
            },
            groups: prepared_groups,
            stack_root: ctx.catalog().stack_root.clone(),
            calibration_root: ctx.catalog().calibration_root.clone(),
            north_up: request.north_up,
            order: request.order,
            orientation_peers: Vec::new(),
        },
        identities,
    ))
}

pub(super) fn exclusion_reason(
    image: &AcquiredImage,
    scored: &ImageQualityResult,
    accepted_only: bool,
) -> Option<String> {
    if image.grading_status == 2 {
        Some("Database grade is Rejected".to_string())
    } else if accepted_only && image.grading_status != 1 {
        Some("Accepted-only policy excludes Pending images".to_string())
    } else {
        scored.regrade_reason.clone()
    }
}

/// What grading compares a light's fresh solve with: the target it should
/// point at, and the rotation planned for the target.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct GradingFraming {
    pub expected: Option<(f64, f64)>,
    pub planned_rotation: Option<f64>,
}

/// Score `images` as an automatic stack build does: with the server's
/// scoring defaults, each frame's planned framing, and the files remote
/// uploads mapped. `images` must hold every frame of each target and filter
/// scored, since a frame is judged against the rest of its target.
pub fn score_with_defaults(
    ctx: &dyn StackCatalog,
    conn: &rusqlite::Connection,
    images: &[(AcquiredImage, String, String)],
) -> Result<Vec<ImageQualityResult>, AppError> {
    let mut resolver = FramingResolver::new(conn).map_err(AppError::db)?;
    let framing = images
        .iter()
        .map(|(image, _, _)| {
            let expected = resolver.expected_for_grading(conn, image)?;
            let planned_rotation = resolver
                .expected_framing(conn, image)?
                .and_then(|framing| framing.rotation_deg);
            Ok((
                image.id,
                GradingFraming {
                    expected,
                    planned_rotation,
                },
            ))
        })
        .collect::<rusqlite::Result<HashMap<_, _>>>()
        .map_err(AppError::db)?;
    let mapped_sources = psf_guard_frames::remote_mappings::mapped_light_sources(
        conn,
        ctx.catalog().image_dir_paths.as_slice(),
        images.iter().map(|(image, _, _)| image),
    )?;
    Ok(quality_results(
        ctx,
        images,
        &framing,
        &mapped_sources,
        &psf_guard_core::scoring_defaults::current(),
    ))
}

pub(super) fn quality_results(
    ctx: &dyn StackCatalog,
    images: &[(AcquiredImage, String, String)],
    framing_by_image: &HashMap<ImageId, GradingFraming>,
    mapped_sources: &psf_guard_frames::remote_mappings::MappedLightSources,
    scoring: &StackScoringSettings,
) -> Vec<ImageQualityResult> {
    psf_guard_quality::spatial_scan::ensure_loaded(
        ctx.spatial_metrics(),
        ctx.catalog().cache_dir_path.as_path(),
    );
    let mut grouped: BTreeMap<(TargetId, String, String), Vec<&AcquiredImage>> = BTreeMap::new();
    for (image, _, target_name) in images {
        grouped
            .entry((
                image.target_id,
                target_name.clone(),
                image.filter_name.clone(),
            ))
            .or_default()
            .push(image);
    }
    let mut config = SequenceAnalyzerConfig::default();
    apply_scoring(scoring, &mut config);
    let session_gap = config.session_gap_minutes;
    let analyzer = SequenceAnalyzer::new(config);
    let mut output = Vec::new();
    for ((target_id, target_name, filter_name), group) in grouped {
        let mut metrics = Vec::with_capacity(group.len());
        let mut entries = Vec::with_capacity(group.len());
        for image in group {
            let mut value = extract_light_metrics(image);
            let mapped_source = mapped_sources.get(&image.id);
            let mapped_source_revision = mapped_sources.quality_revision(image.id);
            let framing = framing_by_image.get(&image.id).copied().unwrap_or_default();
            psf_guard_quality::quality_merge::merge_spatial_metrics(
                &mut value,
                ctx.spatial_metrics(),
                &image.metadata,
                mapped_source_revision,
            );
            psf_guard_quality::quality_merge::merge_astrometry_metrics(
                &mut value,
                ctx.catalog().cache_dir_path.as_path(),
                ctx.astrometry_evidence(),
                psf_guard_quality::quality_merge::SolvedLight {
                    metadata_json: &image.metadata,
                    expected_target: framing.expected,
                    // A frame shot off the planned rotation is flagged
                    // Rotation skew and left out, as in the Sequence view.
                    planned_rotation_deg: framing.planned_rotation,
                    mapped_source_path: mapped_source.map(|source| source.path.as_path()),
                    mapped_source_invalid: mapped_sources.is_invalid(image.id),
                },
            );
            entries.push(psf_guard_quality::quality_merge::stored_entry_for(
                ctx.spatial_metrics(),
                image.id,
                &image.metadata,
                mapped_source_revision,
            ));
            metrics.push(value);
        }
        psf_guard_quality::quality_merge::merge_photometric_signals(
            &mut metrics,
            &entries,
            session_gap,
        );
        let (sequences, rollup) = analyzer.analyze_with_target_filter_rollup(
            &metrics,
            target_id,
            &target_name,
            &filter_name,
        );
        let session_results = sequences
            .into_iter()
            .flat_map(|sequence| sequence.images)
            .collect();
        output.extend(prefer_target_filter_scores(
            session_results,
            rollup.map(|rollup| rollup.sequence.images),
        ));
    }
    output
}

pub(super) fn prefer_target_filter_scores(
    session_results: Vec<ImageQualityResult>,
    rollup_results: Option<Vec<ImageQualityResult>>,
) -> Vec<ImageQualityResult> {
    let mut rollup_by_id = rollup_results
        .into_iter()
        .flatten()
        .map(|image| (image.image_id, image))
        .collect::<HashMap<_, _>>();
    session_results
        .into_iter()
        .map(|session| rollup_by_id.remove(&session.image_id).unwrap_or(session))
        .collect()
}

pub(super) fn fallback_quality(image_id: ImageId) -> ImageQualityResult {
    use psf_guard_quality::sequence_analysis::NormalizedMetrics;

    ImageQualityResult {
        image_id,
        quality_score: 1.0,
        temporal_anomaly_score: 0.0,
        category: None,
        flags: Vec::new(),
        normalized_metrics: NormalizedMetrics {
            star_count: None,
            hfr: None,
            eccentricity: None,
            snr: None,
            background: None,
            spatial_coverage: None,
            transparency: None,
            pointing: None,
        },
        regrade_reason: None,
        spatial_overlay: None,
        stars: None,
        pointing: None,
        satellite: None,
        details: None,
    }
}
