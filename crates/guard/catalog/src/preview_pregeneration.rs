//! Preview pre-generation: writing the previews a viewer will ask for before
//! anyone opens them, one runner thread per catalog.
//!
//! A server started with pre-generation on requests a pass for every
//! catalog at start and every five minutes ([`spawn`]). A pass lists the
//! catalog's images and keeps those whose enabled previews are missing or
//! older than the cache expiry. It renders them in batches on leased
//! background workers. Before each batch the pass waits while a person's
//! work runs, and the pass ends when the cache volume nears its limit.
//!
//! A frame whose file is not below the catalog's image folders counts once:
//! the pass remembers it, later passes skip it until the folder index lists
//! its file name, and the server logs how many frames have no file when
//! that number changes.
//!
//! The header lists a pass that has previews to write. Pause ends the pass
//! after its current batch, and no further pass runs for that catalog until
//! Resume or until the server restarts. Resume starts a new pass, which
//! skips the previews already written. A preview someone opens is still
//! made at once by the preview queue (`preview_queue.rs`).

use psf_stacking::ids::ImageId;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use rayon::prelude::*;
use serde::Serialize;

use crate::image_previews::PreviewHost;
use crate::preview_queue::{GenJob, GenKind};
use crate::quality_catalog::QualityCatalog;
use psf_guard_core::host::{ComputeBudget, InteractiveWork, ServerRuntime};
use psf_guard_core::job_line::catalog::{CatalogJob, CatalogWork, Step};
use psf_guard_core::preview_generation::max_dimensions_for_size;
use psf_stacking::concurrency::{ComputePool, Priority, Stop};
use psf_stacking::models::AcquiredImage;
use std::marker::PhantomData;

/// The stretch pre-generation renders with. It matches the request path's
/// defaults, because an artifact rendered with anything else is one the
/// viewer never asks for.
pub const MIDTONE: f64 = 0.2;
pub const SHADOW: f64 = -2.8;
/// How often the timer requests a pass for each catalog.
const PASS_EVERY: Duration = Duration::from_secs(300);
/// How often a pass that waits for a person's work checks again.
const POLL: Duration = Duration::from_millis(500);
/// The annotated image pre-generation writes: the size and star count the
/// viewer asks for by default.
const ANNOTATED_SIZE: &str = "screen";
const ANNOTATED_MAX_STARS: usize = 1000;

/// A catalog's pending pass, and what its passes found.
#[derive(Default)]
pub struct Queue {
    /// A pass waits to run.
    pending: bool,
    /// The frames whose file a pass did not find, by image id, with the
    /// file name the folder index must list before a pass tries again.
    missing: std::collections::HashMap<ImageId, String>,
    /// How many frames had no file when the server last logged it.
    missing_logged: usize,
}

/// Where a catalog's pre-generation stands, for the header.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PregenerationStatus {
    /// Whether a pass runs.
    pub active: bool,
    /// Images this pass writes previews for. 0 while the pass checks which
    /// images need them.
    pub total: usize,
    /// Images done, written or failed.
    pub done: usize,
    /// Previews written.
    pub written: usize,
    /// Previews that could not be written.
    pub failed: usize,
    /// Frames whose file is not below the image folders. Their previews
    /// are not counted in `total` or `failed`.
    pub missing: usize,
    /// The person's work the pass waits for, if it waits.
    pub waiting_for: Option<String>,
}

/// Preview pre-generation, run on one thread per catalog. Catalogs are keyed
/// by database id.
pub struct Pregeneration<H>(PhantomData<fn() -> H>);

type Job<H> = CatalogJob<Pregeneration<H>>;

/// The server that pre-generates previews: a [`PreviewHost`] with the
/// pre-generation jobs and how full each cache volume may get.
pub trait PregenerationHost: PreviewHost {
    /// The pre-generation jobs, one per catalog.
    fn pregeneration_jobs(
        &self,
    ) -> &psf_guard_core::job_line::catalog::CatalogJobs<Pregeneration<Self>>;
    /// Whether background work may still write previews into `cache_dir`:
    /// its volume is below the band the next storage pass would clear.
    fn room_for_previews(&self, cache_dir: &std::path::Path) -> bool;
}

impl<H: PregenerationHost> CatalogWork for Pregeneration<H> {
    type Host = H;
    type Key = psf_guard_core::catalog::CatalogKey;
    type Queue = Queue;
    type Status = PregenerationStatus;
    type Item = ();
    const RUNNER: &'static str = "preview-pregeneration";
    /// The batch in hand finishes before the server stops, so no preview is
    /// left half written; no new batch starts.
    const SHUTDOWN_WAITS_FOR: Option<&'static str> = Some("preview pre-generation");

    fn next(
        _: &H,
        _: &psf_guard_core::catalog::CatalogKey,
        queue: &mut Queue,
        _: Instant,
    ) -> Step<()> {
        if std::mem::take(&mut queue.pending) {
            Step::Run(())
        } else {
            Step::Exit
        }
    }

    fn run(
        state: &Arc<H>,
        catalog: &psf_guard_core::catalog::CatalogKey,
        job: &Job<H>,
        (): (),
        stop: &Stop,
    ) {
        run_logged(state, catalog, job, stop);
    }

    fn has_work(queue: &Queue) -> bool {
        queue.pending
    }

    fn runner_failed(queue: &mut Queue, status: &mut PregenerationStatus) {
        queue.pending = false;
        status.active = false;
        status.waiting_for = None;
    }
}

/// Request pre-generation for every catalog at start and every five minutes,
/// when the server was started with it on.
pub fn spawn<H: PregenerationHost>(state: &Arc<H>) {
    if !state.image_previews().pregeneration.is_enabled() {
        return;
    }
    tracing::info!("Preview pre-generation is on");
    psf_guard_core::schedule::every(
        state,
        "preview pre-generation",
        psf_guard_core::schedule::Every::after(Duration::ZERO, PASS_EVERY),
        |state| async move {
            for ctx in state.quality_catalogs() {
                request(&state, &ctx.catalog().key());
            }
        },
    );
}

/// Request a pass for the catalog with database id `catalog`. Nothing
/// happens while a pass runs. While the job is paused, the pass runs at
/// Resume.
pub fn request<H: PregenerationHost>(
    state: &Arc<H>,
    catalog: &psf_guard_core::catalog::CatalogKey,
) {
    if state.shutdown().is_stopping() {
        return;
    }
    let jobs = state.pregeneration_jobs();
    if jobs.job(catalog).queue().running() {
        return;
    }
    jobs.request(state, catalog, |queue| queue.pending = true);
}

/// Where the catalog's pre-generation stands.
pub fn status<H: PregenerationHost>(
    state: &H,
    catalog: &psf_guard_core::catalog::CatalogKey,
) -> PregenerationStatus {
    state
        .pregeneration_jobs()
        .existing(catalog)
        .map(|job| job.status())
        .unwrap_or_default()
}

/// `812 of 4,000 images`.
pub fn label(done: usize, total: usize) -> String {
    use psf_guard_core::job_text::{grouped, plural};
    format!(
        "{} of {} {}",
        grouped(done.min(total)),
        grouped(total),
        plural(total, "image", "images")
    )
}

fn run_logged<H: PregenerationHost>(state: &Arc<H>, catalog: &str, job: &Job<H>, stop: &Stop) {
    let Some(ctx) = state
        .quality_catalogs()
        .into_iter()
        .find(|ctx| ctx.catalog().key().as_str() == catalog)
    else {
        return;
    };
    let missing = job.queue().missing.len();
    job.update(|status| {
        *status = PregenerationStatus {
            active: true,
            missing,
            ..Default::default()
        }
    });
    match run(state, &*ctx, job, stop) {
        Ok(()) => {
            let status = job.status();
            if status.total > 0 {
                tracing::info!(
                    "Pre-generated previews for {} of {} images (db={}): {} written, {} failed{}",
                    status.done,
                    status.total,
                    ctx.catalog().id,
                    status.written,
                    status.failed,
                    if stop.requested() { "; paused" } else { "" }
                );
            }
        }
        Err(error) => tracing::error!(
            "Preview pre-generation failed (db={}): {error:#}",
            ctx.catalog().id
        ),
    }
    report_missing(&*ctx, job);
    // Paused: a new pass runs at Resume and skips the previews written.
    if stop.requested() && !state.shutdown().is_stopping() {
        job.queue().pending = true;
    }
    job.update(|status| {
        status.active = false;
        status.waiting_for = None;
    });
}

fn run<H: PregenerationHost>(
    state: &Arc<H>,
    ctx: &dyn QualityCatalog,
    job: &Job<H>,
    stop: &Stop,
) -> anyhow::Result<()> {
    // Previews written now would be culled by the next pass of the cache
    // budget and written again by the next pre-generation pass.
    if !state.room_for_previews(&ctx.catalog().cache_dir_path) {
        tracing::debug!(
            "Pre-generation skips this pass (db={}): the cache volume is near its limit",
            ctx.catalog().id
        );
        return Ok(());
    }
    let remembered = job.queue().missing.clone();
    let listed = pending_images(&**state, ctx, &remembered)?;
    let missing = listed.still_missing.len();
    job.queue().missing = listed.still_missing;
    job.update(|status| status.missing = missing);
    let pending = listed.pending;
    if pending.is_empty() {
        return Ok(());
    }
    job.update(|status| status.total = pending.len());
    // Pre-generation loads full frames, so the memory ceiling of a frame
    // this size applies.
    let frame_pixels = probe_frame_pixels(ctx, &pending);
    let budget = psf_stacking::concurrency::plan_workers(
        None,
        &state.worker_policy(),
        Priority::Background,
        frame_pixels,
    );
    tracing::info!(
        "Pre-generating previews for {} images (db={}) — {}",
        pending.len(),
        ctx.catalog().id,
        budget.rationale
    );
    let batch_size = budget.workers.max(1) * 2;
    let mut pending: std::collections::VecDeque<Pending> = pending.into();
    while !pending.is_empty() {
        if !may_continue(&**state, ctx, job, stop) {
            break;
        }
        let batch: Vec<Pending> = pending.drain(..batch_size.min(pending.len())).collect();
        // Leased per batch, so a pass that waits for a person's work holds
        // no workers.
        let lease = state.lease_workers(Priority::Background, budget.workers.min(batch.len()));
        let pool = ComputePool::take("preview-pregeneration", lease.workers)?;
        let rows = image_rows(ctx, &batch)?;
        let rendered: Vec<Option<Rendered>> = pool.install(|| {
            batch
                .par_iter()
                .map(|image| {
                    // An image that has not started steps aside for a pause,
                    // a server stop, or a person's work.
                    if stop.requested()
                        || state.shutdown().is_stopping()
                        || state.interactive_job_active()
                    {
                        return None;
                    }
                    // An image deleted since the pass listed it needs no
                    // preview.
                    Some(match rows.get(&image.image_id) {
                        Some(row) => render(&**state, ctx, image, row),
                        None => Rendered::default(),
                    })
                })
                .collect()
        });
        {
            let mut queue = job.queue();
            for (image, rendered) in batch.iter().zip(&rendered) {
                if rendered.as_ref().is_some_and(|rendered| rendered.missing) {
                    queue
                        .missing
                        .insert(image.image_id, image.file_only.clone());
                }
            }
        }
        let missing = job.queue().missing.len();
        job.update(|status| {
            for image in rendered.iter().flatten() {
                status.done += 1;
                status.written += image.written;
                status.failed += image.failed;
            }
            status.missing = missing;
        });
        // Images that stepped aside go first in the next batch.
        for (image, rendered) in batch.into_iter().zip(rendered).rev() {
            if rendered.is_none() {
                pending.push_front(image);
            }
        }
    }
    Ok(())
}

/// Whether the pass starts its next batch. It waits while a person's work
/// runs, and ends on a pause, at server shutdown, or when the cache volume
/// nears its limit. A batch in progress can still pass the limit by the
/// previews it writes.
fn may_continue<H: PregenerationHost>(
    state: &H,
    ctx: &dyn QualityCatalog,
    job: &Job<H>,
    stop: &Stop,
) -> bool {
    let running = state.wait_for_interactive_work_unless(
        POLL,
        || stop.requested(),
        |waiting_for| job.update(|status| status.waiting_for = waiting_for.map(str::to_string)),
    );
    running && !stop.requested() && state.room_for_previews(&ctx.catalog().cache_dir_path)
}

/// An image with previews to write. Its database row is read again for its
/// batch, so a long pass does not keep every row and its metadata.
struct Pending {
    image_id: ImageId,
    file_only: String,
    target_name: String,
}

/// What a pass lists: the images to write previews for, and the frames an
/// earlier pass found no file for that are still not in the folder index.
struct Listed {
    pending: Vec<Pending>,
    still_missing: std::collections::HashMap<ImageId, String>,
}

/// The catalog's images whose enabled previews are missing or older than
/// the cache expiry. A frame in `missing` is left out while the folder
/// index does not list its file name; a frame deleted from the catalog, or
/// whose previews are written, is forgotten.
fn pending_images<H: PregenerationHost>(
    state: &H,
    ctx: &dyn QualityCatalog,
    missing: &std::collections::HashMap<ImageId, String>,
) -> anyhow::Result<Listed> {
    // The store opens the file again when it was replaced under it, so a
    // pass after a replacement still runs.
    let images = ctx.catalog().read_blocking(|conn| {
        psf_stacking::db::images::query(
            &psf_stacking::db::Database::new(conn),
            None,
            None,
            None,
            None,
        )
        .context("listing images for preview pre-generation")
    })?;
    // Only frames an earlier pass missed need the index, so a pass with
    // none builds no index.
    let tree = if missing.is_empty() {
        None
    } else {
        crate::refresh::directory_tree(ctx).ok()
    };
    let mut pending = Vec::new();
    let mut still_missing = std::collections::HashMap::new();
    for (image, _project, target_name) in images {
        let Some(file_only) = file_name(&image) else {
            continue;
        };
        if previews_to_write(state, ctx, &image, &file_only)?.is_empty() {
            continue;
        }
        if missing.contains_key(&image.id)
            && !tree
                .as_ref()
                .is_some_and(|tree| tree.find_file(&file_only).is_some())
        {
            still_missing.insert(image.id, file_only);
            continue;
        }
        pending.push(Pending {
            image_id: image.id,
            file_only,
            target_name,
        });
    }
    Ok(Listed {
        pending,
        still_missing,
    })
}

/// Log how many of the catalog's frames have no file, when that number
/// changed since the server last logged it.
fn report_missing<H: PregenerationHost>(ctx: &dyn QualityCatalog, job: &Job<H>) {
    let mut queue = job.queue();
    let missing = queue.missing.len();
    if missing == queue.missing_logged {
        return;
    }
    queue.missing_logged = missing;
    if missing == 0 {
        tracing::info!(
            "Every frame with previews to write has a file again (db={})",
            ctx.catalog().id
        );
    } else {
        let frames = psf_guard_core::job_text::plural(missing, "frame has", "frames have");
        tracing::warn!(
            "{missing} {frames} no file below the image folders (db={}). Pre-generation \
             skips them until the folder index lists their files.",
            ctx.catalog().id
        );
    }
}

/// The image's enabled previews that are missing or older than the cache
/// expiry: where each goes and how to render it. The cache paths are the
/// ones the request path builds from the same row, so the viewer finds what
/// this writes. They depend on the row's metadata, which a quality scan
/// rewrites, so a batch builds them again from the row it reads.
fn previews_to_write<H: PregenerationHost>(
    state: &H,
    ctx: &dyn QualityCatalog,
    image: &AcquiredImage,
    file_only: &str,
) -> anyhow::Result<Vec<(PathBuf, GenKind)>> {
    let config = &state.image_previews().pregeneration;
    let encoding = state.image_previews().encoding();
    // Warm whichever rendition this server serves by default.
    let color = state.image_previews().color_default();
    let revision = match crate::image_artifacts::rendered_artifact_mapping_revision(ctx, image) {
        Ok(revision) => revision,
        Err(error) => {
            tracing::debug!(
                "Image {} (db={}) is left out of pre-generation: {error:?}",
                image.id,
                ctx.catalog().id
            );
            return Ok(Vec::new());
        }
    };
    let path = |category: &str, key: &str| {
        psf_guard_core::image_artifacts::artifact_cache_path(ctx.catalog(), category, key, encoding)
            .map_err(|error| anyhow::anyhow!("{error:?}"))
    };
    let sizes = [
        ("screen", config.screen_enabled),
        ("large", config.large_enabled),
        ("original", config.original_enabled),
    ];
    let mut previews = Vec::new();
    for (size, _) in sizes.iter().filter(|(_, enabled)| *enabled) {
        let key = crate::image_artifacts::preview_cache_key(
            image,
            file_only,
            crate::image_artifacts::PreviewLook {
                size,
                stretch: true,
                midtone: MIDTONE,
                shadow: SHADOW,
                color,
            },
            revision.as_deref(),
        );
        let cache_path = path("previews", &key)?;
        if needs_writing(&cache_path, config.cache_expiry) {
            previews.push((
                cache_path,
                GenKind::Preview {
                    midtone: MIDTONE,
                    shadow: SHADOW,
                    max_dimensions: max_dimensions_for_size(size),
                    color,
                },
            ));
        }
    }
    if config.annotated_enabled {
        let key = crate::image_artifacts::annotated_cache_key(
            image,
            file_only,
            ANNOTATED_SIZE,
            ANNOTATED_MAX_STARS,
            revision.as_deref(),
        );
        let cache_path = path("annotated", &key)?;
        if needs_writing(&cache_path, config.cache_expiry) {
            previews.push((
                cache_path,
                GenKind::Annotated {
                    max_stars: ANNOTATED_MAX_STARS,
                    size: ANNOTATED_SIZE.to_string(),
                },
            ));
        }
    }
    Ok(previews)
}

/// The frame's file name, from the `FileName` in its metadata.
fn file_name(image: &AcquiredImage) -> Option<String> {
    let metadata: serde_json::Value = serde_json::from_str(&image.metadata).ok()?;
    let path = metadata["FileName"].as_str()?;
    Some(path.rsplit(['\\', '/']).next().unwrap_or(path).to_string())
}

/// Whether the preview at `path` is missing or older than `expiry`.
fn needs_writing(path: &std::path::Path, expiry: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .map_or(true, |modified| {
            modified.elapsed().unwrap_or_default() >= expiry
        })
}

/// The pixel count of the first pending frame on disk, found through the
/// directory tree without reading pixels. `None` when no frame resolves;
/// the budget then counts cores only.
fn probe_frame_pixels(ctx: &dyn QualityCatalog, pending: &[Pending]) -> Option<usize> {
    let tree = crate::refresh::directory_tree(ctx).ok()?;
    pending.iter().find_map(|image| {
        tree.find_file_first(&image.file_only)
            .and_then(|path| psf_stacking::concurrency::probe_frame_pixels(path))
    })
}

/// What rendering one image's previews came to.
#[derive(Default)]
struct Rendered {
    written: usize,
    failed: usize,
    /// The frame's file is not below the image folders.
    missing: bool,
}

/// The database rows of a batch's images, by id.
fn image_rows(
    ctx: &dyn QualityCatalog,
    batch: &[Pending],
) -> anyhow::Result<std::collections::HashMap<ImageId, AcquiredImage>> {
    let ids: Vec<ImageId> = batch.iter().map(|image| image.image_id).collect();
    let rows = ctx.catalog().read_blocking(|conn| {
        psf_stacking::db::images::by_ids(&psf_stacking::db::Database::new(conn), &ids)
            .context("reading images for preview pre-generation")
    })?;
    Ok(rows.into_iter().map(|row| (row.id, row)).collect())
}

/// Write the image's previews that are still missing, with cache paths
/// built from its current row.
fn render<H: PregenerationHost>(
    state: &H,
    ctx: &dyn QualityCatalog,
    image: &Pending,
    row: &AcquiredImage,
) -> Rendered {
    let previews = match previews_to_write(state, ctx, row, &image.file_only) {
        Ok(previews) if previews.is_empty() => return Rendered::default(),
        Ok(previews) => previews,
        Err(error) => {
            tracing::warn!(
                "Pre-generation could not place the previews of image {} (db={}): {error:#}",
                image.image_id,
                ctx.catalog().id
            );
            return Rendered {
                failed: 1,
                ..Rendered::default()
            };
        }
    };
    let fits_path =
        match crate::frame_files::find_fits_file(ctx, row, &image.target_name, &image.file_only) {
            Ok(path) => path,
            // Counted, and logged once for the catalog by `report_missing`.
            Err(psf_guard_api::error::AppError::NotFound) => {
                tracing::debug!(
                    "Pre-generation found no file for image {} (db={})",
                    image.image_id,
                    ctx.catalog().id
                );
                return Rendered {
                    missing: true,
                    ..Rendered::default()
                };
            }
            Err(error) => {
                tracing::warn!(
                    "Pre-generation could not look up the file of image {} (db={}): {error:?}",
                    image.image_id,
                    ctx.catalog().id
                );
                return Rendered {
                    failed: previews.len(),
                    ..Rendered::default()
                };
            }
        };
    let encoding = state.image_previews().encoding();
    let mut rendered = Rendered::default();
    for (cache_path, kind) in previews {
        // Written to a temporary file and renamed, so a viewer's poll never
        // reads a half-written preview.
        let job = GenJob {
            fits_path: fits_path.clone(),
            cache_path: cache_path.clone(),
            kind,
            encoding,
        };
        match crate::preview_queue::generate(&job) {
            Ok(()) => rendered.written += 1,
            Err(error) => {
                rendered.failed += 1;
                tracing::warn!(
                    "Pre-generation could not write {} for image {} (db={}): {error:#}",
                    cache_path.display(),
                    image.image_id,
                    ctx.catalog().id
                );
            }
        }
    }
    rendered
}

#[cfg(test)]
mod tests;
