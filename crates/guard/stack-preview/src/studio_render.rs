//! PSF Studio pictures rendered on the server.
//!
//! The server renders a Studio document with the code PSF Studio's export
//! uses: `psf_studio_core::prepare::prepare_store` writes the picture's
//! tile store from the target's channel stacks,
//! `psf_studio_scene::late_tools::run_step` runs each processing tool
//! after the Linear stage on the server's workers, and
//! `psf_studio_scene::render::render_document` renders the picture on the
//! CPU. Nothing here builds a scene or draws a pixel.
//!
//! # Jobs
//!
//! Two jobs, each one runner per database on `CatalogJobs`, each with a
//! row in the job line and Stop:
//!
//! - **Preparing a picture** ([`prepare::StudioPrepares`]): the store, when
//!   the cache has none for the document's stacks and Linear steps, then
//!   the late tools that have no result. One picture at a time per
//!   database. It waits while builds of the target's channels are queued or
//!   running, as a color composition does.
//! - **Rendering a picture** ([`render::StudioRenders`]): one render from a
//!   prepared store, written as a preview or an export.
//!
//! A request ([`StudioRenderLine::ask`]) answers with the rendered file
//! when the cache has it. Otherwise it joins the render job when the
//! picture is prepared, and the preparing job when it is not; a prepared
//! picture's requests then go on to the render job.
//!
//! A request's priority is `Interactive` when a person asked for it,
//! `Viewed` when a page shows the picture, and `Background` when the
//! server renders again after the target's stacks changed. Only
//! `Interactive` work holds the interactive guard; the others wait for a
//! person's work before each step.
//!
//! # Whose turn it is
//!
//! Two requests for the same document, output and place are one request
//! ([`picture::ask_key`]): the second joins the first and raises its
//! priority.
//!
//! The newest request wins within a slot ([`picture::slot`]): one output
//! of one picture at one place, for its saved revisions, or for the drafts
//! one person posts. A newer request takes the turn of an older one in its
//! slot that waits, in either job, and stops one that is rendering
//! ([`Ask::replaces`]). Three rules bound that:
//!
//! - A draft and a saved revision are in different slots. A person's
//!   draft, the picture a page shows and the render after a channel build
//!   wait side by side and are all rendered.
//! - A request never takes the turn of a more urgent one. A page's request
//!   for revision 5 waits beside a person's for revision 4.
//! - The order is the order the requests were made in. A request that
//!   reaches the render job late, because its picture had to be prepared,
//!   does not take the turn of a newer one that was prepared already; it
//!   ends as replaced.
//!
//! A request that repeats one whose job is ending, because it was replaced
//! or stopped, waits for a new turn and does not end with that job.
//!
//! # Files
//!
//! Everything is below `<cache>/<database>/studio/<document id>/` and can
//! be made again:
//!
//! - `<store>.pgtiles` with `<store>.prepared.json`, `<store>.sources/`
//!   (fitted backgrounds, the plate solve, the Linear tools' results) and
//!   `<store>.late/` (the late tools' results). See [`picture::plan`] for
//!   the name.
//! - `renders/<key>.<extension>` with `<key>.json`: a rendered file and
//!   what it is without. See [`picture::artifact_key`].
//! - `files/<sha256>.<extension>`: links to the picture's layer files.
//!
//! [`sweep`] removes the stores a document no longer uses and the folders
//! of deleted documents, and gives the storage budget what it may cull.

pub mod newest_file;
pub mod picture;
mod prepare;
mod render;
pub mod routes;
pub mod sweep;
#[cfg(test)]
mod tests;
pub mod web_edit;
#[cfg(test)]
mod web_edit_tests;

use crate::catalog::StackCatalog;
use crate::host::StackHost;
use psf_stacking::ids::{ProjectId, TargetId};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;

use picture::{Artifact, Draft, Output, Picture, Source, Wanted};
use psf_guard_api::error::AppError;
use psf_guard_core::job_line::catalog::CatalogJobs;
use psf_stacking::concurrency::{Priority, Stop};
use psf_stacking::ids::DatabaseId;
use psf_studio_core::studio::Place;

/// What background jobs and server shutdown show while they wait for a
/// picture a person asked for.
const WAITED_FOR: &str = "a PSF Studio picture";

/// How many drafts of one picture the server keeps in memory.
const DRAFTS_KEPT: usize = 4;
/// What a status reads when the server has no request for the picture and
/// no record of how one ended. The page asks again by itself.
pub(crate) const NOT_ASKED: &str = "The server has no request for this picture: the server \
    restarted, or the request ended some time ago.";
/// What a request is answered when it names a draft the server does not
/// keep any more. The page posts the draft again by itself.
pub(crate) const DRAFT_GONE: &str = "The server no longer has this draft: it keeps the last \
    four drafts of a picture, and none after a restart.";
/// How many ended requests the server remembers the reason of.
const FAILURES_KEPT: usize = 256;

/// The order requests of different priorities run in.
fn rank(priority: Priority) -> u8 {
    match priority {
        Priority::Interactive => 0,
        Priority::Viewed => 1,
        Priority::Background => 2,
    }
}

/// The more urgent of two priorities.
fn sooner(a: Priority, b: Priority) -> Priority {
    if rank(a) <= rank(b) {
        a
    } else {
        b
    }
}

/// One request for a rendered file, until it is answered.
#[derive(Clone)]
pub(crate) struct Ask {
    /// [`picture::ask_key`]: the document, the output and the place.
    pub key: String,
    /// [`picture::slot`]: the requests among which the newest wins. A
    /// request two people share is in a slot of its own, so neither
    /// person's next request takes its turn.
    pub slot: String,
    pub ctx: Arc<dyn StackCatalog>,
    pub document_id: String,
    /// The picture's name, for its rows.
    pub name: String,
    pub project_id: ProjectId,
    pub target_id: Option<TargetId>,
    pub source: Source,
    pub output: Output,
    /// For an export: whether to keep it in the project.
    pub save_to_project: bool,
    pub place: Place,
    pub priority: Priority,
    /// Who asked, for an export kept in the project.
    pub by: String,
    /// The order requests were made in.
    pub number: u64,
    /// The store the picture is prepared into, as planned when the
    /// request was made.
    pub store: PathBuf,
    /// Whether the render job found the picture not prepared and sent the
    /// request back to be prepared: it does so once.
    pub sent_back: bool,
}

impl Ask {
    fn wanted(&self) -> Wanted {
        match &self.source {
            Source::Revision(revision) => Wanted::Revision(*revision),
            Source::Draft(draft) => Wanted::Draft(draft.clone()),
        }
    }

    /// Whether this request takes the turn of `older`: both are in one
    /// slot, this one was made later, and `older` is not more urgent.
    pub(crate) fn replaces(&self, older: &Ask) -> bool {
        self.slot == older.slot
            && self.key != older.key
            && self.number > older.number
            && rank(self.priority) <= rank(older.priority)
    }

    /// Takes in a request that repeats this one while this one's work is
    /// under way: this request becomes as urgent and as new as `other`.
    fn renew(&mut self, other: &Ask) {
        self.priority = sooner(self.priority, other.priority);
        self.number = self.number.max(other.number);
        if self.slot != other.slot {
            self.slot = format!("shared\0{}", self.key);
        }
    }

    /// Takes in a request that repeats this one while this one waits.
    fn join(&mut self, other: &Ask) {
        self.renew(other);
        self.save_to_project |= other.save_to_project;
    }
}

/// What a row of the job line shows of one job.
#[derive(Debug, Clone, PartialEq)]
pub struct StudioRow {
    /// The job's id, which Stop takes
    /// (`POST /api/stack-activity/{id}/cancel`).
    pub job_id: String,
    pub database_id: DatabaseId,
    pub project_id: ProjectId,
    pub document_id: String,
    /// The picture's name.
    pub name: String,
    pub work: Work,
    pub stage: Stage,
    /// What the step under way is doing, such as the channel and its tool.
    pub detail: String,
    pub percent: Option<u32>,
    pub priority: Priority,
    /// The person's work this job waits for, when it does.
    pub waiting_for: Option<String>,
}

/// Which of the two jobs a row is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    /// The store and the late tools.
    Prepare,
    /// One render from a prepared store.
    Render,
}

/// What a job is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// Another picture of this database is prepared or rendered first.
    Queued,
    /// Builds of the target's channels are queued or running.
    WaitingForChannels,
    /// The store is being written.
    Preparing,
    /// A processing tool after the Linear stage runs, named with what it
    /// runs on, as in "Noise reduction on Ha".
    Tool(String),
    Rendering,
}

/// The rows of one database's job of one kind.
#[derive(Debug, Default, Clone)]
pub(crate) struct Rows {
    rows: Vec<StudioRow>,
}

impl Rows {
    fn of(&mut self, job_id: &str) -> Option<&mut StudioRow> {
        self.rows.iter_mut().find(|row| row.job_id == job_id)
    }

    fn remove(&mut self, job_id: &str) {
        self.rows.retain(|row| row.job_id != job_id);
    }

    fn add(&mut self, row: StudioRow) {
        if self.of(&row.job_id).is_none() {
            self.rows.push(row);
        }
    }
}

/// Why a request ended without its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ended {
    /// The whole reason, which may quote a folder or a file on the server.
    pub reason: String,
    /// What an account that does not manage the server reads, when the
    /// whole reason may quote a server path.
    pub without_paths: Option<&'static str>,
}

impl Ended {
    /// A reason the server wrote itself, which quotes no path.
    pub(crate) fn said(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            without_paths: None,
        }
    }

    /// A failure whose text comes from the work, and may quote a path:
    /// `without_paths` is what an account that does not manage the server
    /// reads. Folders and library paths on the server stay with the
    /// operator role, as in `noise_model::SeizaInstall::for_viewer`.
    pub(crate) fn failed(reason: impl Into<String>, without_paths: &'static str) -> Self {
        Self {
            reason: reason.into(),
            without_paths: Some(without_paths),
        }
    }

    /// The reason as an account reads it. `manages` is
    /// `RequestAccess::manages`.
    pub(crate) fn told_to(&self, manages: bool) -> String {
        match self.without_paths {
            Some(plain) if !manages => plain.to_string(),
            _ => self.reason.clone(),
        }
    }
}

/// What a store is held by while a job works on it or hands its requests
/// on, so the sweep and the storage budget leave it.
pub(crate) struct StoreHold<'a, S: StackHost> {
    line: &'a StudioRenderLine<S>,
    store: PathBuf,
}

impl<S: StackHost> Drop for StoreHold<'_, S> {
    fn drop(&mut self) {
        let mut held = self.line.held();
        if let Some(count) = held.get_mut(&self.store) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.store);
            }
        }
    }
}

/// The drafts posted last of each picture, by database and document,
/// newest last.
type Drafts = HashMap<(String, String), VecDeque<Arc<Draft>>>;

/// The server's rendering of Studio pictures: the two jobs of every
/// database, the drafts posted to be rendered, and the requests that ended
/// without a file.
pub struct StudioRenderLine<S: StackHost> {
    prepares: CatalogJobs<prepare::StudioPrepares<S>>,
    renders: CatalogJobs<render::StudioRenders<S>>,
    /// By database and document, the drafts posted last, newest last.
    drafts: Mutex<Drafts>,
    /// By request key, why the request ended, oldest first.
    ended: Mutex<VecDeque<(String, Ended)>>,
    /// The stores a job works on now, each with how many jobs hold it.
    held: Mutex<HashMap<PathBuf, usize>>,
    next: std::sync::atomic::AtomicU64,
}

impl<S: StackHost> Default for StudioRenderLine<S> {
    fn default() -> Self {
        Self {
            prepares: Default::default(),
            renders: Default::default(),
            drafts: Default::default(),
            ended: Default::default(),
            held: Default::default(),
            next: Default::default(),
        }
    }
}

/// What a request for a rendered file is answered with.
pub(crate) enum Asked {
    /// The file is in the cache.
    Ready(Artifact),
    /// The request is queued, or already was.
    Generating,
}

/// A request, as a route makes it.
pub(crate) struct Request {
    pub document_id: String,
    pub wanted: Wanted,
    pub output: Output,
    pub save_to_project: bool,
    pub place: Place,
    pub priority: Priority,
    pub by: String,
}

/// Which rendered file a status route asks about: the picture, its
/// revision or draft, the output and the place, and whether the export is
/// kept in the project.
#[derive(Clone, Copy)]
pub(crate) struct StatusQuery<'a> {
    pub document_id: &'a str,
    pub wanted: &'a Wanted,
    pub output: Output,
    pub place: &'a Place,
    pub save_to_project: bool,
}

/// Where a request stands, for the status route.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "StudioRenderStatus")]
pub struct RenderStatus {
    pub state: psf_guard_core::preview_generation::GenerationState,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    /// What the document asks for that the rendered picture does not have,
    /// by name. Empty while the picture is not rendered.
    pub not_drawn: Vec<String>,
    /// The tools the server cannot run, each with the reason.
    pub tools_unavailable: Vec<String>,
    /// What the server is doing for the request: `queued`,
    /// `waiting_for_channels`, `preparing`, `running_tools` or `rendering`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(
        optional,
        type = "'queued' | 'waiting_for_channels' | 'preparing' | 'running_tools' | 'rendering'"
    )]
    pub stage: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub percent: Option<u32>,
    /// The revision the request renders; none for a draft.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revision: Option<u32>,
    /// The rendered file's key, once it is rendered.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub width: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub height: Option<usize>,
}

impl Stage {
    fn word(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::WaitingForChannels => "waiting_for_channels",
            Self::Preparing => "preparing",
            Self::Tool(_) => "running_tools",
            Self::Rendering => "rendering",
        }
    }
}

/// A picture read for a request, with what it is prepared into and how far.
struct Looked {
    picture: Picture,
    plan: picture::Plan,
    readiness: picture::Readiness,
}

impl Looked {
    /// The key of the file `output` at `place` is rendered into, when the
    /// picture is prepared.
    fn artifact_key<S: StackHost>(
        &self,
        state: &S,
        ctx: &dyn StackCatalog,
        output: Output,
        place: &Place,
    ) -> Option<String> {
        if !self.readiness.complete() {
            return None;
        }
        let store_key = self.readiness.store_key.as_deref()?;
        let documents = picture::documents(state, ctx).ok()?;
        let files: Vec<(String, bool)> = picture::layer_files(&self.picture.document)
            .into_iter()
            .map(|sha| {
                let present = picture::has_file(&documents, &sha);
                (sha, present)
            })
            .collect();
        let late: Vec<(String, bool)> = self
            .readiness
            .late
            .iter()
            .map(|late| (late.step.identity.clone(), late.present))
            .collect();
        Some(picture::artifact_key(
            store_key,
            &self.picture.document,
            &files,
            &late,
            output,
            place,
        ))
    }
}

/// Reads a picture and plans it: its record and document, its stacks, its
/// store, and how far the store and the late tools are prepared.
fn look<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    document_id: &str,
    wanted: &Wanted,
) -> Result<Looked, AppError> {
    let picture = picture::load(state, ctx, document_id, wanted)?;
    let stacks = picture::resolve_stacks(ctx, &picture)?;
    let plan = picture::plan(state, ctx, &picture, stacks)?;
    let readiness = picture::readiness(&picture.document, &plan, state.workers());
    Ok(Looked {
        picture,
        plan,
        readiness,
    })
}

impl<S: StackHost> StudioRenderLine<S> {
    fn ended(&self) -> MutexGuard<'_, VecDeque<(String, Ended)>> {
        self.ended
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Records why the request `key` ended without its file, for its next
    /// status poll.
    fn end(&self, key: &str, why: Ended) {
        let mut ended = self.ended();
        ended.retain(|(known, _)| known != key);
        ended.push_back((key.to_string(), why));
        while ended.len() > FAILURES_KEPT {
            ended.pop_front();
        }
    }

    fn held(&self) -> MutexGuard<'_, HashMap<PathBuf, usize>> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Holds the store at `store` until the hold is dropped: the sweep and
    /// the storage budget leave a held store.
    fn hold_store(&self, store: &Path) -> StoreHold<'_, S> {
        *self.held().entry(store.to_path_buf()).or_default() += 1;
        StoreHold {
            line: self,
            store: store.to_path_buf(),
        }
    }

    /// The stores a request waits for or a job works on, in every
    /// database: the sweep and the storage budget leave them, with their
    /// sources, their tool results and their document's layer files.
    pub fn stores_in_use(&self) -> HashSet<PathBuf> {
        let mut stores: HashSet<PathBuf> = HashSet::new();
        for catalog in self.prepares.catalogs() {
            if let Some(job) = self.prepares.existing(&catalog) {
                prepare::stores(&job.queue(), &mut stores);
            }
        }
        for catalog in self.renders.catalogs() {
            if let Some(job) = self.renders.existing(&catalog) {
                render::stores(&job.queue(), &mut stores);
            }
        }
        stores.extend(self.held().keys().cloned());
        stores
    }

    fn forget_end(&self, key: &str) {
        self.ended().retain(|(known, _)| known != key);
    }

    fn end_of(&self, key: &str) -> Option<Ended> {
        self.ended()
            .iter()
            .find(|(known, _)| known == key)
            .map(|(_, ended)| ended.clone())
    }

    /// Keeps a posted draft, so later requests name it by its hash. The
    /// oldest of a picture's drafts is forgotten past [`DRAFTS_KEPT`].
    pub(crate) fn keep_draft(
        &self,
        database_id: &DatabaseId,
        document_id: &str,
        draft: Draft,
    ) -> Arc<Draft> {
        let mut drafts = self
            .drafts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let kept = drafts
            .entry((database_id.to_string(), document_id.to_string()))
            .or_default();
        if let Some(known) = kept.iter().find(|known| known.sha == draft.sha) {
            return known.clone();
        }
        let draft = Arc::new(draft);
        kept.push_back(draft.clone());
        while kept.len() > DRAFTS_KEPT {
            kept.pop_front();
        }
        draft
    }

    /// The draft of a picture posted under `sha`, while the server still
    /// has it.
    pub(crate) fn draft(
        &self,
        database_id: &DatabaseId,
        document_id: &str,
        sha: &str,
    ) -> Option<Arc<Draft>> {
        self.drafts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(database_id.to_string(), document_id.to_string()))?
            .iter()
            .find(|draft| draft.sha == sha)
            .cloned()
    }

    /// Answers a request for a rendered file: the file when the cache has
    /// it, and otherwise a place in the job that makes it. Reads the
    /// picture's record, document and stack list, and a few files' sizes;
    /// renders nothing. A request that ended before, as when it failed, is
    /// tried again.
    pub(crate) fn ask(
        &self,
        state: &Arc<S>,
        ctx: &Arc<dyn StackCatalog>,
        request: Request,
    ) -> Result<Asked, AppError> {
        let looked = look(state.as_ref(), ctx, &request.document_id, &request.wanted)?;
        if request.save_to_project && matches!(looked.picture.source, Source::Draft(_)) {
            return Err(AppError::BadRequest(
                "An export kept in the project is of a saved revision. Save the picture, \
                 then export it."
                    .into(),
            ));
        }
        if let Some(key) = looked.artifact_key(state.as_ref(), ctx, request.output, &request.place)
            && let Some(artifact) = picture::find_artifact(
                ctx.catalog().cache_dir_path.as_path(),
                &looked.picture.id,
                &key,
                request.output,
            )
            // An export to keep that the project does not list for this
            // revision goes to the render job, which records it.
            && (!request.save_to_project || looked.picture.keeps(&artifact))
        {
            return Ok(Asked::Ready(artifact));
        }
        let ask = self.new_ask(ctx, &looked, request);
        self.forget_end(&ask.key);
        // The requests this one replaces leave both jobs, whichever job
        // this one joins.
        if looked.readiness.complete() {
            prepare::give_way(self, &ask);
            self.queue_render(state, ask);
        } else {
            render::give_way(self, &ask);
            self.queue_preparation(state, ask);
        }
        Ok(Asked::Generating)
    }

    /// A request for the picture `looked` read, numbered after every
    /// request made before it.
    fn new_ask(&self, ctx: &Arc<dyn StackCatalog>, looked: &Looked, request: Request) -> Ask {
        let picture = &looked.picture;
        Ask {
            key: picture::ask_key(&picture.id, &picture.source, request.output, &request.place),
            slot: picture::slot(
                &picture.id,
                &picture.source,
                &request.by,
                request.output,
                &request.place,
            ),
            ctx: Arc::clone(ctx),
            document_id: picture.id.clone(),
            name: picture.name.clone(),
            project_id: picture.project_id,
            target_id: picture.target_id,
            source: picture.source.clone(),
            output: request.output,
            save_to_project: request.save_to_project,
            place: request.place,
            priority: request.priority,
            by: request.by,
            number: self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            store: looked.plan.store.clone(),
            sent_back: false,
        }
    }

    /// Where a request stands. Queues nothing: a request that is neither
    /// rendered nor queued reads as ended, with the reason. An export to
    /// keep in the project (`save_to_project`) is ready once the project
    /// lists it for the revision. `manages` is `RequestAccess::manages`:
    /// another account reads a failure without the server's paths.
    pub(crate) fn status(
        &self,
        state: &Arc<S>,
        ctx: &Arc<dyn StackCatalog>,
        query: StatusQuery<'_>,
        manages: bool,
    ) -> Result<RenderStatus, AppError> {
        let StatusQuery {
            document_id,
            wanted,
            output,
            place,
            save_to_project,
        } = query;
        use psf_guard_core::preview_generation::GenerationState;
        let looked = look(state.as_ref(), ctx, document_id, wanted)?;
        let revision = match looked.picture.source {
            Source::Revision(revision) => Some(revision),
            Source::Draft(_) => None,
        };
        let mut tools_unavailable = looked.plan.unavailable.clone();
        tools_unavailable.extend(looked.readiness.unavailable());
        let mut status = RenderStatus {
            state: GenerationState::Generating,
            error: None,
            not_drawn: Vec::new(),
            tools_unavailable,
            stage: None,
            detail: None,
            percent: None,
            revision,
            key: None,
            width: None,
            height: None,
        };
        if let Some(key) = looked.artifact_key(state.as_ref(), ctx, output, place)
            && let Some(artifact) = picture::find_artifact(
                ctx.catalog().cache_dir_path.as_path(),
                &looked.picture.id,
                &key,
                output,
            )
            && (!save_to_project || looked.picture.keeps(&artifact))
        {
            status.state = GenerationState::Ready;
            status.not_drawn = artifact.sidecar.not_drawn;
            status.tools_unavailable = artifact.sidecar.tools_unavailable;
            status.width = Some(artifact.sidecar.width);
            status.height = Some(artifact.sidecar.height);
            status.key = Some(artifact.key);
            return Ok(status);
        }
        let key = picture::ask_key(&looked.picture.id, &looked.picture.source, output, place);
        if let Some(row) = self.row_of_ask(&ctx.catalog().id, &key) {
            status.stage = Some(row.stage.word());
            status.detail = Some(row.detail).filter(|detail| !detail.is_empty());
            status.percent = row.percent;
            return Ok(status);
        }
        status.state = GenerationState::Error;
        status.error = Some(match self.end_of(&key) {
            Some(ended) => ended.told_to(manages),
            None => NOT_ASKED.to_string(),
        });
        Ok(status)
    }

    /// Stop the job `job_id`: one that waits leaves its line, and one that
    /// runs ends at its next check, leaving no part of a file. False when
    /// no such job waits or runs.
    pub(super) fn stop(&self, job_id: &str) -> bool {
        prepare::stop(self, job_id) || render::stop(self, job_id)
    }

    /// The rows of the jobs that wait or run, for the job line.
    pub(super) fn rows(&self) -> Vec<StudioRow> {
        let mut rows: Vec<StudioRow> = Vec::new();
        for catalog in self.prepares.catalogs() {
            if let Some(job) = self.prepares.existing(&catalog) {
                rows.extend(job.status().rows);
            }
        }
        for catalog in self.renders.catalogs() {
            if let Some(job) = self.renders.existing(&catalog) {
                rows.extend(job.status().rows);
            }
        }
        rows.sort_by(|a, b| a.job_id.cmp(&b.job_id));
        rows
    }

    /// The row of the job that holds the request `key`, when one does.
    fn row_of_ask(&self, database_id: &DatabaseId, key: &str) -> Option<StudioRow> {
        let job_id = prepare::job_of_ask(self, database_id, key)
            .or_else(|| render::job_of_ask(self, database_id, key))?;
        self.rows().into_iter().find(|row| row.job_id == job_id)
    }

    fn queue_preparation(&self, state: &Arc<S>, ask: Ask) {
        prepare::request(self, state, ask);
    }

    fn queue_render(&self, state: &Arc<S>, ask: Ask) {
        render::request(self, state, ask);
    }

    /// Whether a database has no picture waiting or running.
    #[cfg(test)]
    pub(crate) fn is_idle(&self, database_id: &DatabaseId) -> bool {
        prepare::is_idle(self, database_id) && render::is_idle(self, database_id)
    }
}

/// Renders the previews of a project's pictures again after its stacks
/// changed, as background work: each picture the server has rendered
/// before, at its newest revision. A picture never rendered here is left
/// until a page shows it.
pub(crate) fn after_stacks_changed<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    project_id: ProjectId,
) {
    let listed = {
        let _one_at_a_time = state.lock_studio_documents();
        picture::documents(state.as_ref(), ctx)
            .ok()
            .and_then(|store| store.list(Some(project_id), None).ok())
    };
    for document in listed.unwrap_or_default() {
        let rendered =
            picture::document_cache(ctx.catalog().cache_dir_path.as_path(), &document.id)
                .join(picture::RENDERS)
                .is_dir();
        if !rendered {
            continue;
        }
        let asked = state.stack_previews().studio_renders.ask(
            state,
            ctx,
            Request {
                document_id: document.id.clone(),
                wanted: Wanted::Newest,
                output: Output::Preview(picture::PreviewSize::Screen),
                save_to_project: false,
                place: Place::Final,
                priority: Priority::Background,
                by: String::new(),
            },
        );
        if let Err(error) = asked {
            tracing::debug!(
                "Not rendering the Studio picture {} again: {}",
                document.id,
                error.message()
            );
        }
    }
}

/// A [`Stop`] a newer request sets on the work of the one it replaces.
#[derive(Debug, Clone, Default)]
pub(crate) struct Superseded(Stop);

impl Superseded {
    fn request(&self) {
        self.0.request();
    }

    fn requested(&self) -> bool {
        self.0.requested()
    }
}
