//! `/api/db/{db}/studio-documents/{id}/render` and `/export`: a PSF Studio
//! picture rendered on the server.
//!
//! - `GET …/{id}/render?revision=&draft=&size=&place=&priority=`: the
//!   picture as an sRGB PNG. 200 with the image when the cache has it;
//!   otherwise the request is queued and the answer is 202 in the shape
//!   every preview answers while it is generated.
//! - `GET …/{id}/render/status` with the same query: where the request
//!   stands, and what the rendered picture is without. It queues nothing.
//! - `POST …/render/generation-status` `{ requests: [{ document_id,
//!   revision?, draft?, place?, size? }] }`: where several pictures' renders
//!   stand, in the order asked. It queues nothing, and is a read.
//! - `POST …/{id}/render` `{ document, size?, place? }`: renders a draft,
//!   a document that is not saved. The answer names the draft by its hash,
//!   which the two routes above take as `draft`.
//! - `POST …/{id}/export` `{ format, save_to_project?, revision?, draft?,
//!   place? }`: writes the picture as a file, and keeps it in the project
//!   when asked. `GET …/{id}/export` with the same fields as a query
//!   answers where it stands, and `GET …/{id}/export/file` the file.
//!
//! A reader may read, the batch status route included; a draft render and
//! an export are writes, which the auth middleware allows an editor and an
//! editor's Studio token. No
//! handler renders: each queues a job and answers.

use crate::server::stack_preview::catalog::StackCatalog;
use crate::server::stack_preview::host::StackHost;
use std::sync::Arc;

use axum::{
    extract::{Extension, Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};

use super::picture::{Draft, ExportFormat, Output, PreviewSize, Wanted};
use super::{Asked, RenderStatus, Request, StatusQuery};
use crate::server::stack_preview::catalog::RouteCatalog;
use psf_guard_api::access::RequestAccess;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::preview_generation::GenerationState;
use psf_stacking::concurrency::Priority;
use psf_studio_core::studio::{Document, Place};

/// Who a request is from, for a row of work it started: "this computer"
/// on a server without accounts, as a saved revision records it.
fn asked_by(access: Option<Extension<RequestAccess>>) -> String {
    access
        .and_then(|Extension(access)| access.username)
        .unwrap_or_else(|| "this computer".to_string())
}

/// The priority a page may claim for a read: work a page shows, unless it
/// says a person asked. Only an account that may write Studio documents
/// is given a person's priority: see [`priority_of`].
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AskedPriority {
    #[default]
    Viewed,
    Interactive,
}

/// The priority of a read. A person's work holds the interactive guard,
/// which every background job waits for, so only a request that may write
/// Studio documents is given it: an editor's, an editor's Studio token's,
/// or any request on a server without accounts. A reader's request is work
/// a page shows, whatever it asks for.
fn priority_of(asked: Option<AskedPriority>, access: Option<&RequestAccess>) -> Priority {
    let may_write = access.is_none_or(|access| access.studio_writes);
    match asked.unwrap_or_default() {
        AskedPriority::Interactive if may_write => Priority::Interactive,
        _ => Priority::Viewed,
    }
}

/// Whether the request may read a failure in full, with the server's
/// paths: see [`RequestAccess::manages`].
fn manages<S: StackHost>(access: &Option<Extension<RequestAccess>>, state: &S) -> bool {
    RequestAccess::manages(
        access.as_ref().map(|Extension(access)| access),
        state.database_management_allowed(),
    )
}

#[derive(Debug, Default, Deserialize)]
pub struct RenderQuery {
    /// The revision to render: the newest when neither this nor `draft`
    /// is given.
    #[serde(default)]
    pub revision: Option<u32>,
    /// A draft posted before, by its hash.
    #[serde(default)]
    pub draft: Option<String>,
    #[serde(default)]
    pub size: Option<PreviewSize>,
    /// What to render: `final` when left out, another place's word, such
    /// as `combined`, or a place as JSON, such as `{"finish":"<step id>"}`.
    #[serde(default)]
    pub place: Option<String>,
    /// Any other field is read past, as the `v` a page adds to load the
    /// image again.
    #[serde(default)]
    pub priority: Option<AskedPriority>,
}

/// Reads a place from a query or a body: a word, or JSON.
pub(crate) fn parse_place(text: Option<&str>) -> Result<Place, AppError> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(Place::Final);
    };
    serde_json::from_str::<Place>(text)
        .or_else(|_| serde_json::from_value(serde_json::Value::String(text.to_string())))
        .map_err(|_| {
            AppError::BadRequest(format!(
                "{text:?} is not a place of a picture. Give `final`, `combined`, or a place as \
                 JSON, such as {{\"finish\":\"<step id>\"}}."
            ))
        })
}

/// Which document a request names. A draft the server no longer has is
/// not found, and the page posts it again.
fn wanted<S: StackHost>(
    state: &S,
    database_id: &str,
    document_id: &str,
    revision: Option<u32>,
    draft: Option<&str>,
) -> Result<Wanted, AppError> {
    match (revision, draft) {
        (Some(_), Some(_)) => Err(AppError::BadRequest(
            "Give a revision or a draft, not both.".into(),
        )),
        (Some(revision), None) => Ok(Wanted::Revision(revision)),
        (None, None) => Ok(Wanted::Newest),
        (None, Some(sha)) => {
            if !psf_guard_studio_pictures::studio_documents::valid_sha256(sha) {
                return Err(AppError::BadRequest(format!(
                    "{sha:?} is not a draft's hash"
                )));
            }
            state
                .stack_previews()
                .studio_renders
                .draft(database_id, document_id, sha)
                .map(Wanted::Draft)
                .ok_or_else(|| AppError::NotFoundMessage(super::DRAFT_GONE.into()))
        }
    }
}

/// Runs the look at a picture's record, document and stack list on the
/// blocking pool: it reads files, and renders nothing.
async fn off_the_runtime<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::InternalError(format!("Studio render task failed: {error}")))?
}

/// The answer while a picture is prepared or rendered: 202, as every
/// preview answers while it is generated, with the draft's hash when the
/// request posted one.
fn generating(draft: Option<String>) -> Response {
    (
        StatusCode::ACCEPTED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(ApiResponse::success(Queued {
            state: GenerationState::Generating,
            draft,
        })),
    )
        .into_response()
}

#[derive(Debug, Serialize)]
struct Queued {
    state: GenerationState,
    #[serde(skip_serializing_if = "Option::is_none")]
    draft: Option<String>,
}

/// A rendered file, served from the cache.
async fn serve(
    path: &std::path::Path,
    content_type: &str,
    key: &str,
    download: Option<String>,
) -> Result<Response, AppError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let length = file
        .metadata()
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))?
        .len();
    // The storage budget culls the least recently served first.
    psf_guard_core::cache::note_served_soon(path);
    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, length)
        // The same address gives another picture once the document or its
        // stacks change, so a browser asks each time.
        .header(header::CACHE_CONTROL, "private, no-cache")
        .header(header::ETAG, format!("\"{key}\""));
    if let Some(name) = download {
        // Only letters a header takes: the picture's name is a person's.
        let name: String = name
            .chars()
            .map(|letter| {
                if letter.is_ascii_alphanumeric() || " ._-".contains(letter) {
                    letter
                } else {
                    '_'
                }
            })
            .collect();
        response = response.header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        );
    }
    response
        .body(psf_guard_core::file_body::file_body(file))
        .map_err(|error| AppError::InternalError(error.to_string()))
}

/// `GET /studio-documents/{id}/render`
pub async fn render_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    access: Option<Extension<RequestAccess>>,
    Path((_db, id)): Path<(String, String)>,
    Query(query): Query<RenderQuery>,
) -> Result<Response, AppError> {
    let place = parse_place(query.place.as_deref())?;
    let wanted = wanted(
        state.as_ref(),
        ctx.catalog().id.as_str(),
        &id,
        query.revision,
        query.draft.as_deref(),
    )?;
    let request = Request {
        document_id: id,
        wanted,
        output: Output::Preview(query.size.unwrap_or_default()),
        save_to_project: false,
        place,
        priority: priority_of(
            query.priority,
            access.as_ref().map(|Extension(access)| access),
        ),
        by: asked_by(access),
    };
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let asked = off_the_runtime(move || {
        job_state
            .stack_previews()
            .studio_renders
            .ask(&job_state, &job_ctx, request)
    })
    .await?;
    match asked {
        Asked::Ready(artifact) => serve(&artifact.path, "image/png", &artifact.key, None).await,
        Asked::Generating => Ok(generating(None)),
    }
}

/// `GET /studio-documents/{id}/render/status`
pub async fn render_status_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    access: Option<Extension<RequestAccess>>,
    Path((_db, id)): Path<(String, String)>,
    Query(query): Query<RenderQuery>,
) -> Result<Json<ApiResponse<RenderStatus>>, AppError> {
    let manages = manages(&access, state.as_ref());
    let place = parse_place(query.place.as_deref())?;
    let wanted = wanted(
        state.as_ref(),
        ctx.catalog().id.as_str(),
        &id,
        query.revision,
        query.draft.as_deref(),
    )?;
    let output = Output::Preview(query.size.unwrap_or_default());
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let status = off_the_runtime(move || {
        job_state.stack_previews().studio_renders.status(
            &job_state,
            &job_ctx,
            StatusQuery {
                document_id: &id,
                wanted: &wanted,
                output,
                place: &place,
                save_to_project: false,
            },
            manages,
        )
    })
    .await?;
    Ok(Json(ApiResponse::success(status)))
}

/// The most pictures one call of the batch status route asks of.
pub(crate) const MAX_STATUS_REQUESTS: usize = 200;

/// The body of `POST /studio-documents/render/generation-status`.
#[derive(Debug, Deserialize)]
pub struct StatusBatch {
    pub requests: Vec<StatusItem>,
}

/// One picture's render in a batch: the fields the status route takes as
/// its query, with the document's id.
#[derive(Debug, Deserialize)]
pub struct StatusItem {
    pub document_id: String,
    #[serde(default)]
    pub revision: Option<u32>,
    #[serde(default)]
    pub draft: Option<String>,
    #[serde(default)]
    pub place: Option<String>,
    #[serde(default)]
    pub size: Option<PreviewSize>,
}

/// What a batch item's request names that the server does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// A draft the server no longer keeps: the page posts it again.
    Draft,
    /// No document has this id in the database.
    Document,
}

/// Where one picture of a batch stands.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "StudioRenderBatchStatus")]
pub struct BatchStatus {
    pub state: GenerationState,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stage: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub percent: Option<u32>,
    /// The HTTP status the status route answers this request with, when it
    /// refuses it: 404 for a draft or a document that is not there, 409
    /// for a picture whose stacks the server lacks.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub refused: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub missing: Option<Missing>,
}

#[derive(Debug, Serialize)]
pub struct BatchStatuses {
    pub statuses: Vec<BatchStatus>,
}

/// The HTTP status an error is answered with.
fn code_of(error: &AppError) -> u16 {
    let code = match error {
        AppError::NotFound | AppError::NotFoundMessage(_) => StatusCode::NOT_FOUND,
        AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
        AppError::Conflict(_) => StatusCode::CONFLICT,
        AppError::Forbidden(_) => StatusCode::FORBIDDEN,
        AppError::Gone(_) => StatusCode::GONE,
        AppError::Busy(_) => StatusCode::SERVICE_UNAVAILABLE,
        AppError::NotImplemented => StatusCode::NOT_IMPLEMENTED,
        AppError::DatabaseError(_) | AppError::InternalError(_) => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    code.as_u16()
}

/// Where one picture of a batch stands, as the status route answers for
/// the same fields. A refusal is the item's answer, not the batch's.
fn batch_status<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<dyn StackCatalog>,
    item: &StatusItem,
    manages: bool,
) -> BatchStatus {
    let refused = |error: AppError, missing: Option<Missing>| BatchStatus {
        state: GenerationState::Error,
        error: Some(error.message()),
        stage: None,
        detail: None,
        percent: None,
        refused: Some(code_of(&error)),
        missing,
    };
    if !psf_guard_studio_pictures::studio_documents::valid_id(&item.document_id) {
        return refused(
            AppError::BadRequest(format!("{:?} is not a document's id", item.document_id)),
            None,
        );
    }
    let place = match parse_place(item.place.as_deref()) {
        Ok(place) => place,
        Err(error) => return refused(error, None),
    };
    let wanted = match wanted(
        state.as_ref(),
        ctx.catalog().id.as_str(),
        &item.document_id,
        item.revision,
        item.draft.as_deref(),
    ) {
        Ok(wanted) => wanted,
        Err(error) => {
            let gone = matches!(error, AppError::NotFoundMessage(_)).then_some(Missing::Draft);
            return refused(error, gone);
        }
    };
    let status = state.stack_previews().studio_renders.status(
        state,
        ctx,
        StatusQuery {
            document_id: &item.document_id,
            wanted: &wanted,
            output: Output::Preview(item.size.unwrap_or_default()),
            place: &place,
            save_to_project: false,
        },
        manages,
    );
    match status {
        Ok(status) => BatchStatus {
            state: status.state,
            error: status.error,
            stage: status.stage,
            detail: status.detail,
            percent: status.percent,
            refused: None,
            missing: None,
        },
        Err(error) => {
            // Not found is the document or its revision: the record says
            // which.
            let no_document = matches!(error, AppError::NotFound)
                && super::picture::load(state.as_ref(), ctx, &item.document_id, &Wanted::Newest)
                    .is_err();
            refused(error, no_document.then_some(Missing::Document))
        }
    }
}

/// `POST /studio-documents/render/generation-status`: where the renders of
/// several pictures stand, in the order asked, for the shared preview
/// poller. A read, although it is a POST: it queues nothing, as the status
/// route of one picture queues nothing, and the auth middleware allows it
/// to a reader. At most [`MAX_STATUS_REQUESTS`] pictures a call.
pub async fn render_status_batch_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    access: Option<Extension<RequestAccess>>,
    Json(body): Json<StatusBatch>,
) -> Result<Json<ApiResponse<BatchStatuses>>, AppError> {
    if body.requests.len() > MAX_STATUS_REQUESTS {
        return Err(AppError::BadRequest(format!(
            "A call asks of at most {MAX_STATUS_REQUESTS} pictures; this one asks of {}.",
            body.requests.len()
        )));
    }
    let manages = manages(&access, state.as_ref());
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let statuses = off_the_runtime(move || {
        Ok(body
            .requests
            .iter()
            .map(|item| batch_status(&job_state, &job_ctx, item, manages))
            .collect())
    })
    .await?;
    Ok(Json(ApiResponse::success(BatchStatuses { statuses })))
}

/// The body of `POST /studio-documents/{id}/render`.
#[derive(Debug, Deserialize)]
pub struct DraftRender {
    /// The document to render, as PSF Studio writes one.
    pub document: serde_json::Value,
    #[serde(default)]
    pub size: Option<PreviewSize>,
    #[serde(default)]
    pub place: Option<String>,
}

/// What `POST /studio-documents/{id}/render` answers.
#[derive(Debug, Serialize)]
pub struct DraftAnswer {
    pub state: GenerationState,
    /// The draft's hash: `draft` in the render and status routes.
    pub draft: String,
}

/// `POST /studio-documents/{id}/render`: renders a draft. A person asked,
/// so the work is theirs. 200 when the picture is in the cache and 202
/// while it is made; either way the answer names the draft, and the image
/// is read with `GET …/render?draft=`.
pub async fn render_draft_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    access: Option<Extension<RequestAccess>>,
    Path((_db, id)): Path<(String, String)>,
    Json(body): Json<DraftRender>,
) -> Result<Response, AppError> {
    let place = parse_place(body.place.as_deref())?;
    // Read as a saved document is, which refuses one from a newer build.
    let document = Document::from_json(&body.document.to_string())
        .map_err(|error| AppError::BadRequest(format!("The document cannot be read: {error}")))?;
    let by = asked_by(access);
    let size = body.size.unwrap_or_default();
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let (asked, sha) = off_the_runtime(move || {
        let line = &job_state.stack_previews().studio_renders;
        // The picture must be there before its draft is kept.
        super::picture::load(job_state.as_ref(), &job_ctx, &id, &Wanted::Newest)?;
        let draft = line.keep_draft(job_ctx.catalog().id.as_str(), &id, Draft::new(document));
        let sha = draft.sha.clone();
        let asked = line.ask(
            &job_state,
            &job_ctx,
            Request {
                document_id: id,
                wanted: Wanted::Draft(draft),
                output: Output::Preview(size),
                save_to_project: false,
                place,
                priority: Priority::Interactive,
                by,
            },
        )?;
        Ok((asked, sha))
    })
    .await?;
    Ok(match asked {
        Asked::Ready(_) => Json(ApiResponse::success(DraftAnswer {
            state: GenerationState::Ready,
            draft: sha,
        }))
        .into_response(),
        Asked::Generating => generating(Some(sha)),
    })
}

/// The body of `POST /studio-documents/{id}/export`, and the query of the
/// two export reads.
#[derive(Debug, Deserialize)]
pub struct ExportRequest {
    pub format: ExportFormat,
    /// Whether the export is kept in the project, where the picture's
    /// page lists it with its revision.
    #[serde(default)]
    pub save_to_project: bool,
    #[serde(default)]
    pub revision: Option<u32>,
    #[serde(default)]
    pub draft: Option<String>,
    #[serde(default)]
    pub place: Option<String>,
}

/// Where an export stands.
#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "StudioExportStatus")]
pub struct ExportAnswer {
    #[serde(flatten)]
    pub status: RenderStatus,
    pub format: ExportFormat,
}

fn export_answer(status: RenderStatus, format: ExportFormat) -> Response {
    let code = match status.state {
        GenerationState::Generating => StatusCode::ACCEPTED,
        _ => StatusCode::OK,
    };
    (
        code,
        [(header::CACHE_CONTROL, "no-store")],
        Json(ApiResponse::success(ExportAnswer { status, format })),
    )
        .into_response()
}

/// `POST /studio-documents/{id}/export`: writes the picture as a file. A
/// person asked, so the work is theirs. 202 while the file is made, 200
/// once it is in the cache and, when asked, the project lists it for the
/// revision. An export that could not be kept is answered as an error,
/// with the reason.
pub async fn export_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    access: Option<Extension<RequestAccess>>,
    Path((_db, id)): Path<(String, String)>,
    Json(body): Json<ExportRequest>,
) -> Result<Response, AppError> {
    let place = parse_place(body.place.as_deref())?;
    let wanted = wanted(
        state.as_ref(),
        ctx.catalog().id.as_str(),
        &id,
        body.revision,
        body.draft.as_deref(),
    )?;
    let output = Output::Export(body.format);
    let manages = manages(&access, state.as_ref());
    let by = asked_by(access);
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let status = off_the_runtime(move || {
        let line = &job_state.stack_previews().studio_renders;
        line.ask(
            &job_state,
            &job_ctx,
            Request {
                document_id: id.clone(),
                wanted: wanted.clone(),
                output,
                save_to_project: body.save_to_project,
                place: place.clone(),
                priority: Priority::Interactive,
                by,
            },
        )?;
        line.status(
            &job_state,
            &job_ctx,
            StatusQuery {
                document_id: &id,
                wanted: &wanted,
                output,
                place: &place,
                save_to_project: body.save_to_project,
            },
            manages,
        )
    })
    .await?;
    Ok(export_answer(status, body.format))
}

/// `GET /studio-documents/{id}/export`: where an export stands. It queues
/// nothing. With `save_to_project`, the export is ready once the project
/// lists it for the revision.
pub async fn export_status_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    access: Option<Extension<RequestAccess>>,
    Path((_db, id)): Path<(String, String)>,
    Query(query): Query<ExportRequest>,
) -> Result<Response, AppError> {
    let manages = manages(&access, state.as_ref());
    let place = parse_place(query.place.as_deref())?;
    let wanted = wanted(
        state.as_ref(),
        ctx.catalog().id.as_str(),
        &id,
        query.revision,
        query.draft.as_deref(),
    )?;
    let output = Output::Export(query.format);
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let status = off_the_runtime(move || {
        job_state.stack_previews().studio_renders.status(
            &job_state,
            &job_ctx,
            StatusQuery {
                document_id: &id,
                wanted: &wanted,
                output,
                place: &place,
                save_to_project: query.save_to_project,
            },
            manages,
        )
    })
    .await?;
    Ok(export_answer(status, query.format))
}

/// `GET /studio-documents/{id}/export/file`: an export's file, once it is
/// rendered. Not found until then: the export is asked for with a POST.
pub async fn export_file_route<S: StackHost>(
    State(state): State<Arc<S>>,
    ctx: RouteCatalog,
    Path((_db, id)): Path<(String, String)>,
    Query(query): Query<ExportRequest>,
) -> Result<Response, AppError> {
    let place = parse_place(query.place.as_deref())?;
    let wanted = wanted(
        state.as_ref(),
        ctx.catalog().id.as_str(),
        &id,
        query.revision,
        query.draft.as_deref(),
    )?;
    let output = Output::Export(query.format);
    let (job_state, job_ctx) = (Arc::clone(&state), Arc::clone(&ctx.stack_catalog()));
    let found = off_the_runtime(move || {
        let looked = super::look(job_state.as_ref(), &job_ctx, &id, &wanted)?;
        let artifact = looked
            .artifact_key(job_state.as_ref(), &job_ctx, output, &place)
            .and_then(|key| {
                super::picture::find_artifact(
                    job_ctx.catalog().cache_dir_path.as_path(),
                    &id,
                    &key,
                    output,
                )
            });
        Ok(artifact.map(|artifact| (artifact, looked.picture.name)))
    })
    .await?;
    let Some((artifact, name)) = found else {
        return Err(AppError::NotFoundMessage(
            "This export is not rendered. Ask for it first.".into(),
        ));
    };
    serve(
        &artifact.path,
        query.format.content_type(),
        &artifact.key,
        Some(format!("{name}.{}", query.format.extension())),
    )
    .await
}
