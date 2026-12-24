//! User-directed source-frame search for a suspicious stack region.

use super::{
    color::{self, StackColorJob},
    source_fingerprint, StackGroupState, StackGroupStatus, StackJobState, StackPreviewJob,
    StackPreviewManager, MAX_REMEMBERED_JOBS,
};
use crate::catalog::StackCatalog;
use crate::host::StackHost;
use axum::{
    extract::{Path, State},
    http::{
        header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE},
        StatusCode,
    },
    response::Response,
    Json,
};
use psf_guard_core::file_body::file_body;
use psf_stacking::ids::ImageId;
use seiza_imgproc::components::{largest_connected_component, BinaryComponent, Connectivity};
use seiza_stacking::{
    AffineTransform, CalibrationMasters, ReferenceRegion, RegisteredFrameMapping,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
};

use crate::catalog::RouteCatalog;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_stacking::db::Database;
use psf_stacking::ids::DatabaseId;

const ARTIFACT_SEARCH_CACHE_VERSION: u32 = 4;
const MIN_REGION_EDGE: usize = 8;
const MAX_REGION_EDGE: usize = 512;
const MAX_ANALYSIS_SAMPLES: usize = 65_536;
const MAX_TOTAL_ANALYSIS_SAMPLES: usize = 4_000_000;
const MAX_RESULTS_PER_GROUP: usize = 50;
const OUTLIER_SIGMA: f32 = 5.0;
const ROBUST_PEAK_QUANTILE: f32 = 0.9995;
const MIN_OUTLIER_SAMPLES: usize = 3;

#[derive(Debug, Clone, Deserialize)]
pub struct ArtifactSearchRequest {
    pub artifact_revision: String,
    pub region: ReferenceRegion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactSearchState {
    Queued,
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactMorphology {
    Ring,
    BroadDark,
    Linear,
    Compact,
    Diffuse,
    #[default]
    Unclassified,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct ArtifactSearchResult {
    pub image_id: ImageId,
    pub filter_name: String,
    pub acquired_unix_seconds: Option<i64>,
    pub grading_status: i32,
    pub score: f32,
    pub peak_sigma: f32,
    pub bright_fraction: f32,
    pub dark_fraction: f32,
    pub coverage_fraction: f32,
    #[ts(type = "'strong' | 'possible' | 'low'")]
    pub evidence: String,
    #[ts(type = "'bright' | 'dark' | 'mixed'")]
    pub direction: String,
    #[serde(default)]
    pub morphology: ArtifactMorphology,
    pub crop_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
pub struct ArtifactSearchJob {
    pub schema_version: u32,
    pub search_id: String,
    pub database_id: DatabaseId,
    pub source_job_id: String,
    #[ts(type = "'mono' | 'color'")]
    pub source_kind: String,
    pub group_index: Option<usize>,
    pub artifact_revision: String,
    pub region: ReferenceRegion,
    pub state: ArtifactSearchState,
    pub phase: String,
    pub total_work_units: usize,
    pub completed_work_units: usize,
    pub created_unix_seconds: i64,
    #[serde(default)]
    pub notes: Vec<String>,
    pub results: Vec<ArtifactSearchResult>,
    pub error: Option<String>,
}

#[derive(Clone)]
struct SearchSource {
    image_id: ImageId,
    filter_name: String,
    acquired_unix_seconds: Option<i64>,
    grading_status: i32,
    path: PathBuf,
    mapping: RegisteredFrameMapping,
    output_transform: Option<AffineTransform>,
    fingerprint: String,
}

#[derive(Clone)]
struct SearchGroup {
    label: String,
    expected_calibration_fingerprint: String,
    /// The masters the stack actually applied. Selection fingerprints are
    /// computed before builds, so with non-fatal builds two runs can share
    /// a fingerprint yet calibrate differently; crops must not silently
    /// compare against differently calibrated pixels. Empty for stacks
    /// recorded before this field existed — those skip the check.
    expected_masters_signature: String,
    /// The mode the stack calibrated under, so the search resolves the same
    /// way. Stacks recorded before the field existed were built in `Auto`.
    calibration_mode: psf_stacking::calibration::CalibrationMode,
    /// Per-session identity from the stack, when it recorded one. Lets the
    /// search validate session by session — a night whose every frame was
    /// rejected is absent here without invalidating the rest — and pins
    /// each session's fitted pedestal.
    expected_sessions: Vec<psf_stacking::calibration::CalibrationSessionDetail>,
    sources: Vec<SearchSource>,
}

type StackSearchGroup = (StackGroupStatus, Option<AffineTransform>, Option<String>);

struct PreparedSearch {
    public: ArtifactSearchJob,
    groups: Vec<SearchGroup>,
    reference_width: usize,
    reference_height: usize,
    stack_root: PathBuf,
    calibration_root: PathBuf,
}

struct LoadedCrop {
    source: SearchSource,
    analysis: SampleGrid,
}

struct SampleGrid {
    width: usize,
    height: usize,
    values: Vec<f32>,
}

impl<S: StackHost> StackPreviewManager<S> {
    fn get_artifact_search(&self, search_id: &str) -> Option<ArtifactSearchJob> {
        self.artifact_jobs.lock().unwrap().get(search_id).cloned()
    }

    fn insert_artifact_search(&self, job: ArtifactSearchJob) -> bool {
        let mut jobs = self.artifact_jobs.lock().unwrap();
        if jobs.len() >= MAX_REMEMBERED_JOBS && !jobs.contains_key(&job.search_id) {
            let Some(oldest) = jobs
                .values()
                .filter(|entry| {
                    matches!(
                        entry.state,
                        ArtifactSearchState::Completed | ArtifactSearchState::Failed
                    )
                })
                .min_by_key(|entry| entry.created_unix_seconds)
                .map(|entry| entry.search_id.clone())
            else {
                return false;
            };
            jobs.remove(&oldest);
        }
        jobs.insert(job.search_id.clone(), job);
        true
    }

    fn update_artifact_search(&self, search_id: &str, update: impl FnOnce(&mut ArtifactSearchJob)) {
        if let Some(job) = self.artifact_jobs.lock().unwrap().get_mut(search_id) {
            update(job);
        }
    }
}

pub async fn start_mono_artifact_search<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, job_id, group_index)): Path<(DatabaseId, String, usize)>,
    Json(request): Json<ArtifactSearchRequest>,
) -> Result<Json<ApiResponse<ArtifactSearchJob>>, AppError> {
    super::validate_job_id(&job_id)?;
    validate_region(request.region)?;
    let stack = load_stack_job(&state, &ctx, &job_id)?;
    if stack.database_id != ctx.catalog().id.as_str() {
        return Err(AppError::NotFound);
    }
    if stack.artifact_revision != request.artifact_revision {
        return Err(AppError::Conflict(
            "The displayed stack was rebuilt; reopen it before searching".into(),
        ));
    }
    let group = stack
        .groups
        .get(group_index)
        .filter(|group| group.index == group_index && group.state == StackGroupState::Ready)
        .ok_or(AppError::NotFound)?
        .clone();
    let stacks = searched_stacks(&group, "this", None, None)?;
    let ctx_arc = Arc::clone(&ctx.stack_catalog());
    let prepared = tokio::task::spawn_blocking(move || {
        prepare_search(
            &ctx_arc,
            &job_id,
            "mono",
            Some(group_index),
            &request,
            stacks,
        )
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Artifact preparation failed: {error}")))??;
    start_prepared_search(state, &ctx, prepared).await
}

pub async fn start_color_artifact_search<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, job_id)): Path<(DatabaseId, String)>,
    Json(request): Json<ArtifactSearchRequest>,
) -> Result<Json<ApiResponse<ArtifactSearchJob>>, AppError> {
    super::validate_job_id(&job_id)?;
    validate_region(request.region)?;
    let color_job = load_color_job(&state, &ctx, &job_id)?;
    if color_job.database_id != ctx.catalog().id.as_str()
        || color_job.state != StackJobState::Completed
    {
        return Err(AppError::NotFound);
    }
    if color_job.artifact_revision != request.artifact_revision {
        return Err(AppError::Conflict(
            "The displayed color preview was rebuilt; reopen it before searching".into(),
        ));
    }
    let stack_sources = load_color_stack_sources(&state, &ctx, &color_job)?;
    let ctx_arc = Arc::clone(&ctx.stack_catalog());
    let prepared = tokio::task::spawn_blocking(move || {
        prepare_search(&ctx_arc, &job_id, "color", None, &request, stack_sources)
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Artifact preparation failed: {error}")))??;
    start_prepared_search(state, &ctx, prepared).await
}

pub async fn get_artifact_search<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, search_id)): Path<(DatabaseId, String)>,
) -> Result<Json<ApiResponse<ArtifactSearchJob>>, AppError> {
    validate_search_id(&search_id)?;
    let job = load_artifact_job(&state, &ctx, &search_id)?;
    if job.database_id != ctx.catalog().id.as_str() {
        return Err(AppError::NotFound);
    }
    let job = refresh_result_grades(&ctx, job).await?;
    Ok(Json(ApiResponse::success(job)))
}

pub async fn get_artifact_crop<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db_id, search_id, image_id)): Path<(DatabaseId, String, ImageId)>,
) -> Result<Response, AppError> {
    validate_search_id(&search_id)?;
    let job = load_artifact_job(&state, &ctx, &search_id)?;
    if job.database_id != ctx.catalog().id.as_str()
        || !job.results.iter().any(|result| result.image_id == image_id)
    {
        return Err(AppError::NotFound);
    }
    let path = artifact_crop_path(ctx.catalog().stack_root.as_path(), &search_id, image_id);
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let length = file
        .metadata()
        .await
        .map_err(|error| AppError::InternalError(format!("Failed to stat artifact crop: {error}")))?
        .len();
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "image/png")
        .header(CONTENT_LENGTH, length)
        .header(CACHE_CONTROL, "private, max-age=31536000, immutable")
        .body(file_body(file))
        .map_err(|error| AppError::InternalError(format!("Failed to serve artifact crop: {error}")))
}

async fn start_prepared_search<S: StackHost>(
    state: Arc<S>,
    ctx: &RouteCatalog,
    prepared: PreparedSearch,
) -> Result<Json<ApiResponse<ArtifactSearchJob>>, AppError> {
    if let Some(existing) = state
        .stack_previews()
        .get_artifact_search(&prepared.public.search_id)
        && matches!(
            existing.state,
            ArtifactSearchState::Queued
                | ArtifactSearchState::Running
                | ArtifactSearchState::Completed
        )
    {
        let existing = refresh_result_grades(ctx, existing).await?;
        let _ = state
            .stack_previews()
            .insert_artifact_search(existing.clone());
        return Ok(Json(ApiResponse::success(existing)));
    }
    if let Ok(bytes) = std::fs::read(artifact_manifest_path(
        &prepared.stack_root,
        &prepared.public.search_id,
    )) && let Ok(existing) = serde_json::from_slice::<ArtifactSearchJob>(&bytes)
        && existing.state == ArtifactSearchState::Completed
    {
        let existing = refresh_result_grades(ctx, existing).await?;
        let _ = state
            .stack_previews()
            .insert_artifact_search(existing.clone());
        return Ok(Json(ApiResponse::success(existing)));
    }
    let response = prepared.public.clone();
    if !state
        .stack_previews()
        .insert_artifact_search(response.clone())
    {
        return Err(AppError::BadRequest(format!(
            "At most {MAX_REMEMBERED_JOBS} artifact searches may be active at once"
        )));
    }
    enqueue_search(state, prepared);
    Ok(Json(ApiResponse::success(response)))
}

async fn refresh_result_grades(
    ctx: &RouteCatalog,
    mut job: ArtifactSearchJob,
) -> Result<ArtifactSearchJob, AppError> {
    if job.state != ArtifactSearchState::Completed || job.results.is_empty() {
        return Ok(job);
    }
    let image_ids = job
        .results
        .iter()
        .map(|result| result.image_id)
        .collect::<Vec<_>>();
    let grades = ctx
        .catalog()
        .read(move |conn| {
            Ok::<_, AppError>(
                psf_stacking::db::images::by_ids(&Database::new(conn), &image_ids)
                    .map_err(AppError::db)?
                    .into_iter()
                    .map(|image| (image.id, image.grading_status))
                    .collect::<HashMap<_, _>>(),
            )
        })
        .await?;
    for result in &mut job.results {
        if let Some(grading_status) = grades.get(&result.image_id) {
            result.grading_status = *grading_status;
        }
    }
    Ok(job)
}

fn load_stack_job<S: StackHost>(
    state: &Arc<S>,
    ctx: &RouteCatalog,
    job_id: &str,
) -> Result<StackPreviewJob, AppError> {
    if let Some(job) = state.stack_previews().get(job_id) {
        return Ok(job);
    }
    let bytes = std::fs::read(super::manifest_path(
        ctx.catalog().stack_root.as_path(),
        job_id,
    ))
    .map_err(|_| AppError::NotFound)?;
    serde_json::from_slice(&bytes)
        .map_err(|error| AppError::InternalError(format!("Invalid stack manifest: {error}")))
}

fn load_color_job<S: StackHost>(
    state: &Arc<S>,
    ctx: &RouteCatalog,
    job_id: &str,
) -> Result<StackColorJob, AppError> {
    state
        .stack_previews()
        .get_color(job_id)
        .map(Ok)
        .unwrap_or_else(|| {
            color::load_persisted_color_job(ctx.catalog().stack_root.as_path(), job_id)
        })
}

fn load_color_stack_sources<S: StackHost>(
    state: &Arc<S>,
    ctx: &RouteCatalog,
    color_job: &StackColorJob,
) -> Result<Vec<StackSearchGroup>, AppError> {
    let stacks = color_job
        .sources
        .iter()
        .map(|source| {
            let transform = source.registration_transform.ok_or_else(|| {
                AppError::BadRequest(format!(
                    "Rebuild the color preview before searching {}; its registration transform was not retained",
                    source.role.label()
                ))
            })?;
            let stack = load_stack_job(state, ctx, &source.job_id)?;
            if stack.artifact_revision != source.artifact_revision {
                return Err(AppError::Conflict(format!(
                    "The {} channel stack changed; rebuild the color preview",
                    source.role.label()
                )));
            }
            let group = stack
                .groups
                .get(source.group_index)
                .filter(|group| {
                    group.index == source.group_index && group.state == StackGroupState::Ready
                })
                .ok_or(AppError::NotFound)?
                .clone();
            searched_stacks(
                &group,
                &format!("the {}", source.role.label()),
                Some(source.role.label()),
                Some(transform.as_affine()),
            )
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok(stacks.into_iter().flatten().collect())
}

/// The stacks whose frames are searched for what a channel's stack shows:
/// one, or each telescope's of a fused stack. `then` carries the channel's
/// pixels to the picture's. `which` names the stack in an error, and
/// `label` the channel in the results when the picture has several.
fn searched_stacks(
    group: &StackGroupStatus,
    which: &str,
    label: Option<&str>,
    then: Option<AffineTransform>,
) -> Result<Vec<StackSearchGroup>, AppError> {
    group
        .integrated_stacks()
        .into_iter()
        .map(|(telescope, stack)| {
            let to_stack = stack
                .sky_orientation
                .as_ref()
                .filter(|orientation| orientation.is_current())
                .map(|orientation| orientation.source_to_output)
                .ok_or_else(|| {
                    AppError::BadRequest(format!(
                        "Rebuild {which} stack before searching; its output mapping is missing"
                    ))
                })?;
            let to_picture = then.map_or(to_stack, |then| to_stack.then(then));
            let label = match (label, telescope) {
                (label, None) => label.map(str::to_string),
                (Some(label), Some(telescope)) => Some(format!("{label}, {telescope}")),
                (None, Some(telescope)) => Some(telescope),
            };
            Ok((stack, Some(to_picture), label))
        })
        .collect()
}

fn prepare_search(
    ctx: &Arc<dyn StackCatalog>,
    source_job_id: &str,
    source_kind: &str,
    group_index: Option<usize>,
    request: &ArtifactSearchRequest,
    stack_groups: Vec<StackSearchGroup>,
) -> Result<PreparedSearch, AppError> {
    let reference_path = if source_kind == "mono" {
        super::original_preview_path(
            ctx.catalog().stack_root.as_path(),
            source_job_id,
            group_index.unwrap_or(0),
        )
    } else {
        color::color_original_preview_path(ctx.catalog().stack_root.as_path(), source_job_id)
    };
    let reference_reader = image::ImageReader::open(reference_path).map_err(|error| {
        AppError::InternalError(format!("Failed to read the stack dimensions: {error}"))
    })?;
    let (reference_width, reference_height) =
        reference_reader.into_dimensions().map_err(|error| {
            AppError::InternalError(format!("Failed to read the stack dimensions: {error}"))
        })?;
    let reference_width = reference_width as usize;
    let reference_height = reference_height as usize;
    validate_region_bounds(request.region, reference_width, reference_height)?;

    let mut groups = Vec::new();
    let mut notes = Vec::new();
    let mut hasher = Sha256::new();
    hasher.update(ctx.catalog().id.as_str().as_bytes());
    hasher.update(source_job_id.as_bytes());
    hasher.update(source_kind.as_bytes());
    hasher.update(request.artifact_revision.as_bytes());
    hasher.update(ARTIFACT_SEARCH_CACHE_VERSION.to_le_bytes());
    hash_region(&mut hasher, request.region);

    for (group, output_transform, role_label) in stack_groups {
        let label = role_label.unwrap_or_else(|| {
            if group.filter_name.is_empty() {
                "No filter".into()
            } else {
                group.filter_name.clone()
            }
        });
        let decisions = group
            .frames
            .iter()
            .filter(|frame| matches!(frame.disposition.as_str(), "reference" | "accepted"))
            .cloned()
            .collect::<Vec<_>>();
        if decisions.len() < 3 {
            notes.push(format!(
                "{label} has only {} integrated frames; at least three are needed to rank a suspect",
                decisions.len()
            ));
            continue;
        }
        let ids = decisions
            .iter()
            .map(|frame| ImageId::from(frame.image_id))
            .collect::<Vec<_>>();
        let images = ctx.catalog().read_blocking(|conn| {
            Ok::<_, AppError>(
                psf_stacking::db::images::by_ids(&Database::new(conn), &ids)
                    .map_err(AppError::db)?
                    .into_iter()
                    .map(|image| (image.id, image))
                    .collect::<HashMap<_, _>>(),
            )
        })?;
        if images.len() != ids.len() {
            return Err(AppError::Conflict(
                "One or more stack inputs are no longer in the database".into(),
            ));
        }
        let mut sources = Vec::with_capacity(decisions.len());
        for decision in decisions {
            let image = images
                .get(&ImageId(decision.image_id))
                .ok_or(AppError::NotFound)?;
            let filename =
                psf_guard_quality::nina_metadata::filename_from_metadata(&image.metadata)
                    .ok_or_else(|| {
                        AppError::BadRequest("Stack input metadata has no FITS filename".into())
                    })?;
            let path = ctx.find_frame_file(image, &group.target_name, &filename)?;
            let fingerprint = source_fingerprint(&path);
            if decision.source_fingerprint.as_deref() != Some(fingerprint.as_str()) {
                return Err(AppError::Conflict(format!(
                    "Image {} changed after this stack was built; rebuild the stack before searching",
                    image.id
                )));
            }
            let mapping = decision.registered_mapping.ok_or_else(|| {
                AppError::BadRequest(
                    "Rebuild this stack before searching; its frame mappings were not retained"
                        .into(),
                )
            })?;
            let source = SearchSource {
                image_id: image.id,
                filter_name: if group.filter_name.is_empty() {
                    label.clone()
                } else {
                    group.filter_name.clone()
                },
                acquired_unix_seconds: image.acquired_date,
                grading_status: image.grading_status,
                path,
                mapping,
                output_transform,
                fingerprint,
            };
            hasher.update(source.image_id.to_le_bytes());
            hasher.update(source.fingerprint.as_bytes());
            hasher.update(serde_json::to_vec(&source.mapping).map_err(|error| {
                AppError::InternalError(format!("Failed to encode frame mapping: {error}"))
            })?);
            hasher.update(
                serde_json::to_vec(&source.output_transform).map_err(|error| {
                    AppError::InternalError(format!("Failed to encode output transform: {error}"))
                })?,
            );
            sources.push(source);
        }
        groups.push(SearchGroup {
            label,
            expected_calibration_fingerprint: group.calibration.fingerprint,
            expected_masters_signature: group.calibration.masters_signature,
            calibration_mode: group.calibration.mode,
            expected_sessions: group.calibration.session_details,
            sources,
        });
    }
    if groups.is_empty() {
        return Err(AppError::BadRequest(notes.first().cloned().unwrap_or_else(
            || "No integrated source frames can be searched".into(),
        )));
    }
    let search_id = hex_digest(hasher.finalize());
    let total_work_units = groups
        .iter()
        .map(|group| group.sources.len() + group.sources.len().min(MAX_RESULTS_PER_GROUP))
        .sum();
    Ok(PreparedSearch {
        public: ArtifactSearchJob {
            schema_version: 2,
            search_id,
            database_id: ctx.catalog().id.clone(),
            source_job_id: source_job_id.into(),
            source_kind: source_kind.into(),
            group_index,
            artifact_revision: request.artifact_revision.clone(),
            region: request.region,
            state: ArtifactSearchState::Queued,
            phase: "Waiting for the stack processor".into(),
            total_work_units,
            completed_work_units: 0,
            created_unix_seconds: chrono::Utc::now().timestamp(),
            notes,
            results: Vec::new(),
            error: None,
        },
        groups,
        reference_width,
        reference_height,
        stack_root: ctx.catalog().stack_root.clone(),
        calibration_root: ctx.catalog().calibration_root.clone(),
    })
}

/// A search waiting in the stack line, as a person's work: it reads and
/// calibrates source frames on the stack worker.
struct SearchTask<S> {
    host: std::marker::PhantomData<fn() -> S>,
    prepared: PreparedSearch,
    /// The entry's stop flag, which the line tracks until the search ends.
    stop: psf_stacking::concurrency::Stop,
}

impl<S: StackHost> super::Task<S> for SearchTask<S> {
    fn what(&self) -> &'static str {
        "an artifact search"
    }

    fn run(self: Box<Self>, state: &Arc<S>, worker: &super::Worker<'_, S>) {
        let SearchTask {
            host: _,
            prepared,
            stop: own,
        } = *self;
        let search_id = prepared.public.search_id.clone();
        let stop = worker.stop_flag();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_search(state, prepared, stop)
        }));
        state
            .stack_previews()
            .line
            .forget_if_current(&search_id, &own);
        if ran.is_err() {
            state
                .stack_previews()
                .update_artifact_search(&search_id, |job| {
                    job.state = ArtifactSearchState::Failed;
                    job.error = Some("The artifact search stopped unexpectedly.".into());
                });
        }
    }

    fn stopped(self: Box<Self>, state: &Arc<S>) {
        let search_id = &self.prepared.public.search_id;
        state
            .stack_previews()
            .line
            .forget_if_current(search_id, &self.stop);
        state
            .stack_previews()
            .update_artifact_search(search_id, |job| {
                job.state = ArtifactSearchState::Failed;
                job.phase = "Stopped before it started".into();
                job.error = Some("Stopped.".into());
            });
    }
}

/// Queue the search in the stack line. A person is waiting on it: it goes
/// ahead of automatic work, and stops an automatic build that is running.
fn enqueue_search<S: StackHost>(state: Arc<S>, prepared: PreparedSearch) {
    let search_id = prepared.public.search_id.clone();
    // Tracked, so Stop in the header reaches it by its id.
    let stop = state.stack_previews().line.track(&search_id);
    let entry = super::Entry::new(
        search_id.as_str(),
        super::Lane::Main,
        stop.clone(),
        Box::new(SearchTask {
            host: std::marker::PhantomData::<fn() -> S>,
            prepared,
            stop,
        }),
    )
    .tier(super::tier_of(false));
    super::submit_entry(&state, entry, None);
    super::interrupt_automatic(state.as_ref());
}

fn run_search<S: StackHost>(
    state: &Arc<S>,
    prepared: PreparedSearch,
    stop: &psf_stacking::concurrency::Stop,
) {
    let search_id = prepared.public.search_id.clone();
    let database_id = prepared.public.database_id.clone();
    let stack_root = prepared.stack_root.clone();
    state
        .stack_previews()
        .update_artifact_search(&search_id, |job| {
            job.state = ArtifactSearchState::Running;
            job.phase = "Preparing source frames".into();
        });
    let result = run_search_inner(state, &prepared, stop);
    state
        .stack_previews()
        .update_artifact_search(&search_id, |job| match result {
            Ok(results) => {
                job.results = results;
                job.state = ArtifactSearchState::Completed;
                job.phase = "Source-frame search complete".into();
                job.completed_work_units = job.total_work_units;
            }
            Err(error) => {
                job.state = ArtifactSearchState::Failed;
                job.phase = "Source-frame search failed".into();
                job.error = Some(error);
            }
        });
    if let Some(job) = state.stack_previews().get_artifact_search(&search_id)
        && let Err(error) = persist_artifact_job(&stack_root, &job)
    {
        tracing::warn!("Failed to persist artifact search {search_id}: {error}");
    }
    tracing::info!("Artifact search {search_id} finished for database {database_id}");
}

fn run_search_inner<S: StackHost>(
    state: &Arc<S>,
    prepared: &PreparedSearch,
    stop: &psf_stacking::concurrency::Stop,
) -> Result<Vec<ArtifactSearchResult>, String> {
    let ctx = state
        .catalog(&prepared.public.database_id)
        .ok_or_else(|| "The database is no longer configured".to_string())?;
    // The catalog's store: masters are matched on a reader and recorded on
    // the writer, one step at a time.
    let calibration_catalog = ctx.catalog().clone();
    let directory_tree = ctx
        .directory_tree()
        .map_err(|error| format!("Indexing calibration folders: {error}"))?;
    // The GPU setting when the search starts, for every frame it reads.
    let gpu = super::gpu::current().options();
    let mut all_results = Vec::new();
    let output_dir = artifact_dir(&prepared.stack_root, &prepared.public.search_id);
    std::fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;

    for group in &prepared.groups {
        let render_during_scan = group.sources.len() <= MAX_RESULTS_PER_GROUP;
        state
            .stack_previews()
            .update_artifact_search(&prepared.public.search_id, |job| {
                job.phase = if render_during_scan {
                    format!("Scanning and rendering {} source frames", group.label)
                } else {
                    format!("Scanning {} source frames", group.label)
                };
            });
        let paths = group
            .sources
            .iter()
            .map(|source| source.path.clone())
            .collect::<Vec<_>>();
        let plan = psf_stacking::calibration::resolve_or_build_master_plan(
            &calibration_catalog,
            &prepared.calibration_root,
            &paths,
            Some(&directory_tree),
            None,
            group.calibration_mode,
            &group.expected_sessions,
        )
        // `{:#}` keeps the anyhow cause chain; `to_string()` would report
        // only "building master <kind>" with no reason.
        .map_err(|error| format!("{error:#}"))?;
        if group.expected_sessions.is_empty() {
            // A stack recorded before per-session details: compare the
            // group-level identity exactly as it was recorded.
            if plan.applied.fingerprint != group.expected_calibration_fingerprint {
                return Err(format!(
                    "The calibration selected for {} changed; rebuild the stack before searching",
                    group.label
                ));
            }
            if !group.expected_masters_signature.is_empty()
                && plan.applied.masters_signature != group.expected_masters_signature
            {
                return Err(format!(
                    "The calibration masters for {} differ from the stack's (a master build failed or recovered since); rebuild the stack before searching",
                    group.label
                ));
            }
        } else {
            // Session-by-session: the searched sources may omit a whole
            // session (every frame rejected), but every session they DO
            // calibrate under must match what the stack recorded.
            for session in &plan.sessions {
                let expected = group
                    .expected_sessions
                    .iter()
                    .find(|detail| detail.fingerprint == session.applied.fingerprint);
                let Some(expected) = expected else {
                    return Err(format!(
                        "The calibration selected for {} changed; rebuild the stack before searching",
                        group.label
                    ));
                };
                if session.applied.masters_signature != expected.masters_signature {
                    return Err(format!(
                        "The calibration masters for {} differ from the stack's (a master build failed or recovered since); rebuild the stack before searching",
                        group.label
                    ));
                }
            }
        }
        let max_samples_per_frame =
            (MAX_TOTAL_ANALYSIS_SAMPLES / group.sources.len()).clamp(1, MAX_ANALYSIS_SAMPLES);
        let mut crops = Vec::with_capacity(group.sources.len());
        for (source_index, source) in group.sources.iter().enumerate() {
            if stop.requested() {
                return Err("Stopped.".into());
            }
            if source_fingerprint(&source.path) != source.fingerprint {
                return Err(format!(
                    "Image {} changed while the source-frame search was waiting; rebuild the stack before searching",
                    source.image_id
                ));
            }
            let masters = &plan.sessions[plan.assignments[source_index]].masters;
            let crop = extract_source_crop(source, masters, prepared, &gpu)?;
            let analysis = sampled_luminance(&crop, max_samples_per_frame);
            crops.push(LoadedCrop {
                source: source.clone(),
                analysis,
            });
            if render_during_scan {
                let original_path = artifact_crop_path(
                    &prepared.stack_root,
                    &prepared.public.search_id,
                    source.image_id,
                );
                super::stretch::render_image_preview_atomic(
                    &crop,
                    &super::stretch::default_linear_config(),
                    super::stretch::StackStretchSourceTransfer::Linear,
                    &original_path,
                )?;
            }
            state
                .stack_previews()
                .update_artifact_search(&prepared.public.search_id, |job| {
                    job.completed_work_units += if render_during_scan { 2 } else { 1 }
                });
        }
        state
            .stack_previews()
            .update_artifact_search(&prepared.public.search_id, |job| {
                job.phase = format!("Ranking {} source frames", group.label);
            });
        let mut ranked = score_group(
            &prepared.public.database_id,
            &prepared.public.search_id,
            crops,
        )?;
        if ranked.len() > MAX_RESULTS_PER_GROUP {
            state
                .stack_previews()
                .update_artifact_search(&prepared.public.search_id, |job| {
                    job.notes.push(format!(
                        "{} shows the {MAX_RESULTS_PER_GROUP} strongest source matches out of {} frames",
                        group.label,
                        ranked.len()
                    ));
                });
            ranked.truncate(MAX_RESULTS_PER_GROUP);
        }
        if !render_during_scan {
            state
                .stack_previews()
                .update_artifact_search(&prepared.public.search_id, |job| {
                    job.phase = format!("Rendering {} source crops", group.label);
                });
            for result in &ranked {
                let source = group
                    .sources
                    .iter()
                    .find(|source| source.image_id == result.image_id)
                    .ok_or_else(|| format!("Image {} left the source set", result.image_id))?;
                let source_index = group
                    .sources
                    .iter()
                    .position(|candidate| candidate.image_id == source.image_id)
                    .expect("ranked results come from group.sources");
                let masters = &plan.sessions[plan.assignments[source_index]].masters;
                let crop = extract_source_crop(source, masters, prepared, &gpu)?;
                let original_path = artifact_crop_path(
                    &prepared.stack_root,
                    &prepared.public.search_id,
                    source.image_id,
                );
                super::stretch::render_image_preview_atomic(
                    &crop,
                    &super::stretch::default_linear_config(),
                    super::stretch::StackStretchSourceTransfer::Linear,
                    &original_path,
                )?;
                state
                    .stack_previews()
                    .update_artifact_search(&prepared.public.search_id, |job| {
                        job.completed_work_units += 1
                    });
            }
        }
        all_results.extend(ranked);
    }
    all_results.sort_by(|left, right| {
        left.filter_name
            .cmp(&right.filter_name)
            .then_with(|| right.score.total_cmp(&left.score))
            .then_with(|| left.image_id.cmp(&right.image_id))
    });
    Ok(all_results)
}

fn extract_source_crop(
    source: &SearchSource,
    masters: &CalibrationMasters,
    prepared: &PreparedSearch,
    gpu: &seiza_stacking::GpuOptions,
) -> Result<seiza_stacking::LinearImage, String> {
    // Trimmed as the stack's lights were, so the masters fit.
    let mut frame = psf_stacking::calibration::overscan::open_calibration_frame(&source.path)
        .map_err(|error| error.to_string())?;
    masters
        .apply(&mut frame.image, frame.exposure_seconds, frame.bayer)
        .map_err(|error| error.to_string())?;
    let frame = frame
        .into_prepared_with_gpu(gpu)
        .map_err(|error| error.to_string())?;
    match source.output_transform {
        Some(output_transform) => source
            .mapping
            .extract_region_after_affine_with_gpu(
                &frame.image,
                prepared.reference_width,
                prepared.reference_height,
                prepared.public.region,
                output_transform,
                gpu,
            )
            .map_err(|error| error.to_string()),
        None => source
            .mapping
            .extract_region_with_gpu(
                &frame.image,
                prepared.public.region,
                seiza_stacking::Interpolation::Bilinear,
                gpu,
            )
            .map_err(|error| error.to_string()),
    }
}

fn sampled_luminance(image: &seiza_stacking::LinearImage, max_samples: usize) -> SampleGrid {
    let luminance = image.luminance();
    if luminance.len() <= max_samples {
        return SampleGrid {
            width: image.width,
            height: image.height,
            values: luminance,
        };
    }
    let aspect_ratio = image.width as f64 / image.height as f64;
    let columns =
        ((max_samples as f64 * aspect_ratio).sqrt().floor() as usize).clamp(1, image.width);
    let rows = (max_samples / columns).clamp(1, image.height);
    let mut sampled = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        let top = row * image.height / rows;
        let bottom = (row + 1) * image.height / rows;
        for column in 0..columns {
            let left = column * image.width / columns;
            let right = (column + 1) * image.width / columns;
            let mut sum = 0.0_f64;
            let mut finite = 0usize;
            for y in top..bottom {
                for value in &luminance[y * image.width + left..y * image.width + right] {
                    if value.is_finite() {
                        sum += f64::from(*value);
                        finite += 1;
                    }
                }
            }
            sampled.push(if finite == 0 {
                f32::NAN
            } else {
                (sum / finite as f64) as f32
            });
        }
    }
    SampleGrid {
        width: columns,
        height: rows,
        values: sampled,
    }
}

fn score_group(
    database_id: &DatabaseId,
    search_id: &str,
    mut crops: Vec<LoadedCrop>,
) -> Result<Vec<ArtifactSearchResult>, String> {
    if crops.len() < 3 {
        return Err("At least three source crops are required".into());
    }
    let sample_width = crops[0].analysis.width;
    let sample_height = crops[0].analysis.height;
    let samples = crops[0].analysis.values.len();
    if samples == 0
        || sample_width.saturating_mul(sample_height) != samples
        || crops.iter().any(|crop| {
            crop.analysis.width != sample_width
                || crop.analysis.height != sample_height
                || crop.analysis.values.len() != samples
        })
    {
        return Err("Source crops do not share a usable sample grid".into());
    }
    let mut baselines = vec![f32::NAN; samples];
    let mut values = Vec::with_capacity(crops.len());
    for (sample, baseline) in baselines.iter_mut().enumerate() {
        values.clear();
        values.extend(
            crops
                .iter()
                .map(|crop| crop.analysis.values[sample])
                .filter(|value| value.is_finite()),
        );
        if values.len() >= 2 {
            *baseline = median_in_place(&mut values);
        }
    }
    for crop in &mut crops {
        for (value, baseline) in crop.analysis.values.iter_mut().zip(&baselines) {
            *value = if value.is_finite() && baseline.is_finite() {
                *value - *baseline
            } else {
                f32::NAN
            };
        }
    }
    let mut finite_residuals = crops
        .iter()
        .flat_map(|crop| &crop.analysis.values)
        .copied()
        .filter(|value| value.is_finite())
        .collect::<Vec<_>>();
    if finite_residuals.len() < 16 {
        return Err("The selected region has too little common frame coverage".into());
    }
    let center = median_in_place(&mut finite_residuals);
    for value in &mut finite_residuals {
        *value = (*value - center).abs();
    }
    let sigma = (median_in_place(&mut finite_residuals) * 1.4826).max(f32::EPSILON);

    let mut output = Vec::with_capacity(crops.len());
    for crop in crops {
        let mut absolute_sigma = Vec::new();
        let mut sigma_values = Vec::with_capacity(samples);
        let mut bright = 0usize;
        let mut dark = 0usize;
        let mut finite = 0usize;
        for residual in crop.analysis.values.iter().copied() {
            let z = if residual.is_finite() {
                (residual - center) / sigma
            } else {
                f32::NAN
            };
            sigma_values.push(z);
            if !z.is_finite() {
                continue;
            }
            finite += 1;
            if z >= OUTLIER_SIGMA {
                bright += 1;
            } else if z <= -OUTLIER_SIGMA {
                dark += 1;
            }
            absolute_sigma.push(z.abs());
        }
        if finite == 0 {
            continue;
        }
        absolute_sigma.sort_unstable_by(f32::total_cmp);
        let peak_index =
            ((absolute_sigma.len() - 1) as f32 * ROBUST_PEAK_QUANTILE).round() as usize;
        let peak_sigma = absolute_sigma[peak_index];
        let bright_fraction = bright as f32 / finite as f32;
        let dark_fraction = dark as f32 / finite as f32;
        let outlier_fraction = bright_fraction + dark_fraction;
        let score = peak_sigma + outlier_fraction * 50.0;
        let direction = if bright_fraction > dark_fraction * 1.5 {
            "bright"
        } else if dark_fraction > bright_fraction * 1.5 {
            "dark"
        } else {
            "mixed"
        };
        let morphology =
            classify_morphology(&sigma_values, sample_width, sample_height, bright, dark);
        output.push(ArtifactSearchResult {
            image_id: crop.source.image_id,
            filter_name: crop.source.filter_name,
            acquired_unix_seconds: crop.source.acquired_unix_seconds,
            grading_status: crop.source.grading_status,
            score,
            peak_sigma,
            bright_fraction,
            dark_fraction,
            coverage_fraction: finite as f32 / samples as f32,
            evidence: "low".into(),
            direction: direction.into(),
            morphology,
            crop_url: format!(
                "/api/db/{database_id}/stack-previews/artifact-searches/{search_id}/crops/{}",
                crop.source.image_id
            ),
        });
    }
    for index in 0..output.len() {
        let mut peers = output
            .iter()
            .enumerate()
            .filter(|(peer_index, _)| *peer_index != index)
            .map(|(_, result)| result.score)
            .collect::<Vec<_>>();
        let peer_score = median_in_place(&mut peers);
        let excess = output[index].score - peer_score;
        let outlier_fraction = output[index].bright_fraction + output[index].dark_fraction;
        let outlier_samples = (outlier_fraction * samples as f32).round() as usize;
        output[index].evidence = if output[index].peak_sigma >= 8.0
            && outlier_fraction >= 0.002
            && outlier_samples >= MIN_OUTLIER_SAMPLES
            && excess >= (peer_score * 0.5).max(2.0)
        {
            "strong".into()
        } else if output[index].peak_sigma >= 5.0
            && outlier_fraction >= 0.0005
            && outlier_samples >= MIN_OUTLIER_SAMPLES
            && excess >= (peer_score * 0.25).max(1.0)
        {
            "possible".into()
        } else {
            "low".into()
        };
        if output[index].evidence == "low" {
            output[index].morphology = ArtifactMorphology::Unclassified;
        }
    }
    output.sort_by(|left, right| right.score.total_cmp(&left.score));
    Ok(output)
}

fn classify_morphology(
    sigma_values: &[f32],
    width: usize,
    height: usize,
    bright_pixels: usize,
    dark_pixels: usize,
) -> ArtifactMorphology {
    let bright = largest_threshold_component(sigma_values, width, height, true);
    let dark = largest_threshold_component(sigma_values, width, height, false);

    if bright
        .as_ref()
        .is_some_and(|component| is_ring(component, width))
        || dark
            .as_ref()
            .is_some_and(|component| is_ring(component, width))
    {
        return ArtifactMorphology::Ring;
    }

    if let Some(component) = dark.as_ref()
        && component.pixels.len() >= (sigma_values.len() / 200).max(12)
        && component.width().min(component.height()) >= 5
        && component.elongation <= 2.5
        && component.fill_fraction() >= 0.35
        && component.pixels.len() * 2 >= dark_pixels
    {
        return ArtifactMorphology::BroadDark;
    }

    let dominant = match (bright.as_ref(), dark.as_ref()) {
        (Some(bright), Some(dark)) => {
            if bright.pixels.len() >= dark.pixels.len() {
                Some(bright)
            } else {
                Some(dark)
            }
        }
        (Some(bright), None) => Some(bright),
        (None, Some(dark)) => Some(dark),
        (None, None) => None,
    };
    let Some(component) = dominant else {
        return ArtifactMorphology::Unclassified;
    };
    if component.pixels.len() >= 6
        && component.width().max(component.height()) >= 6
        && component.elongation >= 4.0
    {
        return ArtifactMorphology::Linear;
    }
    let active_pixels = bright_pixels + dark_pixels;
    if component.pixels.len() <= (sigma_values.len() / 500).max(12)
        && component.width().max(component.height()) <= 8
        && component.pixels.len() * 2 >= active_pixels
    {
        return ArtifactMorphology::Compact;
    }
    ArtifactMorphology::Diffuse
}

fn largest_threshold_component(
    sigma_values: &[f32],
    width: usize,
    height: usize,
    bright: bool,
) -> Option<BinaryComponent> {
    let mask = sigma_values
        .iter()
        .map(|value| {
            u8::from(if bright {
                *value >= OUTLIER_SIGMA
            } else {
                *value <= -OUTLIER_SIGMA
            })
        })
        .collect::<Vec<_>>();
    largest_connected_component(&mask, width, height, Connectivity::Eight)
}

fn is_ring(component: &BinaryComponent, image_width: usize) -> bool {
    if component.pixels.len() < 12
        || component.width().min(component.height()) < 5
        || component.elongation > 1.8
        || component.fill_fraction() > 0.68
    {
        return false;
    }
    let center_x = (component.min_x + component.max_x) as f32 * 0.5;
    let center_y = (component.min_y + component.max_y) as f32 * 0.5;
    let radius_x = (component.width() as f32 * 0.5).max(1.0);
    let radius_y = (component.height() as f32 * 0.5).max(1.0);
    let mut inner = 0usize;
    let mut annulus = 0usize;
    for &index in &component.pixels {
        let x = index % image_width;
        let y = index / image_width;
        let dx = (x as f32 - center_x) / radius_x;
        let dy = (y as f32 - center_y) / radius_y;
        let radius = (dx * dx + dy * dy).sqrt();
        if radius <= 0.35 {
            inner += 1;
        }
        if (0.45..=1.15).contains(&radius) {
            annulus += 1;
        }
    }
    inner as f32 / component.pixels.len() as f32 <= 0.05
        && annulus as f32 / component.pixels.len() as f32 >= 0.70
}

fn median_in_place(values: &mut [f32]) -> f32 {
    values.sort_unstable_by(f32::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) * 0.5
    } else {
        values[middle]
    }
}

fn validate_region(region: ReferenceRegion) -> Result<(), AppError> {
    if region.width < MIN_REGION_EDGE || region.height < MIN_REGION_EDGE {
        return Err(AppError::BadRequest(format!(
            "Artifact search regions must be at least {MIN_REGION_EDGE} × {MIN_REGION_EDGE} pixels"
        )));
    }
    if region.width > MAX_REGION_EDGE || region.height > MAX_REGION_EDGE {
        return Err(AppError::BadRequest(format!(
            "Artifact search regions are limited to {MAX_REGION_EDGE} × {MAX_REGION_EDGE} pixels"
        )));
    }
    Ok(())
}

fn validate_region_bounds(
    region: ReferenceRegion,
    width: usize,
    height: usize,
) -> Result<(), AppError> {
    let right = region
        .x
        .checked_add(region.width)
        .ok_or_else(|| AppError::BadRequest("Artifact search region overflows".into()))?;
    let bottom = region
        .y
        .checked_add(region.height)
        .ok_or_else(|| AppError::BadRequest("Artifact search region overflows".into()))?;
    if right > width || bottom > height {
        return Err(AppError::BadRequest(
            "Artifact search region lies outside the stack".into(),
        ));
    }
    Ok(())
}

fn validate_search_id(search_id: &str) -> Result<(), AppError> {
    if search_id.len() == 64 && search_id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(AppError::BadRequest("Invalid artifact search ID".into()))
    }
}

fn hash_region(hasher: &mut Sha256, region: ReferenceRegion) {
    hasher.update(region.x.to_le_bytes());
    hasher.update(region.y.to_le_bytes());
    hasher.update(region.width.to_le_bytes());
    hasher.update(region.height.to_le_bytes());
}

fn hex_digest(digest: impl AsRef<[u8]>) -> String {
    let bytes = digest.as_ref();
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut output, "{byte:02x}").expect("writing to a String cannot fail");
    }
    output
}

fn artifact_dir(stack_root: &FsPath, search_id: &str) -> PathBuf {
    psf_stacking::hosted::stack_folder(
        stack_root,
        psf_stacking::hosted::stack_kind::ARTIFACT_SEARCHES,
    )
    .join(search_id)
}

/// Artifact searches whose stack is still kept. A search whose manifest
/// cannot be read is kept: it may still be writing.
pub(super) fn kept_searches(
    stack_root: &FsPath,
    mono_job_ids: &std::collections::HashSet<String>,
    color_job_ids: &std::collections::HashSet<String>,
) -> std::collections::HashSet<String> {
    let folder = psf_stacking::hosted::stack_folder(
        stack_root,
        psf_stacking::hosted::stack_kind::ARTIFACT_SEARCHES,
    );
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Default::default();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|search_id| {
            std::fs::read(artifact_manifest_path(stack_root, search_id))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<ArtifactSearchJob>(&bytes).ok())
                .is_none_or(|job| {
                    mono_job_ids.contains(&job.source_job_id)
                        || color_job_ids.contains(&job.source_job_id)
                })
        })
        .collect()
}

fn artifact_manifest_path(stack_root: &FsPath, search_id: &str) -> PathBuf {
    artifact_dir(stack_root, search_id).join("manifest.json")
}

fn artifact_crop_path(stack_root: &FsPath, search_id: &str, image_id: ImageId) -> PathBuf {
    artifact_dir(stack_root, search_id).join(format!("image-{image_id}.png"))
}

fn load_artifact_job<S: StackHost>(
    state: &Arc<S>,
    ctx: &RouteCatalog,
    search_id: &str,
) -> Result<ArtifactSearchJob, AppError> {
    if let Some(job) = state.stack_previews().get_artifact_search(search_id) {
        return Ok(job);
    }
    let bytes = std::fs::read(artifact_manifest_path(
        ctx.catalog().stack_root.as_path(),
        search_id,
    ))
    .map_err(|_| AppError::NotFound)?;
    let job = serde_json::from_slice::<ArtifactSearchJob>(&bytes).map_err(|error| {
        AppError::InternalError(format!("Invalid artifact search manifest: {error}"))
    })?;
    let _ = state.stack_previews().insert_artifact_search(job.clone());
    Ok(job)
}

fn persist_artifact_job(stack_root: &FsPath, job: &ArtifactSearchJob) -> Result<(), String> {
    let path = artifact_manifest_path(stack_root, &job.search_id);
    let parent = path
        .parent()
        .ok_or_else(|| "Artifact manifest path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(job).map_err(|error| error.to_string())?;
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, path).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_host::TestHost;
    use psf_stacking::ids::StackTarget;
    use psf_stacking::stacking::StackFrameDecision;
    use seiza_stacking::LinearImage;

    fn queued_search(state: &TestHost, search_id: &str) -> PreparedSearch {
        let ctx = state.all_databases().remove(0);
        let public = ArtifactSearchJob {
            schema_version: 1,
            search_id: search_id.into(),
            database_id: ctx.id.clone(),
            source_job_id: "job".into(),
            source_kind: "mono".into(),
            group_index: Some(0),
            artifact_revision: "revision".into(),
            region: ReferenceRegion {
                x: 0,
                y: 0,
                width: 8,
                height: 8,
            },
            state: ArtifactSearchState::Queued,
            phase: String::new(),
            total_work_units: 1,
            completed_work_units: 0,
            created_unix_seconds: 0,
            notes: Vec::new(),
            results: Vec::new(),
            error: None,
        };
        assert!(state
            .stack_previews()
            .insert_artifact_search(public.clone()));
        PreparedSearch {
            public,
            groups: Vec::new(),
            reference_width: 8,
            reference_height: 8,
            stack_root: ctx.stack_root.clone(),
            calibration_root: ctx.calibration_root.clone(),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_search_waits_in_the_stack_line_and_stop_settles_it() {
        let state = Arc::new(TestHost::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        // The worker is busy: the search waits in line, listed with its
        // place.
        let busy = state.stack_previews().line.reserve_main().await;
        let prepared = queued_search(&state, "s1");
        enqueue_search(Arc::clone(&state), prepared);
        let under_way = state.stack_previews().artifact_searches_under_way();
        assert_eq!(under_way.len(), 1);
        assert_eq!(under_way[0].1, Some(0), "first in line");

        assert!(state.stack_previews().request_cancel("s1"));
        drop(busy);
        let started = std::time::Instant::now();
        loop {
            let job = state.stack_previews().get_artifact_search("s1").unwrap();
            if job.state != ArtifactSearchState::Queued {
                assert_eq!(job.state, ArtifactSearchState::Failed);
                assert_eq!(job.error.as_deref(), Some("Stopped."));
                break;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "{job:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(state
            .stack_previews()
            .artifact_searches_under_way()
            .is_empty());
    }

    fn crop(image_id: ImageId, values: Vec<f32>) -> LoadedCrop {
        crop_grid(image_id, 1, values.len(), values)
    }

    fn crop_grid(image_id: ImageId, width: usize, height: usize, values: Vec<f32>) -> LoadedCrop {
        assert_eq!(values.len(), width * height);
        LoadedCrop {
            source: SearchSource {
                image_id,
                filter_name: "Ha".into(),
                acquired_unix_seconds: Some(i64::from(image_id)),
                grading_status: 0,
                path: PathBuf::from(format!("{image_id}.fits")),
                mapping: RegisteredFrameMapping::identity(
                    &LinearImage::new(width, height, 1, values.clone()).unwrap(),
                ),
                output_transform: None,
                fingerprint: format!("{image_id}"),
            },
            analysis: SampleGrid {
                width,
                height,
                values,
            },
        }
    }

    #[test]
    fn artifact_preparation_releases_the_database_lock_before_resolving_sources() {
        let temp = tempfile::tempdir().unwrap();
        let database_path = temp.path().join("scheduler.sqlite");
        let connection = psf_stacking::ts_schema::create_fresh_db(&database_path).unwrap();
        connection
            .execute_batch(
                "INSERT INTO project (Id, profileId, name) VALUES (1, 'default', 'Project');
                 INSERT INTO target (Id, name, active, epochcode, projectId)
                    VALUES (1, 'Target', 1, 0, 1);",
            )
            .unwrap();

        let image_root = temp.path().join("images");
        std::fs::create_dir_all(&image_root).unwrap();
        let mut frames = Vec::new();
        for image_id in 1..=3 {
            let filename = format!("frame-{image_id}.fits");
            let path = image_root.join(&filename);
            std::fs::write(&path, b"FITS placeholder").unwrap();
            let metadata = serde_json::json!({ "FileName": filename }).to_string();
            connection
                .execute(
                    "INSERT INTO acquiredimage
                        (Id, projectId, targetId, filtername, gradingStatus, metadata, profileId)
                     VALUES (?1, 1, 1, 'Ha', 0, ?2, 'default')",
                    rusqlite::params![image_id, metadata],
                )
                .unwrap();
            let mapping = RegisteredFrameMapping::identity(
                &LinearImage::new(16, 16, 1, vec![0.0; 16 * 16]).unwrap(),
            );
            frames.push(StackFrameDecision {
                comet: None,
                image_id,
                disposition: if image_id == 1 {
                    "reference".into()
                } else {
                    "accepted".into()
                },
                reason: None,
                quality_score: None,
                matched_stars: None,
                registration_rms_pixels: None,
                registration_drift_pixels: None,
                registered_mapping: Some(mapping),
                normalization_mean_gain: None,
                normalization_mean_offset: None,
                source_fingerprint: Some(source_fingerprint(&path)),
                overlap_fraction: None,
                integrated_fraction: None,
                noise_sigma: None,
                integration_weight: None,
            });
        }
        drop(connection);

        let ctx = Arc::new(
            crate::test_host::TestCatalog::new(
                "test".into(),
                "Test".into(),
                database_path.to_string_lossy().into_owned(),
                vec![image_root.to_string_lossy().into_owned()],
                temp.path().join("cache").to_string_lossy().into_owned(),
            )
            .unwrap(),
        );
        let job_id = "a".repeat(64);
        let preview_path = super::super::original_preview_path(&ctx.stack_root, &job_id, 0);
        std::fs::create_dir_all(preview_path.parent().unwrap()).unwrap();
        image::GrayImage::new(16, 16).save(preview_path).unwrap();
        let group = StackGroupStatus {
            fusion: None,
            comet: None,
            exposure_group: None,
            index: 0,
            target_id: StackTarget(1),
            target_name: "Target".into(),
            filter_name: "Ha".into(),
            state: StackGroupState::Ready,
            phase: "ready".into(),
            total_candidates: 3,
            eligible_frames: 3,
            quality_excluded: 0,
            missing_files: 0,
            calibration_excluded: 0,
            processed_frames: 3,
            accepted_frames: 3,
            rejected_frames: 0,
            reused_frames: 0,
            resume_note: None,
            output_channels: 1,
            sky_orientation: None,
            reference_image_id: Some(ImageId(1)),
            color_calibration: None,
            color_calibration_basis: None,
            color_calibration_outdated: None,
            preview_stretch_version: None,
            preview_revision: None,
            live_preview: None,
            preview_render_failed: None,
            total_exposure_seconds: 3.0,
            preview_url: None,
            fits_url: None,
            snr: None,
            snr_url: None,
            final_pass: None,
            calibration_progress: None,
            error: None,
            calibration: Default::default(),
            input_images: Vec::new(),
            frames,
        };
        let request = ArtifactSearchRequest {
            artifact_revision: "revision".into(),
            region: ReferenceRegion {
                x: 0,
                y: 0,
                width: 8,
                height: 8,
            },
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = prepare_search(
                &ctx.stack_catalog(),
                &job_id,
                "mono",
                Some(0),
                &request,
                vec![(group, None, None)],
            )
            .map(|prepared| prepared.groups[0].sources.len())
            .map_err(|error| format!("{error:?}"));
            let _ = sender.send(result);
        });

        let source_count = receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("artifact preparation deadlocked while resolving a source")
            .unwrap();
        worker.join().unwrap();
        assert_eq!(source_count, 3);
    }

    #[test]
    fn artifact_score_ranks_one_bright_patch_first() {
        let normal = vec![0.0; 100];
        let mut artifact = normal.clone();
        artifact[40..50].fill(10.0);
        let results = score_group(
            &DatabaseId::from("db"),
            &"a".repeat(64),
            vec![
                crop(ImageId(1), normal.clone()),
                crop(ImageId(2), normal),
                crop(ImageId(3), artifact),
            ],
        )
        .unwrap();

        assert_eq!(results[0].image_id, ImageId(3));
        assert_eq!(results[0].direction, "bright");
        assert_eq!(results[0].evidence, "strong");
    }

    #[test]
    fn artifact_score_is_honest_when_frames_agree() {
        let values = (0..100).map(|value| value as f32).collect::<Vec<_>>();
        let results = score_group(
            &DatabaseId::from("db"),
            &"a".repeat(64),
            vec![
                crop(ImageId(1), values.clone()),
                crop(ImageId(2), values.clone()),
                crop(ImageId(3), values),
            ],
        )
        .unwrap();

        assert!(results.iter().all(|result| result.evidence == "low"));
        assert!(results.iter().all(|result| result.score == 0.0));
        assert!(results
            .iter()
            .all(|result| result.morphology == ArtifactMorphology::Unclassified));
    }

    #[test]
    fn artifact_score_recognizes_a_broad_dark_shadow() {
        let width = 64;
        let height = 64;
        let normal = vec![0.0; width * height];
        let mut artifact = normal.clone();
        for y in 0..height {
            for x in 0..width {
                let dx = x as isize - 32;
                let dy = y as isize - 32;
                if dx * dx + dy * dy <= 10 * 10 {
                    artifact[y * width + x] = -10.0;
                }
            }
        }
        let results = score_group(
            &DatabaseId::from("db"),
            &"a".repeat(64),
            vec![
                crop_grid(ImageId(1), width, height, normal.clone()),
                crop_grid(ImageId(2), width, height, normal),
                crop_grid(ImageId(3), width, height, artifact),
            ],
        )
        .unwrap();

        assert_eq!(results[0].image_id, ImageId(3));
        assert_eq!(results[0].direction, "dark");
        assert_eq!(results[0].morphology, ArtifactMorphology::BroadDark);
    }

    #[test]
    fn morphology_recognizes_a_soft_dust_shadow() {
        let width = 64;
        let height = 64;
        let mut sigma_values = vec![0.0; width * height];
        let mut dark_pixels = 0;
        for y in 0..height {
            for x in 0..width {
                let dx = x as f32 - 32.0;
                let dy = y as f32 - 32.0;
                let z = -12.0 * (-(dx * dx + dy * dy) / (2.0 * 8.0_f32.powi(2))).exp();
                sigma_values[y * width + x] = z;
                if z <= -OUTLIER_SIGMA {
                    dark_pixels += 1;
                }
            }
        }

        assert_eq!(
            classify_morphology(&sigma_values, width, height, 0, dark_pixels),
            ArtifactMorphology::BroadDark
        );
    }

    #[test]
    fn artifact_score_recognizes_a_defocused_ring_shape() {
        let width = 64;
        let height = 64;
        let normal = vec![0.0; width * height];
        let mut artifact = normal.clone();
        for y in 0..height {
            for x in 0..width {
                let dx = x as isize - 32;
                let dy = y as isize - 32;
                let radius_squared = dx * dx + dy * dy;
                if (8 * 8..=12 * 12).contains(&radius_squared) {
                    artifact[y * width + x] = 10.0;
                }
            }
        }
        let results = score_group(
            &DatabaseId::from("db"),
            &"a".repeat(64),
            vec![
                crop_grid(ImageId(1), width, height, normal.clone()),
                crop_grid(ImageId(2), width, height, normal),
                crop_grid(ImageId(3), width, height, artifact),
            ],
        )
        .unwrap();

        assert_eq!(results[0].image_id, ImageId(3));
        assert_eq!(results[0].morphology, ArtifactMorphology::Ring);
    }

    #[test]
    fn artifact_score_recognizes_a_diagonal_trail() {
        let width = 64;
        let height = 64;
        let normal = vec![0.0; width * height];
        let mut artifact = normal.clone();
        for position in 12..52 {
            artifact[position * width + position] = 10.0;
        }
        let results = score_group(
            &DatabaseId::from("db"),
            &"a".repeat(64),
            vec![
                crop_grid(ImageId(1), width, height, normal.clone()),
                crop_grid(ImageId(2), width, height, normal),
                crop_grid(ImageId(3), width, height, artifact),
            ],
        )
        .unwrap();

        assert_eq!(results[0].image_id, ImageId(3));
        assert_eq!(results[0].morphology, ArtifactMorphology::Linear);
    }

    #[test]
    fn artifact_score_recognizes_a_compact_spot() {
        let width = 64;
        let height = 64;
        let normal = vec![0.0; width * height];
        let mut artifact = normal.clone();
        for y in 31..=32 {
            for x in 31..=32 {
                artifact[y * width + x] = 10.0;
            }
        }
        let results = score_group(
            &DatabaseId::from("db"),
            &"a".repeat(64),
            vec![
                crop_grid(ImageId(1), width, height, normal.clone()),
                crop_grid(ImageId(2), width, height, normal),
                crop_grid(ImageId(3), width, height, artifact),
            ],
        )
        .unwrap();

        assert_eq!(results[0].image_id, ImageId(3));
        assert_eq!(results[0].morphology, ArtifactMorphology::Compact);
    }

    #[test]
    fn artifact_score_does_not_promote_one_hot_sample() {
        let width = 8;
        let height = 8;
        let normal = vec![0.0; width * height];
        let mut artifact = normal.clone();
        artifact[4 * width + 4] = 10.0;
        let results = score_group(
            &DatabaseId::from("db"),
            &"a".repeat(64),
            vec![
                crop_grid(ImageId(1), width, height, normal.clone()),
                crop_grid(ImageId(2), width, height, normal),
                crop_grid(ImageId(3), width, height, artifact),
            ],
        )
        .unwrap();

        assert_eq!(results[0].evidence, "low");
        assert_eq!(results[0].morphology, ArtifactMorphology::Unclassified);
    }

    #[test]
    fn equally_distinct_crops_are_ranked_without_claiming_a_suspect() {
        let mut first = vec![0.0; 300];
        let mut second = first.clone();
        let mut third = first.clone();
        first[0..3].fill(10.0);
        second[100..103].fill(10.0);
        third[200..203].fill(10.0);

        let results = score_group(
            &DatabaseId::from("db"),
            &"a".repeat(64),
            vec![
                crop(ImageId(1), first),
                crop(ImageId(2), second),
                crop(ImageId(3), third),
            ],
        )
        .unwrap();

        assert!(results.iter().all(|result| result.evidence == "low"));
    }

    #[test]
    fn sampled_luminance_caps_analysis_work() {
        let image = LinearImage::new(512, 512, 1, vec![1.0; 512 * 512]).unwrap();
        assert!(
            sampled_luminance(&image, MAX_ANALYSIS_SAMPLES).values.len() <= MAX_ANALYSIS_SAMPLES
        );
    }

    #[test]
    fn sampled_luminance_does_not_skip_thin_vertical_features() {
        let mut values = vec![0.0; 512 * 512];
        for y in 0..512 {
            values[y * 512 + 2] = 100.0;
        }
        let image = LinearImage::new(512, 512, 1, values).unwrap();
        let sampled = sampled_luminance(&image, MAX_ANALYSIS_SAMPLES);

        assert!(sampled.values.iter().any(|value| *value > 0.0));
    }
}
