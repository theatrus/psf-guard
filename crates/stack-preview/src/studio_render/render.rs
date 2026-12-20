//! Rendering a prepared picture on the server, and writing the file.
//!
//! `psf_studio_scene::render::render_document` renders the picture at full
//! size on the CPU, as PSF Studio's export does. A preview is reduced from
//! that render, so a step that reads a pixel's neighborhood gives a preview
//! what it gives an export.

use crate::catalog::StackCatalog;
use crate::host::StackHost;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use psf_studio_scene::export::{finish_written, temporary_beside, WriteFile};
use psf_studio_scene::render::{
    render_document, Progress, RenderDocument, RenderRegion, Rendered, ResultsBeside,
};
use sha2::{Digest, Sha256};

use super::picture::{self, ExportFormat, Output, Sidecar, Source};
use super::prepare::{leased_pool, percent_of, show, Halt, Turns, REPLACED, STOPPED};
use super::{rank, sooner, Ask, Ended, Rows, Stage, StudioRenderLine, StudioRow, Superseded};
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_stacking::concurrency::Stop;
use psf_stacking::ids::DatabaseId;

/// The render that runs now.
pub(super) struct RunningRender {
    ask: Ask,
    superseded: Superseded,
    /// Whether a person stopped it.
    stopped: bool,
}

impl RunningRender {
    /// Whether the render is ending without its file: a request that
    /// repeats it waits for a new turn.
    fn ending(&self) -> bool {
        self.stopped || self.superseded.requested()
    }
}

/// One database's pictures to render.
#[derive(Default)]
pub(super) struct RenderQueue {
    pending: Vec<Ask>,
    running: Option<RunningRender>,
}

/// What the runner is handed: the request to render.
pub(super) struct Turn {
    job_id: String,
    ask: Ask,
    superseded: Superseded,
}

pub(super) struct StudioRenders<S>(std::marker::PhantomData<fn() -> S>);

/// Why a picture was not rendered, as an account that does not manage the
/// server reads it.
const NOT_RENDERED: &str =
    "The server could not render this picture. The server's log has the reason.";
/// Why an export was not kept, as an account that does not manage the
/// server reads it.
const NOT_KEPT: &str = "The export was rendered but not kept in the project. The server's log \
    has the reason.";

/// The id of the job that renders one request. A request that repeats it
/// is the same job.
fn job_id_of(ask: &Ask) -> String {
    picture::job_id("render", &ask.ctx.catalog().id, &ask.key)
}

fn row_of(ask: &Ask) -> StudioRow {
    StudioRow {
        job_id: job_id_of(ask),
        database_id: ask.ctx.catalog().id.clone(),
        project_id: ask.project_id,
        document_id: ask.document_id.clone(),
        name: ask.name.clone(),
        work: super::Work::Render,
        stage: Stage::Queued,
        detail: String::new(),
        percent: None,
        priority: ask.priority,
        waiting_for: None,
    }
}

impl<S: StackHost> CatalogWork for StudioRenders<S> {
    type Host = S;
    type Key = DatabaseId;
    type Queue = RenderQueue;
    type Status = Rows;
    type Item = Turn;
    const RUNNER: &'static str = "studio-render";
    /// A stop ends the render before its file is written.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = Some("a PSF Studio picture being rendered");

    fn next(_: &S, _: &DatabaseId, queue: &mut RenderQueue, _: Instant) -> Step<Turn> {
        // A person's pictures first, then the ones a page shows, each in
        // the order asked for.
        let Some(at) = (0..queue.pending.len())
            .min_by_key(|at| (rank(queue.pending[*at].priority), queue.pending[*at].number))
        else {
            return Step::Exit;
        };
        let ask = queue.pending.remove(at);
        let turn = Turn {
            job_id: job_id_of(&ask),
            ask: ask.clone(),
            superseded: Superseded::default(),
        };
        queue.running = Some(RunningRender {
            ask,
            superseded: turn.superseded.clone(),
            stopped: false,
        });
        Step::Run(turn)
    }

    fn run(state: &Arc<S>, _: &DatabaseId, job: &CatalogJob<Self>, turn: Turn, stop: &Stop) {
        let line = &state.stack_previews().studio_renders;
        let halt = Halt {
            stop: stop.clone(),
            superseded: turn.superseded.clone(),
            state: Arc::clone(state),
        };
        let outcome = render(state, job, &turn, &halt);
        // Under the queue's lock, so a request for the same output either
        // sees this render running or finds the row as this leaves it.
        let (ask, again) = {
            let mut queue = job.queue();
            let ask = queue.running.take().map(|running| running.ask);
            // The same request waits again: it was asked for while this
            // render was ending.
            let again = queue
                .pending
                .iter()
                .any(|pending| job_id_of(pending) == turn.job_id);
            job.update(|rows| {
                if again {
                    if let Some(row) = rows.of(&turn.job_id) {
                        row.stage = Stage::Queued;
                        row.detail.clear();
                        row.percent = None;
                        row.waiting_for = None;
                    }
                } else {
                    rows.remove(&turn.job_id);
                }
            });
            (ask.unwrap_or_else(|| turn.ask.clone()), again)
        };
        // The request that waits again is answered by its own turn.
        let end = |why: Ended| {
            if !again {
                line.end(&ask.key, why);
            }
        };
        match outcome {
            Ok(Outcome::Rendered) => {}
            // The store or a tool's result went since the request was
            // made, as when the storage budget culled it.
            Ok(Outcome::NotPrepared) if !ask.sent_back => {
                super::prepare::request(
                    line,
                    state,
                    Ask {
                        sent_back: true,
                        ..ask
                    },
                );
            }
            Ok(Outcome::NotPrepared) => end(Ended::said(
                "The picture was prepared, and its store was gone again before it was rendered.",
            )),
            Ok(Outcome::NotKept(reason)) => {
                tracing::warn!(
                    "The export of the Studio picture {} was not kept: {reason}",
                    ask.document_id
                );
                end(Ended::failed(reason, NOT_KEPT));
            }
            // The server's own words for a halt quote no path.
            Err(reason) if reason == REPLACED || reason == STOPPED => end(Ended::said(reason)),
            Err(reason) => {
                tracing::warn!(
                    "Could not render the Studio picture {}: {reason}",
                    ask.document_id
                );
                end(Ended::failed(reason, NOT_RENDERED));
            }
        }
    }

    fn has_work(queue: &RenderQueue) -> bool {
        !queue.pending.is_empty()
    }

    fn runner_failed(queue: &mut RenderQueue, rows: &mut Rows) {
        queue.pending.clear();
        queue.running = None;
        rows.rows.clear();
    }
}

/// Takes out of the line the requests `ask` replaces: the ones that wait
/// leave, and the one that renders is stopped. Their keys go to
/// `replaced`. See [`Ask::replaces`].
fn take_turns<S: StackHost>(
    job: &CatalogJob<StudioRenders<S>>,
    queue: &mut RenderQueue,
    ask: &Ask,
    replaced: &mut Vec<String>,
) {
    if let Some(running) = &queue.running
        && ask.replaces(&running.ask)
    {
        running.superseded.request();
    }
    let mut gone = Vec::new();
    queue.pending.retain(|old| {
        let replaces = ask.replaces(old);
        if replaces {
            replaced.push(old.key.clone());
            gone.push(job_id_of(old));
        }
        !replaces
    });
    // A render that is ending keeps the row it shares with a request that
    // repeated it.
    let running = queue
        .running
        .as_ref()
        .map(|running| job_id_of(&running.ask));
    job.update(|rows| {
        for job_id in gone
            .iter()
            .filter(|job_id| running.as_ref() != Some(job_id))
        {
            rows.remove(job_id);
        }
    });
}

/// Puts a request in the line of pictures to render, and sees that the
/// database's runner renders it. A request that repeats one waiting or
/// rendering joins it, unless that render is ending: then it waits for a
/// new turn. The requests it replaces leave ([`take_turns`]). A request
/// that a newer one in the line replaces ends as replaced: its picture
/// was prepared after the newer one was asked for.
pub(super) fn request<S: StackHost>(line: &StudioRenderLine<S>, state: &Arc<S>, ask: Ask) {
    let database_id = ask.ctx.catalog().id.clone();
    let job = line.renders.job(&database_id);
    let mut replaced = Vec::new();
    line.renders.request(state, &database_id, |queue| {
        let job_id = job_id_of(&ask);
        let raise = |ask: &Ask| {
            job.update(|rows| {
                if let Some(row) = rows.of(&job_id) {
                    row.priority = sooner(row.priority, ask.priority);
                }
            })
        };
        if let Some(running) = &mut queue.running
            && running.ask.key == ask.key
            && !running.ending()
        {
            running.ask.renew(&ask);
            let renewed = running.ask.clone();
            raise(&renewed);
            take_turns(&job, queue, &renewed, &mut replaced);
            // A request to keep the export, made while the same export
            // renders, waits behind it and finds the file.
            if !ask.save_to_project || renewed.save_to_project {
                return;
            }
        }
        if let Some(pending) = queue.pending.iter_mut().find(|old| old.key == ask.key) {
            pending.join(&ask);
            let joined = pending.clone();
            raise(&joined);
            take_turns(&job, queue, &joined, &mut replaced);
            return;
        }
        let newer_has_the_turn = queue
            .running
            .iter()
            .filter(|running| !running.ending())
            .map(|running| &running.ask)
            .chain(&queue.pending)
            .any(|newer| newer.replaces(&ask));
        if newer_has_the_turn {
            replaced.push(ask.key.clone());
            return;
        }
        take_turns(&job, queue, &ask, &mut replaced);
        let row = row_of(&ask);
        queue.pending.push(ask);
        job.update(|rows| rows.add(row));
    });
    for key in replaced {
        line.end(&key, Ended::said(REPLACED));
    }
}

/// Takes out of the line of pictures to render the requests `ask`
/// replaces, when `ask` itself joins the preparing job.
pub(super) fn give_way<S: StackHost>(line: &StudioRenderLine<S>, ask: &Ask) {
    let Some(job) = line.renders.existing(&ask.ctx.catalog().id) else {
        return;
    };
    let mut replaced = Vec::new();
    take_turns(&job, &mut job.queue(), ask, &mut replaced);
    for key in replaced {
        line.end(&key, Ended::said(REPLACED));
    }
}

/// Stop the render `job_id`. See [`StudioRenderLine::stop`].
pub(super) fn stop<S: StackHost>(line: &StudioRenderLine<S>, job_id: &str) -> bool {
    for catalog in line.renders.catalogs() {
        let Some(job) = line.renders.existing(&catalog) else {
            continue;
        };
        let mut found = false;
        let mut ended = Vec::new();
        job.stop_if(|queue| {
            let waiting = queue.pending.len();
            queue.pending.retain(|pending| {
                if job_id_of(pending) == job_id {
                    ended.push(pending.key.clone());
                    false
                } else {
                    true
                }
            });
            let waited = queue.pending.len() != waiting;
            let running = match &mut queue.running {
                Some(running) if job_id_of(&running.ask) == job_id => {
                    running.stopped = true;
                    true
                }
                _ => false,
            };
            found = waited || running;
            if waited && !running {
                job.update(|rows| rows.remove(job_id));
            }
            running
        });
        for key in ended {
            line.end(&key, Ended::said(STOPPED));
        }
        if found {
            return true;
        }
    }
    false
}

/// The render that holds the request `key`, by its job id.
pub(super) fn job_of_ask<S: StackHost>(
    line: &StudioRenderLine<S>,
    database_id: &DatabaseId,
    key: &str,
) -> Option<String> {
    let job = line.renders.existing(database_id)?;
    let queue = job.queue();
    queue
        .running
        .iter()
        .map(|running| &running.ask)
        .chain(&queue.pending)
        .find(|ask| ask.key == key)
        .map(job_id_of)
}

/// Adds the stores the line's requests are prepared into.
pub(super) fn stores(queue: &RenderQueue, stores: &mut std::collections::HashSet<PathBuf>) {
    stores.extend(
        queue
            .running
            .iter()
            .map(|running| &running.ask)
            .chain(&queue.pending)
            .map(|ask| ask.store.clone()),
    );
}

#[cfg(test)]
pub(super) fn is_idle<S: StackHost>(line: &StudioRenderLine<S>, database_id: &DatabaseId) -> bool {
    line.renders.existing(database_id).is_none_or(|job| {
        let queue = job.queue();
        !queue.has_runner() && queue.pending.is_empty() && queue.running.is_none()
    })
}

enum Outcome {
    /// The file is in the cache, and in the project when that was asked.
    Rendered,
    /// The picture's store, or a tool's result, is not there.
    NotPrepared,
    /// The file is in the cache, but the project could not keep it, with
    /// the reason.
    NotKept(String),
}

/// Renders the request's picture and writes its file and the record
/// beside it. A file already in the cache is not rendered again.
fn render<S: StackHost>(
    state: &Arc<S>,
    job: &CatalogJob<StudioRenders<S>>,
    turn: &Turn,
    halt: &Halt<S>,
) -> Result<Outcome, String> {
    let ask = &turn.ask;
    // A request that joined since may have raised the priority.
    let priority = job
        .queue()
        .running
        .as_ref()
        .map_or(ask.priority, |running| running.ask.priority);
    let mut turns = Turns::new(state.as_ref());
    let waits = |waiting_for: Option<&str>| {
        show(job, &turn.job_id, |row| {
            row.waiting_for = waiting_for.map(str::to_string)
        })
    };
    if !turns.step(priority, halt, waits) {
        return Err(halt.reason().to_string());
    }
    let looked = super::look(state.as_ref(), &ask.ctx, &ask.document_id, &ask.wanted())
        .map_err(|error| error.message())?;
    // The sweep and the storage budget leave the store while this reads
    // it, and its tools' results with it.
    let _in_use = state
        .stack_previews()
        .studio_renders
        .hold_store(&looked.plan.store);
    let Some(key) = looked.artifact_key(state.as_ref(), &ask.ctx, ask.output, &ask.place) else {
        return Ok(Outcome::NotPrepared);
    };
    let cache = ask.ctx.catalog().cache_dir_path.as_path();
    let path = picture::artifact_path(cache, &ask.document_id, &key, ask.output);
    let kept = |saved: Result<(), String>| match saved {
        Ok(()) => Outcome::Rendered,
        Err(reason) => Outcome::NotKept(reason),
    };
    if let Some(artifact) = picture::find_artifact(cache, &ask.document_id, &key, ask.output) {
        if ask.save_to_project && !looked.picture.keeps(&artifact) {
            return Ok(kept(save_to_project(
                state.as_ref(),
                ask,
                &path,
                artifact.sidecar,
                None,
            )));
        }
        return Ok(Outcome::Rendered);
    }
    show(job, &turn.job_id, |row| {
        row.stage = Stage::Rendering;
        row.detail.clear();
        row.percent = Some(0);
    });
    let store = &looked.plan.store;
    // The render reads the store from here on: the storage budget culls
    // it last.
    psf_stacking::hosted::note_served(store);
    let files = picture::StoredFiles {
        store: picture::documents(state.as_ref(), &ask.ctx).map_err(|error| error.message())?,
        cache: picture::document_cache(cache, &ask.document_id),
    };
    // The render's own threads tell how far it has got.
    let progress = {
        let job = state
            .stack_previews()
            .studio_renders
            .renders
            .job(&ask.ctx.catalog().id);
        let job_id = turn.job_id.clone();
        Progress::new(move |share| {
            let percent = percent_of(share);
            job.update(|rows| {
                if let Some(row) = rows.of(&job_id)
                    && row.percent != Some(percent)
                {
                    row.percent = Some(percent);
                }
            });
        })
    };
    let (_lease, pool) = leased_pool(
        state.as_ref(),
        priority,
        &looked.plan.stacks.prepare[0].path,
        "studio-render",
    )?;
    let rendered = pool
        .install(|| {
            render_document(
                &looked.picture.document,
                store,
                &files,
                &ResultsBeside(store.clone()),
                &ask.place,
                &RenderDocument {
                    region: RenderRegion::Crop,
                    stop: Some(halt.signal()),
                    progress: Some(progress),
                },
            )
        })
        .map_err(|error| {
            if halt.requested() {
                halt.reason().to_string()
            } else {
                error
            }
        })?;
    if halt.requested() {
        return Err(halt.reason().to_string());
    }
    // A long render ends later than the storage budget's few minutes.
    psf_stacking::hosted::note_served(store);
    let mut tools_unavailable = looked.plan.unavailable.clone();
    tools_unavailable.extend(looked.readiness.unavailable());
    let sidecar = Sidecar {
        width: rendered.image.width,
        height: rendered.image.height,
        not_drawn: rendered.not_drawn.clone(),
        tools_unavailable,
        revision: match ask.source {
            Source::Revision(revision) => Some(revision),
            Source::Draft(_) => None,
        },
        store_key: looked.readiness.store_key.clone().unwrap_or_default(),
        rendered_unix_seconds: chrono::Utc::now().timestamp(),
        saved_sha256: None,
    };
    pool.install(|| {
        write_artifact(
            &rendered,
            &path,
            ask.output,
            looked.picture.document.proof(),
            &sidecar,
        )
    })?;
    if ask.save_to_project {
        return Ok(kept(save_to_project(
            state.as_ref(),
            ask,
            &path,
            sidecar,
            Some(&rendered),
        )));
    }
    Ok(Outcome::Rendered)
}

/// Writes a rendered picture as `output` to `path`, then the record beside
/// it. An export has the colors of `proof`, the document's space and
/// intent, as PSF Studio writes it; every color file says what space it is
/// in. Each
/// is written beside its place and renamed, the file first: a file with
/// no record is not served, and is written over by the next render.
pub(super) fn write_artifact(
    rendered: &Rendered,
    path: &Path,
    output: Output,
    proof: seiza_compose::space::Proof,
    sidecar: &Sidecar,
) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    let image = &rendered.image;
    match output {
        Output::Preview(size) => {
            let written = temporary_beside(path);
            let saved = psf_studio_scene::export::write_preview_of_side(
                &written,
                image.width,
                image.height,
                &image.data,
                rendered.peak,
                size.side(),
            );
            finish_written(saved, &written, path)?;
        }
        Output::Export(format) => psf_studio_scene::export::write_file(
            rendered,
            path,
            &WriteFile {
                tiff_float: format == ExportFormat::Tiff32,
                jpeg_sdr_only: false,
                space: proof.space,
                intent: proof.intent,
                long_side: None,
            },
        )?,
    }
    write_sidecar(path, sidecar)
}

fn write_sidecar(path: &Path, sidecar: &Sidecar) -> Result<(), String> {
    let text = serde_json::to_string(sidecar).map_err(|error| error.to_string())?;
    psf_studio_core::prepare::write_atomically(&picture::sidecar_path(path), text)
        .map_err(|error| format!("{error:#}"))
}

/// The SHA-256 of the file at `path`, read a piece at a time.
fn file_sha256(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Keeps an export in the project: the file goes into the database's
/// Studio folder under its hash, and the document's record lists it with
/// the revision it was rendered from, as an export PSF Studio uploads is.
/// With the rendered picture in hand, its small preview becomes the
/// revision's.
fn save_to_project<S: StackHost>(
    state: &S,
    ask: &Ask,
    path: &Path,
    mut sidecar: Sidecar,
    rendered: Option<&Rendered>,
) -> Result<(), String> {
    let (Output::Export(format), Source::Revision(revision)) = (ask.output, &ask.source) else {
        return Err("only an export of a saved revision is kept in the project".to_string());
    };
    let sha256 = file_sha256(path)?;
    // The preview of the picture as exported, written beside the export.
    let preview = rendered.and_then(|rendered| {
        let preview = path.with_extension("preview.png");
        let image = &rendered.image;
        psf_studio_scene::export::write_preview(
            &preview,
            image.width,
            image.height,
            &image.data,
            rendered.peak,
        )
        .ok()?;
        let sha256 = file_sha256(&preview).ok()?;
        Some((preview, sha256))
    });
    let kept = (|| -> anyhow::Result<()> {
        // The lock every Studio document request takes.
        let _one_at_a_time = state.lock_studio_documents();
        state
            .refuse_studio_write_during_move(&ask.ctx.catalog().id)
            .map_err(|error| anyhow::anyhow!(error.message()))?;
        let store = picture::documents(state, &ask.ctx)
            .map_err(|error| anyhow::anyhow!(error.message()))?;
        let keep = |file: &Path, sha256: &str| -> anyhow::Result<()> {
            if store.has_file(sha256)? {
                return Ok(());
            }
            let incoming = store.incoming_file()?;
            let copied = std::fs::copy(file, &incoming)
                .map_err(anyhow::Error::from)
                .and_then(|_| store.keep_file(&incoming, sha256));
            if copied.is_err() {
                let _ = std::fs::remove_file(&incoming);
            }
            copied
        };
        keep(path, &sha256)?;
        let preview_sha = match &preview {
            Some((file, preview_sha)) => keep(file, preview_sha).ok().map(|()| preview_sha.clone()),
            None => None,
        };
        // A name of at most 120 characters with its extension.
        let stem: String = ask.name.chars().take(110).collect();
        let added = store.add_export(
            &ask.document_id,
            psf_guard_studio_pictures::studio_documents::NewExport {
                sha256: sha256.clone(),
                revision: *revision,
                name: format!("{}.{}", stem.trim(), format.extension()),
                format: format.name().to_string(),
                preview: preview_sha,
            },
            &ask.by,
            psf_guard_core::auth_registry::unix_now(),
        )?;
        if added.is_none() {
            anyhow::bail!("the picture was deleted while its export was rendered");
        }
        Ok(())
    })();
    if let Some((preview, _)) = &preview {
        let _ = std::fs::remove_file(preview);
    }
    kept.map_err(|error| {
        format!("The export was rendered but not kept in the project: {error:#}")
    })?;
    sidecar.saved_sha256 = Some(sha256);
    write_sidecar(path, &sidecar)
}
