//! A PSF Studio picture on the server as something to prepare and render:
//! its record and document, the channel stacks it is made from, the store
//! it is prepared into, and the name of each file rendered from it.

use crate::catalog::StackCatalog;
use crate::host::StackHost;
use psf_stacking::ids::{ProjectId, StackTarget, TargetId};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use psf_studio_core::prepare::PrepareStack;
use psf_studio_core::tools::host::ToolHost;
use psf_studio_scene::late_tools::LateStep;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::super::color::{self, StackColorSource};
use psf_guard_api::error::AppError;
use psf_guard_studio_pictures::studio_documents::{StackFingerprint, StudioDocuments};
use psf_stacking::ids::DatabaseId;
use psf_studio_core::studio::{Document, Place, StageKind, StepKind};

/// The folder below a database's cache folder that holds what the server
/// prepares and renders of its Studio pictures, one folder per document.
pub(crate) const FOLDER: &str = "studio";
/// The folder in a document's cache folder that holds its rendered files.
pub(crate) const RENDERS: &str = "renders";
/// The folder in a document's cache folder that holds its layer files
/// under names with the extension their reader needs.
pub(crate) const FILES: &str = "files";
/// The folder in a document's cache folder that every store of the
/// document is prepared from: its processing tools' kept results, the
/// plate solve of its first stack and the record of its backgrounds. A
/// change to the document's Linear steps gives it a new store, and the new
/// store reads the tools' results and the plate solve kept here, so a tool
/// whose image did not change does not run again, and the first stack is
/// not solved again.
pub(crate) const SOURCES: &str = "sources";

/// Where the server keeps what it prepares and renders of one document.
pub(crate) fn document_cache(cache_dir: &Path, document_id: &str) -> PathBuf {
    cache_dir.join(FOLDER).join(document_id)
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A document a person has not saved, posted to be rendered.
#[derive(Debug)]
pub(crate) struct Draft {
    /// The SHA-256 of the document as the server writes it, which names
    /// the draft in later requests.
    pub sha: String,
    pub document: Arc<Document>,
}

impl Draft {
    pub(crate) fn new(document: Document) -> Self {
        let sha = hex(Sha256::digest(document.to_json().as_bytes()));
        Self {
            sha,
            document: Arc::new(document),
        }
    }
}

/// Which document of a picture a request renders.
#[derive(Debug, Clone)]
pub(crate) enum Source {
    /// A saved revision.
    Revision(u32),
    Draft(Arc<Draft>),
}

impl Source {
    /// The source in a few characters, for a key.
    pub(crate) fn key(&self) -> String {
        match self {
            Self::Revision(revision) => format!("r{revision}"),
            Self::Draft(draft) => format!("d{}", draft.sha),
        }
    }
}

/// How large a preview is: the most pixels on its long side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(rename = "StudioRenderSize")]
#[serde(rename_all = "snake_case")]
pub enum PreviewSize {
    /// 1,024 pixels, as the preview PSF Studio uploads.
    #[default]
    Screen,
    /// 2,048 pixels.
    Large,
    /// Every pixel of the picture.
    Full,
}

impl PreviewSize {
    pub(crate) fn side(self) -> usize {
        match self {
            Self::Screen => psf_studio_scene::export::PREVIEW_SIDE,
            Self::Large => 2 * psf_studio_scene::export::PREVIEW_SIDE,
            Self::Full => usize::MAX,
        }
    }
}

/// The file formats the server writes an export in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StudioExportFormat")]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// TIFF at 16 bits per channel, in the working space.
    Tiff,
    /// TIFF as 32-bit floats, in the working space.
    Tiff32,
    /// PNG at 16 bits per channel, in sRGB.
    Png,
    /// FITS as 32-bit floats, in the working space.
    Fits,
    /// XISF as 32-bit floats, in the working space.
    Xisf,
    /// AVIF as HDR, Rec. 2020 with PQ.
    Avif,
    /// JPEG at 8 bits, in sRGB; an HDR picture's has a gain map.
    Jpeg,
}

impl ExportFormat {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 7] = [
        Self::Tiff,
        Self::Tiff32,
        Self::Png,
        Self::Fits,
        Self::Xisf,
        Self::Avif,
        Self::Jpeg,
    ];

    /// The extension of the file, which picks its writer.
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Tiff | Self::Tiff32 => "tif",
            Self::Png => "png",
            Self::Fits => "fits",
            Self::Xisf => "xisf",
            Self::Avif => "avif",
            Self::Jpeg => "jpg",
        }
    }

    /// The format's name in the API and in an export's record.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Tiff => "tiff",
            Self::Tiff32 => "tiff32",
            Self::Png => "png",
            Self::Fits => "fits",
            Self::Xisf => "xisf",
            Self::Avif => "avif",
            Self::Jpeg => "jpeg",
        }
    }

    pub(crate) fn content_type(self) -> &'static str {
        match self {
            Self::Tiff | Self::Tiff32 => "image/tiff",
            Self::Png => "image/png",
            Self::Fits => "application/fits",
            Self::Xisf => "application/octet-stream",
            Self::Avif => "image/avif",
            Self::Jpeg => "image/jpeg",
        }
    }
}

/// What a request makes of a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Output {
    /// An sRGB PNG at 8 bits, reduced from the full render.
    Preview(PreviewSize),
    Export(ExportFormat),
}

impl Output {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Preview(_) => "png",
            Self::Export(format) => format.extension(),
        }
    }

    fn key(self) -> String {
        match self {
            Self::Preview(size) => format!("preview:{size:?}"),
            Self::Export(format) => format!("export:{}", format.name()),
        }
    }
}

/// A picture as the server reads it for one request.
#[derive(Debug, Clone)]
pub(crate) struct Picture {
    pub id: String,
    pub name: String,
    pub project_id: ProjectId,
    pub target_id: Option<TargetId>,
    pub stacks: Vec<StackFingerprint>,
    /// The exports the project keeps of the picture, each with the
    /// revision it was made from.
    pub exports: Vec<psf_guard_studio_pictures::studio_documents::ExportEntry>,
    pub source: Source,
    pub document: Arc<Document>,
}

impl Picture {
    /// Whether the project keeps the rendered file `artifact` as an export
    /// of the revision this picture was read at. Revisions with the same
    /// pixels share a rendered file, and each is kept by its own request.
    pub(crate) fn keeps(&self, artifact: &Artifact) -> bool {
        let (Source::Revision(revision), Some(sha256)) =
            (&self.source, artifact.sidecar.saved_sha256.as_deref())
        else {
            return false;
        };
        self.exports
            .iter()
            .any(|export| export.revision == *revision && export.sha256 == sha256)
    }
}

/// A database's Studio documents, in the folder in use now.
pub(crate) fn documents<S: psf_guard_studio_pictures::host::StudioHost>(
    state: &S,
    ctx: &dyn StackCatalog,
) -> Result<StudioDocuments, AppError> {
    Ok(StudioDocuments::at(state.studio_folder(
        &ctx.catalog().id,
        &ctx.catalog().studio_home,
    )?))
}

/// Which document of a picture a request names, before it is read.
#[derive(Debug, Clone)]
pub(crate) enum Wanted {
    /// The newest revision.
    Newest,
    Revision(u32),
    Draft(Arc<Draft>),
}

/// Reads the picture `id` and the document `wanted` names from the
/// database's Studio folder. Not found when the document or the revision
/// is not there.
pub(crate) fn load<S: psf_guard_studio_pictures::host::StudioHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    id: &str,
    wanted: &Wanted,
) -> Result<Picture, AppError> {
    // The lock every Studio document request takes, so a folder move
    // switches between two reads, never inside one.
    let _one_at_a_time = state.lock_studio_documents();
    let store = documents(state, ctx)?;
    let record = store
        .record(id)
        .map_err(|error| AppError::BadRequest(error.to_string()))?
        .ok_or(AppError::NotFound)?;
    let (source, document) = match wanted {
        Wanted::Draft(draft) => (Source::Draft(draft.clone()), draft.document.clone()),
        Wanted::Newest | Wanted::Revision(_) => {
            let revision = match wanted {
                Wanted::Revision(revision) => *revision,
                _ => record.current().revision,
            };
            let text = store
                .revision(id, revision)
                .map_err(|error| AppError::BadRequest(error.to_string()))?
                .ok_or(AppError::NotFound)?;
            let document = Document::from_json(&text)
                .map_err(|error| AppError::BadRequest(error.to_string()))?;
            (Source::Revision(revision), Arc::new(document))
        }
    };
    Ok(Picture {
        id: record.id,
        name: record.name,
        project_id: record.project_id,
        target_id: record.target_id,
        stacks: record.stacks,
        exports: record.exports,
        source,
        document,
    })
}

/// The channel stacks a picture is prepared from, as the server has them
/// now.
pub(crate) struct Stacks {
    pub prepare: Vec<PrepareStack>,
    /// The same stacks as the color stack list gives them, the first of
    /// which says how the picture lies on the sky.
    pub sources: Vec<StackColorSource>,
}

/// Finds the stacks a picture's record lists among the target's current
/// channel stacks, one-shot-color channels and WBPP masters included.
///
/// A stack is found by its job and group. One whose job is gone, because
/// the channel was built again, is taken to be the target's one current
/// stack of the same filter. The stack's revision is the current one, so a
/// rebuilt stack gives the store a new key. A picture that records no
/// stack, or one this server no longer has, is refused with a conflict.
pub(crate) fn resolve_stacks(
    ctx: &dyn StackCatalog,
    picture: &Picture,
) -> Result<Stacks, AppError> {
    if picture.stacks.is_empty() {
        return Err(AppError::Conflict(
            "This picture records no channel stacks of this server, so the server cannot \
             render it. It was made from stack files on another computer."
                .into(),
        ));
    }
    let latest = color::load_latest_stacks(ctx, picture.project_id)?;
    let targets = color::collect_sources(ctx.catalog().stack_root.as_path(), &latest);
    // Each stack with whether it was made on a comet.
    let candidates: Vec<(&StackColorSource, bool)> = targets
        .iter()
        .filter(|(target_id, _)| {
            picture
                .target_id
                .is_none_or(|wanted| StackTarget::from(wanted) == **target_id)
        })
        .flat_map(|(_, target)| {
            target
                .by_role
                .values()
                .flatten()
                .map(|source| (source, false))
                .chain(target.comets.iter().map(|comet| (&comet.source, true)))
        })
        .collect();
    let gone = |filter: &str| {
        AppError::Conflict(format!(
            "The {filter} stack this picture was made from is no longer on this server. Open \
             the picture in PSF Studio to use the target's current stacks."
        ))
    };
    let mut sources: Vec<StackColorSource> = Vec::new();
    for fingerprint in &picture.stacks {
        let exact = candidates.iter().map(|(source, _)| source).find(|source| {
            source.job_id == fingerprint.job_id && source.group_index == fingerprint.group_index
        });
        let found = match exact {
            Some(source) => source,
            None => {
                // The filter's current stack, when the build the picture
                // was made from is gone: made on the comet when the
                // picture's was. Where the filter has a stack PSF Guard
                // made and a stack WBPP made, PSF Guard's is taken, as PSF
                // Studio opens a target.
                let of_filter = || {
                    candidates
                        .iter()
                        .filter(|(source, comet)| {
                            source.filter_name == fingerprint.filter_name
                                && *comet == fingerprint.comet
                        })
                        .map(|(source, _)| source)
                };
                let own = of_filter().any(|source| !source.wbpp);
                let mut same_filter = of_filter().filter(|source| !own || !source.wbpp);
                match (same_filter.next(), same_filter.next()) {
                    (Some(source), None) => source,
                    _ => return Err(gone(&fingerprint.filter_name)),
                }
            }
        };
        // A picture may have several stacks of one channel: the first is
        // the channel's input and the others are numbered inputs, in the
        // order the picture lists them. The same stack twice is refused.
        if sources
            .iter()
            .any(|known| known.job_id == found.job_id && known.group_index == found.group_index)
        {
            return Err(AppError::Conflict(format!(
                "This picture lists the same {} stack twice.",
                found.role.label()
            )));
        }
        sources.push((*found).clone());
    }
    let prepare = sources
        .iter()
        .map(|source| {
            PrepareStack::of_job(
                source.role,
                super::super::fits_path(
                    ctx.catalog().stack_root.as_path(),
                    &source.job_id,
                    source.group_index,
                ),
                &source.job_id,
                source.group_index as u64,
                &source.artifact_revision,
                Some(super::super::clipped_path(
                    ctx.catalog().stack_root.as_path(),
                    &source.job_id,
                    source.group_index,
                )),
            )
        })
        .collect();
    Ok(Stacks { prepare, sources })
}

/// The Linear tool steps of `document` that are on and whose tool `host`
/// cannot run, each with the reason.
pub(crate) fn unavailable_linear_tools<H: ToolHost + ?Sized>(
    document: &Document,
    host: &H,
) -> Vec<(uuid::Uuid, String)> {
    let mut unavailable = Vec::new();
    for step in &document.stage(StageKind::Linear).steps {
        if !step.enabled {
            continue;
        }
        let StepKind::Operation { settings, .. } = &step.kind else {
            continue;
        };
        let tool = psf_studio_core::studio::tool_of(step)
            .or_else(|| psf_studio_core::background_method::tool(settings));
        let Some(provider) = tool.and_then(|tool| tool["provider"].as_str()) else {
            continue;
        };
        if let Err(why) = host.schema(provider) {
            unavailable.push((step.id, why));
        }
    }
    unavailable
}

/// `document` as the server prepares it: with each Linear tool step whose
/// tool `host` cannot run turned off, and those steps in words with the
/// reason. A store prepared without a step leaves it for the render to
/// list as not run, so the picture is never silently another one.
pub(crate) fn as_the_server_runs<H: ToolHost + ?Sized>(
    document: &Document,
    host: &H,
) -> (Document, Vec<String>) {
    let mut runs = document.clone();
    let mut unavailable = Vec::new();
    for (id, why) in unavailable_linear_tools(document, host) {
        let Some((_, step)) = document.step(id) else {
            continue;
        };
        runs.set_step_enabled(id, false);
        let on = step
            .band
            .as_deref()
            .map(|band| format!(" ({band})"))
            .unwrap_or_default();
        unavailable.push(format!("{}{on}: {why}", step.kind.name()));
    }
    (runs, unavailable)
}

/// What the server prepares a picture into.
pub(crate) struct Plan {
    pub stacks: Stacks,
    /// The document with the Linear tools the server lacks turned off.
    pub runs: Document,
    /// Those tools, in words, with why each cannot run.
    pub unavailable: Vec<String>,
    /// The picture's tile store. Its record and the results of its late
    /// tools are beside it.
    pub store: PathBuf,
}

impl Plan {
    /// The folder the store is prepared from: the document's [`SOURCES`],
    /// which every store of the document shares.
    pub(crate) fn sources(&self) -> PathBuf {
        sources_of(&self.store)
    }

    /// The first stack's identity, which the plate solve kept in
    /// [`Self::sources`] is of.
    pub(crate) fn first_identity(&self) -> String {
        let first = &self.stacks.sources[0];
        psf_studio_core::calibration::stack_identity(
            &first.job_id,
            first.group_index as u64,
            &first.artifact_revision,
        )
    }
}

/// The folder every store of a document is prepared from ([`SOURCES`]),
/// beside the store at `store`.
pub(crate) fn sources_of(store: &Path) -> PathBuf {
    store
        .parent()
        .map_or_else(|| PathBuf::from(SOURCES), |folder| folder.join(SOURCES))
}

/// Links into the late tools' folder of the store at `store` the results
/// the document's other stores kept, so a late tool whose image is the
/// same under the new store finds its result there: a result's name is
/// made from everything its image depends on. Each is a hard link, or a
/// copy where one cannot be made, and one the folder has is left as it is.
pub(crate) fn share_late_results(store: &Path) {
    let Some(folder) = store.parent() else {
        return;
    };
    let own = psf_studio_scene::late_tools::folder(store);
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let other = entry.path();
        if other == own
            || other
                .extension()
                .is_none_or(|extension| extension != "late")
            || !other.is_dir()
        {
            continue;
        }
        let Ok(results) = std::fs::read_dir(&other) else {
            continue;
        };
        for result in results.flatten() {
            let name = result.file_name();
            let text = name.to_string_lossy();
            // A tool's input image and a result being written are not
            // results.
            if text.starts_with('.') || text.contains(".input.") || !text.ends_with(".fits") {
                continue;
            }
            let to = own.join(&name);
            if to.exists() || std::fs::create_dir_all(&own).is_err() {
                continue;
            }
            if std::fs::hard_link(result.path(), &to).is_err() {
                let temporary = own.join(format!(".{text}.copying"));
                if std::fs::copy(result.path(), &temporary).is_ok() {
                    let _ = std::fs::rename(&temporary, &to);
                }
                let _ = std::fs::remove_file(&temporary);
            }
        }
    }
}

/// Plans a picture's store. The store's file is named by the digest of the
/// store's planned key (`psf_studio_core::prepare::planned_key`: the
/// stacks' revisions, the Linear steps that run, continuum subtraction and
/// the stretches kept in the store) and of the Gaia photometry catalog
/// color calibration reads, so a store under a name is the store the
/// document needs.
pub(crate) fn plan<S: StackHost>(
    state: &S,
    ctx: &dyn StackCatalog,
    picture: &Picture,
    stacks: Stacks,
) -> Result<Plan, AppError> {
    let (runs, unavailable) = as_the_server_runs(&picture.document, state.workers());
    let planned = psf_studio_core::prepare::planned_key(&stacks.prepare, &runs, true)
        .map_err(|error| AppError::BadRequest(format!("{error:#}")))?;
    let catalog = state
        .astrometry()
        .gaia_photometry_signature()
        .and_then(|signature| serde_json::to_string(&signature).ok())
        .unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(b"studio-store-v1\0");
    hasher.update(planned.as_bytes());
    hasher.update([0]);
    hasher.update(catalog.as_bytes());
    if calibrates_lines_alone(&runs) {
        // Such a picture was once prepared without a plate solve, which
        // left its lines uncalibrated: that store goes by another name.
        hasher.update(b"\0lines");
    }
    let digest = hex(hasher.finalize());
    let store = document_cache(ctx.catalog().cache_dir_path.as_path(), &picture.id)
        .join(format!("{}.pgtiles", &digest[..32]));
    Ok(Plan {
        stacks,
        runs,
        unavailable,
        store,
    })
}

/// Whether color calibration of `document` is of narrowband lines alone:
/// it has no red, green and blue.
pub(super) fn calibrates_lines_alone(document: &Document) -> bool {
    let channels = document.channels();
    let rgb = ["red", "green", "blue"]
        .iter()
        .all(|name| channels.iter().any(|channel| channel == name));
    !rgb && psf_studio_core::calibration::wants_calibration(document)
}

/// One tool step after the Linear stage, as the server finds it.
pub(crate) struct Late {
    pub step: LateStep,
    /// Whether its result is beside the store.
    pub present: bool,
    /// Why the server cannot run its tool, when it cannot.
    pub unavailable: Option<String>,
}

/// How far a picture is prepared.
pub(crate) struct Readiness {
    /// The store's key, when the store and its record are written.
    pub store_key: Option<String>,
    /// The document's tool steps after the Linear stage that are on.
    pub late: Vec<Late>,
}

impl Readiness {
    /// Whether nothing is left to prepare: the store is written, and every
    /// late tool the server can run has run.
    pub(crate) fn complete(&self) -> bool {
        self.store_key.is_some()
            && self
                .late
                .iter()
                .all(|late| late.present || late.unavailable.is_some())
    }

    /// The tools the server cannot run, in words with the reason.
    pub(crate) fn unavailable(&self) -> Vec<String> {
        self.late
            .iter()
            .filter(|late| !late.present)
            .filter_map(|late| {
                late.unavailable
                    .as_ref()
                    .map(|why| format!("{}: {why}", late.step.words))
            })
            .collect()
    }
}

/// The key of the plan's store, when the store is written and the record
/// beside it is that store's. A store whose colors are still the camera's
/// has none, so it is prepared again
/// ([`psf_studio_core::calibration::prepared_in_camera_colors`]).
fn prepared_store_key(plan: &Plan) -> Option<String> {
    let record = psf_studio_core::prepare::read_prepared_record(&plan.store)?;
    let key = record.get("store_key")?.as_str()?.to_string();
    let outdated = psf_studio_core::calibration::prepared_in_camera_colors(
        &record,
        &plan.runs,
        &plan.sources(),
        &plan.first_identity(),
    );
    (!outdated).then_some(key)
}

pub(crate) fn readiness<H: ToolHost + ?Sized>(
    document: &Document,
    plan: &Plan,
    host: &H,
) -> Readiness {
    let store_key = prepared_store_key(plan);
    let steps: Vec<LateStep> = psf_studio_scene::late_tools::late_steps(document, &plan.store)
        .into_iter()
        .filter(|step| step.enabled)
        .collect();
    let has_result = |step: &LateStep| {
        store_key.is_some()
            && psf_studio_scene::late_tools::found_result(&plan.store, step).is_some()
    };
    // A tool after one the server cannot run is not run either, and is
    // listed with the tool it waits for.
    let unavailable = psf_studio_scene::late_tools::unavailable_in_order(host, &steps, &has_result);
    let late = steps
        .into_iter()
        .zip(unavailable)
        .map(|(step, unavailable)| Late {
            present: has_result(&step),
            step,
            unavailable,
        })
        .collect();
    Readiness { store_key, late }
}

/// The SHA-256 of each file a visible file layer of `document` shows, in
/// the layers' order.
pub(crate) fn layer_files(document: &Document) -> Vec<String> {
    document
        .layers()
        .iter()
        .filter(|layer| layer.visible)
        .filter_map(|layer| layer.source.file())
        .map(|file| file.stamp.sha256.clone())
        .collect()
}

/// Everything a rendered file depends on, as the name of the file.
///
/// It is the SHA-256 of: the store's key; the document with what changes
/// no pixel taken out (its name and, for a preview, its Export stage);
/// each layer file's hash and whether the server has it; each late tool's
/// result identity and whether it has run; Seiza's compositor version and
/// this server's scene version; the output; and the place.
pub(crate) fn artifact_key(
    store_key: &str,
    document: &Document,
    files: &[(String, bool)],
    late: &[(String, bool)],
    output: Output,
    place: &Place,
) -> String {
    let mut pixels = psf_studio_scene::render::pixel_document(document);
    if matches!(output, Output::Preview(_))
        && let Some(export) = pixels["stages"]
            .as_array_mut()
            .and_then(|stages| stages.get_mut(StageKind::Export as usize))
    {
        // A preview is the picture, whatever its export is set to be.
        export["steps"] = serde_json::Value::Array(Vec::new());
    }
    if matches!(output, Output::Preview(_))
        && let Some(map) = pixels.as_object_mut()
    {
        // A preview is sRGB, whatever colors an export has.
        map.remove("output_space");
        map.remove("output_intent");
    }
    let mut described = serde_json::json!({
        "version": 1,
        "store": store_key,
        "document": pixels,
        "files": files,
        "late": late,
        "compose": seiza_compose::OUTPUT_VERSION,
        "scene": psf_studio_scene::SCENE_VERSION,
        "output": output.key(),
        "place": place,
    });
    if matches!(output, Output::Export(_)) {
        // Since every color file the server writes says what space it is
        // in, and a PNG or JPEG is in the document's space, not sRGB.
        described["tagged"] = serde_json::json!(1);
    }
    hex(Sha256::digest(described.to_string().as_bytes()))
}

/// What names one request before its picture is prepared: the document
/// (a revision, or a draft by its hash), the output and the place. Two
/// requests with one key are one request.
pub(crate) fn ask_key(document_id: &str, source: &Source, output: Output, place: &Place) -> String {
    let place = serde_json::to_string(place).unwrap_or_default();
    hex(Sha256::digest(
        format!(
            "studio-ask-v1\0{document_id}\0{}\0{}\0{place}",
            source.key(),
            output.key()
        )
        .as_bytes(),
    ))
}

/// The requests among which the newest wins: one output of one picture at
/// one place, for its saved revisions, or for the drafts one person
/// posts.
///
/// A draft and a revision are in different slots, so a person's draft and
/// the saved picture a page shows are both rendered. So are two people's
/// drafts. Within a slot a newer request takes an older one's turn only
/// when it is at least as urgent: see `Ask::replaces`.
pub(crate) fn slot(
    document_id: &str,
    source: &Source,
    by: &str,
    output: Output,
    place: &Place,
) -> String {
    let place = serde_json::to_string(place).unwrap_or_default();
    let of = match source {
        Source::Revision(_) => "revision".to_string(),
        Source::Draft(_) => format!("draft of {by}"),
    };
    format!("{document_id}\0{of}\0{}\0{place}", output.key())
}

/// The id of a job in the job line, which Stop takes.
pub(crate) fn job_id(kind: &str, database_id: &DatabaseId, rest: &str) -> String {
    hex(Sha256::digest(
        format!("studio-{kind}-v1\0{database_id}\0{rest}").as_bytes(),
    ))
}

/// What is kept beside a rendered file: what the picture is without, and
/// what it was made from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Sidecar {
    pub width: usize,
    pub height: usize,
    /// What the document asks for that the picture does not have, by name.
    #[serde(default)]
    pub not_drawn: Vec<String>,
    /// The tools the server could not run, each with the reason.
    #[serde(default)]
    pub tools_unavailable: Vec<String>,
    /// The revision rendered; none for a draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    pub store_key: String,
    pub rendered_unix_seconds: i64,
    /// The export in the project this file was saved as, by its SHA-256.
    /// The document's record says which revisions it was saved for: see
    /// [`Picture::keeps`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_sha256: Option<String>,
}

/// A rendered file in the cache.
#[derive(Debug, Clone)]
pub(crate) struct Artifact {
    pub key: String,
    pub path: PathBuf,
    pub sidecar: Sidecar,
}

pub(crate) fn artifact_path(
    cache_dir: &Path,
    document_id: &str,
    key: &str,
    output: Output,
) -> PathBuf {
    document_cache(cache_dir, document_id)
        .join(RENDERS)
        .join(format!("{key}.{}", output.extension()))
}

pub(crate) fn sidecar_path(artifact: &Path) -> PathBuf {
    artifact.with_extension("json")
}

/// The rendered file under `key`, when it and its record are both there.
pub(crate) fn find_artifact(
    cache_dir: &Path,
    document_id: &str,
    key: &str,
    output: Output,
) -> Option<Artifact> {
    let path = artifact_path(cache_dir, document_id, key, output);
    if !path.is_file() {
        return None;
    }
    let sidecar = serde_json::from_slice(&std::fs::read(sidecar_path(&path)).ok()?).ok()?;
    Some(Artifact {
        key: key.to_string(),
        path,
        sidecar,
    })
}

/// Where a render reads a picture's layer files on the server: the Studio
/// folder keeps each under its SHA-256 alone, and Seiza picks a file's
/// reader by its extension, so each is linked (or, across volumes, copied)
/// into the document's cache folder under its hash with the extension of
/// the layer's file name.
pub(crate) struct StoredFiles {
    pub store: StudioDocuments,
    /// The document's cache folder.
    pub cache: PathBuf,
}

impl psf_studio_scene::render::LayerFiles for StoredFiles {
    fn path(&self, file: &psf_studio_core::studio::LayerFile) -> Option<PathBuf> {
        // `file_path` refuses a hash that is not 64 hex digits, and the
        // stored name's extension is letters and digits only.
        let kept = self.store.file_path(&file.stamp.sha256).ok()?;
        if !kept.is_file() {
            return None;
        }
        let folder = self.cache.join(FILES);
        let named = folder.join(file.stored_name());
        if named.is_file() {
            return Some(named);
        }
        std::fs::create_dir_all(&folder).ok()?;
        let temporary = folder.join(format!(
            ".{}.{}",
            uuid::Uuid::new_v4().simple(),
            file.stored_name()
        ));
        let placed = std::fs::hard_link(&kept, &temporary)
            .or_else(|_| std::fs::copy(&kept, &temporary).map(|_| ()))
            .and_then(|()| std::fs::rename(&temporary, &named));
        if placed.is_err() {
            let _ = std::fs::remove_file(&temporary);
            // Another render placed the same file first.
            return named.is_file().then_some(named);
        }
        Some(named)
    }
}

/// Whether the server has the file with the hash `sha256`.
pub(crate) fn has_file(store: &StudioDocuments, sha256: &str) -> bool {
    store.has_file(sha256).unwrap_or(false)
}
