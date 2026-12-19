//! `/api/db/{db_id}/studio-documents`: PSF Studio pictures saved to a
//! database's projects, the files they use, and their exports. See
//! [`crate::studio_documents`] for what is kept and where. A server mounts
//! these routes for its own state; [`StudioHost`] is what they need from
//! it.
//!
//! A Studio token may make these writes when its user is an editor; the
//! server's auth middleware checks that before a handler runs.

use std::sync::Arc;

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    Extension, Json,
};
use http_body_util::BodyExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::host::StudioHost;
use crate::studio_documents::{
    NewDocument, NewExport, Save, Saved, StudioDocuments, MAX_FILE_BYTES,
};
use psf_guard_api::access::RequestAccess;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::auth_registry::unix_now;
use psf_guard_core::catalog::StudioHome;

/// The catalog a Studio picture route names in its `{db_id}` path segment:
/// its slug and the Studio folder Settings chose for it. The route answers
/// 404 when no open catalog has that slug, and 400 when the route was
/// mounted without a `{db_id}` segment.
pub struct StudioCatalog {
    pub id: String,
    pub home: StudioHome,
}

impl<S: StudioHost> axum::extract::FromRequestParts<Arc<S>> for StudioCatalog {
    type Rejection = (axum::http::StatusCode, String);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<S>,
    ) -> Result<Self, Self::Rejection> {
        use axum::http::StatusCode;
        let raw = axum::extract::RawPathParams::from_request_parts(parts, state)
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let id = raw
            .iter()
            .find(|(key, _)| *key == "db_id")
            .map(|(_, value)| value.to_string())
            .ok_or((
                StatusCode::BAD_REQUEST,
                "route is missing required {db_id} segment".to_string(),
            ))?;
        let home = state
            .studio_home(&id)
            .ok_or((StatusCode::NOT_FOUND, format!("Database '{id}' not found")))?;
        Ok(Self { id, home })
    }
}

/// The store of a database's Studio folder: the one Settings chose, or
/// the default beside the registry. A chosen folder that is not there, as
/// when its drive is not connected, is answered 503 before any store work:
/// see [`StudioHost::studio_folder`].
fn store<S: StudioHost>(state: &S, ctx: &StudioCatalog) -> Result<StudioDocuments, AppError> {
    Ok(StudioDocuments::at(
        state.studio_folder(&ctx.id, &ctx.home)?,
    ))
}

/// Whether a request only reads the store, or changes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

/// Who saves: the signed-in user, or "this computer" on a server without
/// accounts. PSF Studio and the project page read that value to word such
/// a save by the computer it came from instead.
fn saved_by(access: Option<Extension<RequestAccess>>) -> String {
    access
        .and_then(|Extension(access)| access.username)
        .unwrap_or_else(|| "this computer".to_string())
}

/// Runs store work on the blocking pool, one request at a time per server.
///
/// The folder is read under the same lock a folder move takes to switch a
/// database to its new folder, so the work sees one whole folder. A write
/// is refused with 503 while the database's files are being moved. Every
/// request is refused with 503 while a folder a person chose is not there.
pub async fn with_store<S: StudioHost, T: Send + 'static>(
    state: &Arc<S>,
    ctx: &StudioCatalog,
    access: Access,
    work: impl FnOnce(&StudioDocuments) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, AppError> {
    let state = state.clone();
    let (database, home) = (ctx.id.clone(), ctx.home.clone());
    tokio::task::spawn_blocking(move || {
        let _one_at_a_time = state.lock_studio_documents();
        if access == Access::Write {
            state.refuse_studio_write_during_move(&database)?;
        }
        let store = StudioDocuments::at(state.studio_folder(&database, &home)?);
        work(&store).map_err(|error| AppError::BadRequest(error.to_string()))
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Studio document task failed: {error}")))?
}

#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub project: Option<i32>,
    #[serde(default)]
    pub target: Option<i32>,
}

/// `GET /studio-documents?project=&target=`
pub async fn list_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    Query(query): Query<ListQuery>,
) -> Result<Response, AppError> {
    let list = with_store(&state, &ctx, Access::Read, move |store| {
        store.list(query.project, query.target)
    })
    .await?;
    Ok(Json(ApiResponse::success(list)).into_response())
}

/// `POST /studio-documents`: a new document and its first revision. A
/// create sent again with the same `id` answers the document it made; see
/// `StudioDocuments::create`.
pub async fn create_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    access: Option<Extension<RequestAccess>>,
    Json(new): Json<NewDocument>,
) -> Result<Response, AppError> {
    let by = saved_by(access);
    let saved = with_store(&state, &ctx, Access::Write, move |store| {
        store.create(new, &by, unix_now())
    })
    .await?;
    Ok(saved_response(saved))
}

/// A save's answer: the record, or 409 with the record as it is when
/// another save arrived first.
pub fn saved_response(saved: Saved) -> Response {
    match saved {
        Saved::Saved(record) => Json(ApiResponse::success(record)).into_response(),
        Saved::Conflict(record) => {
            psf_guard_api::response::changed_response(record.saved_since_message(), record)
        }
    }
}

/// `GET /studio-documents/{id}`: the record, with its revision list.
pub async fn record_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    Path((_db, id)): Path<(String, String)>,
) -> Result<Response, AppError> {
    match with_store(&state, &ctx, Access::Read, move |store| store.record(&id)).await? {
        Some(record) => Ok(Json(ApiResponse::success(record)).into_response()),
        None => Err(AppError::NotFound),
    }
}

/// `GET /studio-documents/{id}/revisions/{revision}`: the document itself.
pub async fn revision_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    Path((_db, id, revision)): Path<(String, String, u32)>,
) -> Result<Response, AppError> {
    match with_store(&state, &ctx, Access::Read, move |store| {
        store.revision(&id, revision)
    })
    .await?
    {
        Some(text) => Ok(([(header::CONTENT_TYPE, "application/json")], text).into_response()),
        None => Err(AppError::NotFound),
    }
}

/// `PUT /studio-documents/{id}`: a new revision. When another save arrived
/// first, 409 with the record as it is. A save sent again after its reply
/// was lost is answered as saved.
pub async fn save_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    access: Option<Extension<RequestAccess>>,
    Path((_db, id)): Path<(String, String)>,
    Json(save): Json<Save>,
) -> Result<Response, AppError> {
    let by = saved_by(access);
    match with_store(&state, &ctx, Access::Write, move |store| {
        store.save(&id, save, &by, unix_now())
    })
    .await?
    {
        Some(saved) => Ok(saved_response(saved)),
        None => Err(AppError::NotFound),
    }
}

/// `POST /studio-documents/{id}/exports`: records an uploaded export.
pub async fn export_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    access: Option<Extension<RequestAccess>>,
    Path((_db, id)): Path<(String, String)>,
    Json(export): Json<NewExport>,
) -> Result<Response, AppError> {
    let by = saved_by(access);
    match with_store(&state, &ctx, Access::Write, move |store| {
        store.add_export(&id, export, &by, unix_now())
    })
    .await?
    {
        Some(record) => Ok(Json(ApiResponse::success(record)).into_response()),
        None => Err(AppError::NotFound),
    }
}

/// `DELETE /studio-documents/{id}`: the document, its revisions, and the
/// files only it uses.
/// The body of a rename.
#[derive(Debug, serde::Deserialize)]
pub struct Rename {
    pub name: String,
}

/// `PATCH /studio-documents/{id}`: renames a document without a new
/// revision.
pub async fn rename_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    Path((_db, id)): Path<(String, String)>,
    Json(rename): Json<Rename>,
) -> Result<Response, AppError> {
    match with_store(&state, &ctx, Access::Write, move |store| {
        store.rename(&id, &rename.name)
    })
    .await?
    {
        Some(record) => Ok(Json(ApiResponse::success(
            crate::studio_documents::DocumentSummary::from(&record),
        ))
        .into_response()),
        None => Err(AppError::NotFound),
    }
}

pub async fn delete_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    Path((_db, id)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let deleted = id.clone();
    if with_store(&state, &ctx, Access::Write, move |store| {
        store.delete(&id, unix_now())
    })
    .await?
    {
        // What the server prepared and rendered of the picture goes too.
        let database = ctx.id.clone();
        let _ =
            tokio::task::spawn_blocking(move || state.forget_studio_renders(&database, &deleted))
                .await;
        Ok(Json(ApiResponse::success(())).into_response())
    } else {
        Err(AppError::NotFound)
    }
}

/// `HEAD` or `GET /studio-documents/files/{sha256}`.
pub async fn file_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    Path((_db, sha)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let store = store(&*state, &ctx)?;
    let path = store
        .file_path(&sha)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let size = file
        .metadata()
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))?
        .len();
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_LENGTH, size.to_string()),
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable".to_string(),
            ),
        ],
        psf_guard_core::file_body::file_body(file),
    )
        .into_response())
}

/// `PUT /studio-documents/files/{sha256}`: uploads a file, which is kept
/// only when its bytes have that hash.
pub async fn upload_route<S: StudioHost>(
    State(state): State<Arc<S>>,
    ctx: StudioCatalog,
    Path((_db, sha)): Path<(String, String)>,
    body: Body,
) -> Result<Response, AppError> {
    // Refused before the body is read, and again when the file is kept.
    state.refuse_studio_write_during_move(&ctx.id)?;
    let store = store(&*state, &ctx)?;
    if store
        .has_file(&sha)
        .map_err(|error| AppError::BadRequest(error.to_string()))?
    {
        return Ok(Json(ApiResponse::success(())).into_response());
    }
    let incoming = store
        .incoming_file()
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    let written = write_upload(body, &incoming).await;
    let hash = match written {
        Ok(hash) => hash,
        Err(error) => {
            let _ = tokio::fs::remove_file(&incoming).await;
            return Err(error);
        }
    };
    if hash != sha {
        let _ = tokio::fs::remove_file(&incoming).await;
        return Err(AppError::BadRequest(format!(
            "The file's SHA-256 is {hash}, not {sha}"
        )));
    }
    // Kept in the folder in use now: a folder move may have finished
    // while the body arrived.
    let uploaded = incoming.clone();
    let kept = with_store(&state, &ctx, Access::Write, move |store| {
        store.keep_file(&uploaded, &sha)
    })
    .await;
    if kept.is_err() {
        let _ = tokio::fs::remove_file(&incoming).await;
    }
    kept?;
    Ok(Json(ApiResponse::success(())).into_response())
}

/// Writes a request body to `path`, and answers its SHA-256.
async fn write_upload(body: Body, path: &std::path::Path) -> Result<String, AppError> {
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let frame =
            frame.map_err(|error| AppError::BadRequest(format!("The upload stopped: {error}")))?;
        let Ok(bytes) = frame.into_data() else {
            continue;
        };
        size += bytes.len() as u64;
        if size > MAX_FILE_BYTES {
            return Err(AppError::BadRequest(format!(
                "A file may be at most {} GB",
                MAX_FILE_BYTES / 1024 / 1024 / 1024
            )));
        }
        hasher.update(&bytes);
        file.write_all(&bytes)
            .await
            .map_err(|error| AppError::InternalError(error.to_string()))?;
    }
    file.sync_all()
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}
