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
//! picture's requests then go on to the render job. A newer request for
//! the same picture, output and place takes an older one's turn, and stops
//! it when it is rendering.
//!
//! A request's priority is `Interactive` when a person asked for it,
//! `Viewed` when a page shows the picture, and `Background` when the
//! server renders again after the target's stacks changed. Only
//! `Interactive` work holds the interactive guard; the others wait for a
//! person's work before each step.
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

pub(crate) mod picture;
mod prepare;
mod render;
pub mod routes;
pub(crate) mod sweep;
#[cfg(test)]
mod tests;
pub mod web_edit;
#[cfg(test)]
mod web_edit_tests;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;

use crate::concurrency::{Priority, Stop};
use crate::server::database_context::DatabaseContext;
use crate::server::handlers::AppError;
use crate::server::job_line::catalog::CatalogJobs;
use crate::server::state::AppState;
use crate::studio::Place;
use picture::{Artifact, Draft, Output, Picture, Source, Wanted};

/// What background jobs and server shutdown show while they wait for a
/// picture a person asked for.
const WAITED_FOR: &str = "a PSF Studio picture";

/// How many drafts of one picture the server keeps in memory.
const DRAFTS_KEPT: usize = 4;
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
    /// [`picture::slot`]: what a newer request replaces this one in.
    pub slot: String,
    pub ctx: Arc<DatabaseContext>,
    pub document_id: String,
    /// The picture's name, for its rows.
    pub name: String,
    pub project_id: i32,
    pub target_id: Option<i32>,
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
    pub store: std::path::PathBuf,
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
}

/// What a row of the job line shows of one job.
#[derive(Debug, Clone, PartialEq)]
pub struct StudioRow {
    /// The job's id, which Stop takes
    /// (`POST /api/stack-activity/{id}/cancel`).
    pub job_id: String,
    pub database_id: String,
    pub project_id: i32,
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
    pub reason: String,
}

/// The drafts posted last of each picture, by database and document,
/// newest last.
type Drafts = HashMap<(String, String), VecDeque<Arc<Draft>>>;

/// The server's rendering of Studio pictures: the two jobs of every
/// database, the drafts posted to be rendered, and the requests that ended
/// without a file.
#[derive(Default)]
pub struct StudioRenderLine {
    prepares: CatalogJobs<prepare::StudioPrepares>,
    renders: CatalogJobs<render::StudioRenders>,
    /// By database and document, the drafts posted last, newest last.
    drafts: Mutex<Drafts>,
    /// By request key, why the request ended, oldest first.
    ended: Mutex<VecDeque<(String, Ended)>>,
    next: std::sync::atomic::AtomicU64,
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

/// Where a request stands, for the status route.
#[derive(Debug, Clone, Serialize)]
pub struct RenderStatus {
    pub state: crate::server::preview_queue::GenerationState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What the document asks for that the rendered picture does not have,
    /// by name. Empty while the picture is not rendered.
    pub not_drawn: Vec<String>,
    /// The tools the server cannot run, each with the reason.
    pub tools_unavailable: Vec<String>,
    /// What the server is doing for the request: `queued`,
    /// `waiting_for_channels`, `preparing`, `running_tools` or `rendering`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u32>,
    /// The revision the request renders; none for a draft.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    /// The rendered file's key, once it is rendered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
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
    fn artifact_key(
        &self,
        state: &AppState,
        ctx: &DatabaseContext,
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
fn look(
    state: &AppState,
    ctx: &DatabaseContext,
    document_id: &str,
    wanted: &Wanted,
) -> Result<Looked, AppError> {
    let picture = picture::load(state, ctx, document_id, wanted)?;
    let stacks = picture::resolve_stacks(ctx, &picture)?;
    let plan = picture::plan(state, ctx, &picture, stacks)?;
    let readiness = picture::readiness(&picture.document, &plan, &state.workers);
    Ok(Looked {
        picture,
        plan,
        readiness,
    })
}

impl StudioRenderLine {
    fn ended(&self) -> MutexGuard<'_, VecDeque<(String, Ended)>> {
        self.ended
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Records why the request `key` ended without its file, for its next
    /// status poll.
    fn end(&self, key: &str, reason: impl Into<String>) {
        let mut ended = self.ended();
        ended.retain(|(known, _)| known != key);
        ended.push_back((
            key.to_string(),
            Ended {
                reason: reason.into(),
            },
        ));
        while ended.len() > FAILURES_KEPT {
            ended.pop_front();
        }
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
        database_id: &str,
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
        database_id: &str,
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
        state: &Arc<AppState>,
        ctx: &Arc<DatabaseContext>,
        request: Request,
    ) -> Result<Asked, AppError> {
        let looked = look(state, ctx, &request.document_id, &request.wanted)?;
        if request.save_to_project && matches!(looked.picture.source, Source::Draft(_)) {
            return Err(AppError::BadRequest(
                "An export kept in the project is of a saved revision. Save the picture, \
                 then export it."
                    .into(),
            ));
        }
        if let Some(key) = looked.artifact_key(state, ctx, request.output, &request.place)
            && let Some(artifact) = picture::find_artifact(
                &ctx.cache_dir_path,
                &looked.picture.id,
                &key,
                request.output,
            )
            // An export to keep that is not in the project yet goes to the
            // render job, which records it.
            && (!request.save_to_project || artifact.sidecar.saved_sha256.is_some())
        {
            return Ok(Asked::Ready(artifact));
        }
        let ask = Ask {
            key: picture::ask_key(
                &looked.picture.id,
                &looked.picture.source,
                request.output,
                &request.place,
            ),
            slot: picture::slot(&looked.picture.id, request.output, &request.place),
            ctx: Arc::clone(ctx),
            document_id: looked.picture.id.clone(),
            name: looked.picture.name.clone(),
            project_id: looked.picture.project_id,
            target_id: looked.picture.target_id,
            source: looked.picture.source.clone(),
            output: request.output,
            save_to_project: request.save_to_project,
            place: request.place,
            priority: request.priority,
            by: request.by,
            number: self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            store: looked.plan.store.clone(),
            sent_back: false,
        };
        self.forget_end(&ask.key);
        if looked.readiness.complete() {
            self.queue_render(state, ask);
        } else {
            self.queue_preparation(state, ask);
        }
        Ok(Asked::Generating)
    }

    /// Where a request stands. Queues nothing: a request that is neither
    /// rendered nor queued reads as ended, with the reason.
    pub(crate) fn status(
        &self,
        state: &Arc<AppState>,
        ctx: &Arc<DatabaseContext>,
        document_id: &str,
        wanted: &Wanted,
        output: Output,
        place: &Place,
    ) -> Result<RenderStatus, AppError> {
        use crate::server::preview_queue::GenerationState;
        let looked = look(state, ctx, document_id, wanted)?;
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
        if let Some(key) = looked.artifact_key(state, ctx, output, place)
            && let Some(artifact) =
                picture::find_artifact(&ctx.cache_dir_path, &looked.picture.id, &key, output)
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
        if let Some(row) = self.row_of_ask(&ctx.id, &key) {
            status.stage = Some(row.stage.word());
            status.detail = Some(row.detail).filter(|detail| !detail.is_empty());
            status.percent = row.percent;
            return Ok(status);
        }
        status.state = GenerationState::Error;
        status.error = Some(match self.end_of(&key) {
            Some(ended) => ended.reason,
            None => "The server is not rendering this picture. Ask for it again.".to_string(),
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
    fn row_of_ask(&self, database_id: &str, key: &str) -> Option<StudioRow> {
        let job_id = prepare::job_of_ask(self, database_id, key)
            .or_else(|| render::job_of_ask(self, database_id, key))?;
        self.rows().into_iter().find(|row| row.job_id == job_id)
    }

    fn queue_preparation(&self, state: &Arc<AppState>, ask: Ask) {
        prepare::request(self, state, ask);
    }

    fn queue_render(&self, state: &Arc<AppState>, ask: Ask) {
        render::request(self, state, ask);
    }

    /// Whether a database has no picture waiting or running.
    #[cfg(test)]
    pub(crate) fn is_idle(&self, database_id: &str) -> bool {
        prepare::is_idle(self, database_id) && render::is_idle(self, database_id)
    }
}

/// Renders the previews of a project's pictures again after its stacks
/// changed, as background work: each picture the server has rendered
/// before, at its newest revision. A picture never rendered here is left
/// until a page shows it.
pub(crate) fn after_stacks_changed(
    state: &Arc<AppState>,
    ctx: &Arc<DatabaseContext>,
    project_id: i32,
) {
    let listed = {
        let _one_at_a_time = state
            .studio_documents_write
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        picture::documents(state, ctx)
            .ok()
            .and_then(|store| store.list(Some(project_id), None).ok())
    };
    for document in listed.unwrap_or_default() {
        let rendered = picture::document_cache(&ctx.cache_dir_path, &document.id)
            .join(picture::RENDERS)
            .is_dir();
        if !rendered {
            continue;
        }
        let asked = state.stack_previews.studio_renders.ask(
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
