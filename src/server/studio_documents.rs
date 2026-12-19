//! `/api/db/{db}/studio-documents`: PSF Studio documents saved to a
//! database's projects, the files they use, and their exports. See
//! `psf_guard_studio_pictures::studio_documents` for what is kept and where.
//!
//! A Studio token may make these writes when its user is an editor; the
//! auth middleware checks that before a handler runs.

use std::sync::Arc;

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use http_body_util::BodyExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::server::extract::DbContext;
use crate::server::state::AppState;
use crate::server::studio_home;
use psf_guard_api::access::RequestAccess;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::auth_registry::unix_now;
use psf_guard_studio_pictures::studio_documents::{
    NewDocument, NewExport, Save, Saved, StudioDocuments, MAX_FILE_BYTES,
};

/// The store of a database's Studio folder: the one Settings chose, or
/// the default beside the registry. A chosen folder that is not there, as
/// when its drive is not connected, is answered 503 before any store work:
/// see `studio_home::usable_folder`.
fn store(state: &AppState, ctx: &DbContext) -> Result<StudioDocuments, AppError> {
    Ok(StudioDocuments::at(studio_home::usable_folder(
        state,
        &ctx.id,
        &ctx.studio_home,
    )?))
}

/// Whether a request only reads the store, or changes it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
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
async fn with_store<T: Send + 'static>(
    state: &Arc<AppState>,
    ctx: &DbContext,
    access: Access,
    work: impl FnOnce(&StudioDocuments) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, AppError> {
    let state = state.clone();
    let (database, home) = (ctx.id.clone(), ctx.studio_home.clone());
    tokio::task::spawn_blocking(move || {
        let _one_at_a_time = state.studio.documents_write.lock().unwrap();
        if access == Access::Write {
            studio_home::refuse_write_during_move(&state, &database)?;
        }
        let store = StudioDocuments::at(studio_home::usable_folder(&state, &database, &home)?);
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
pub async fn list_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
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
pub async fn create_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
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
pub(crate) fn saved_response(saved: Saved) -> Response {
    match saved {
        Saved::Saved(record) => Json(ApiResponse::success(record)).into_response(),
        Saved::Conflict(record) => (
            StatusCode::CONFLICT,
            Json(ApiResponse {
                success: false,
                error: Some(format!(
                    "Revision {} was saved after the one this save started from",
                    record.current().revision
                )),
                data: Some(record),
                status: None,
                code: Some(psf_guard_api::response::ApiErrorCode::Changed),
            }),
        )
            .into_response(),
    }
}

/// `GET /studio-documents/{id}`: the record, with its revision list.
pub async fn record_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, id)): Path<(String, String)>,
) -> Result<Response, AppError> {
    match with_store(&state, &ctx, Access::Read, move |store| store.record(&id)).await? {
        Some(record) => Ok(Json(ApiResponse::success(record)).into_response()),
        None => Err(AppError::NotFound),
    }
}

/// `GET /studio-documents/{id}/revisions/{revision}`: the document itself.
pub async fn revision_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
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

/// `GET /studio-documents/{id}/processing`: the current revision as
/// PSF Guard's color processing settings, which a Color processing setup
/// keeps. A document with a step PSF Guard's pipeline does not run is
/// refused, with the reason.
pub async fn processing_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, id)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let text = with_store(&state, &ctx, Access::Read, move |store| {
        let Some(record) = store.record(&id)? else {
            return Ok(None);
        };
        store.revision(&id, record.current().revision)
    })
    .await?
    .ok_or(AppError::NotFound)?;
    let document = psf_studio_core::studio::Document::from_json(&text)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    let processing =
        crate::server::studio_flow::processing_from_document(&document).map_err(|error| {
            AppError::BadRequest(format!(
                "This document cannot be a Color processing setup: {error}"
            ))
        })?;
    Ok(Json(ApiResponse::success(processing)).into_response())
}

/// `PUT /studio-documents/{id}`: a new revision. When another save arrived
/// first, 409 with the record as it is. A save sent again after its reply
/// was lost is answered as saved.
pub async fn save_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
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
pub async fn export_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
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
pub async fn rename_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, id)): Path<(String, String)>,
    Json(rename): Json<Rename>,
) -> Result<Response, AppError> {
    match with_store(&state, &ctx, Access::Write, move |store| {
        store.rename(&id, &rename.name)
    })
    .await?
    {
        Some(record) => Ok(Json(ApiResponse::success(
            psf_guard_studio_pictures::studio_documents::DocumentSummary::from(&record),
        ))
        .into_response()),
        None => Err(AppError::NotFound),
    }
}

pub async fn delete_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, id)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let deleted = id.clone();
    if with_store(&state, &ctx, Access::Write, move |store| {
        store.delete(&id, unix_now())
    })
    .await?
    {
        // What the server prepared and rendered of the picture goes too.
        let cache = ctx.cache_dir_path.clone();
        let _ = tokio::task::spawn_blocking(move || {
            crate::server::stack_preview::studio_render::sweep::forget(&cache, &deleted)
        })
        .await;
        Ok(Json(ApiResponse::success(())).into_response())
    } else {
        Err(AppError::NotFound)
    }
}

/// `HEAD` or `GET /studio-documents/files/{sha256}`.
pub async fn file_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, sha)): Path<(String, String)>,
) -> Result<Response, AppError> {
    let store = store(&state, &ctx)?;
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
pub async fn upload_route(
    State(state): State<Arc<AppState>>,
    ctx: DbContext,
    Path((_db, sha)): Path<(String, String)>,
    body: Body,
) -> Result<Response, AppError> {
    // Refused before the body is read, and again when the file is kept.
    studio_home::refuse_write_during_move(&state, &ctx.id)?;
    let store = store(&state, &ctx)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn new_document() -> NewDocument {
        serde_json::from_value(serde_json::json!({
            "name": "Nebula",
            "project_id": 11,
            "document": serde_json::from_str::<serde_json::Value>(
                &psf_studio_core::studio::Document::new("Nebula").to_json()
            )
            .unwrap(),
        }))
        .unwrap()
    }

    /// A server whose registry is in `folder`, and its one database.
    fn server(folder: &std::path::Path) -> (Arc<AppState>, DbContext) {
        let state = Arc::new(AppState::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        state.registry.set_path(Some(folder.join("config.json")));
        let ctx = DbContext(state.get_database("test").unwrap());
        (state, ctx)
    }

    async fn list(state: &Arc<AppState>, ctx: &DbContext) -> Result<Response, AppError> {
        list_route(
            State(state.clone()),
            DbContext(ctx.0.clone()),
            Query(ListQuery::default()),
        )
        .await
    }

    async fn create(state: &Arc<AppState>, ctx: &DbContext) -> Result<Response, AppError> {
        create_route(
            State(state.clone()),
            DbContext(ctx.0.clone()),
            None,
            Json(new_document()),
        )
        .await
    }

    fn refusal(result: Result<Response, AppError>) -> String {
        match result {
            Err(AppError::Busy(message)) => message,
            Err(error) => panic!("another error: {}", error.message()),
            Ok(_) => panic!("the request was answered"),
        }
    }

    #[tokio::test]
    async fn a_chosen_folder_that_is_not_there_refuses_a_list_and_a_new_picture() {
        let folder = tempfile::tempdir().unwrap();
        let (state, ctx) = server(folder.path());
        // The folder's drive is not connected: the place it mounts at is
        // there, the folder is not.
        let mount = folder.path().join("drive");
        let chosen = mount.join("studio");
        std::fs::create_dir_all(&mount).unwrap();
        ctx.studio_home.set(Some(chosen.clone()));

        let listed = refusal(list(&state, &ctx).await);
        assert!(listed.contains(&chosen.display().to_string()), "{listed}");
        assert!(listed.contains("connect the drive"), "{listed}");
        let created = refusal(create(&state, &ctx).await);
        assert!(created.contains(&chosen.display().to_string()), "{created}");
        assert_eq!(
            std::fs::read_dir(&mount).unwrap().count(),
            0,
            "no picture is saved below the place the drive mounts at"
        );
        assert_eq!(
            AppError::Busy(listed).into_response().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );

        // With the drive back, the same requests are answered.
        std::fs::create_dir_all(&chosen).unwrap();
        assert!(list(&state, &ctx).await.is_ok());
        assert!(create(&state, &ctx).await.is_ok());
        assert_eq!(StudioDocuments::at(chosen).usage().unwrap().pictures, 1);
    }

    #[tokio::test]
    async fn the_default_folder_is_made_by_the_first_save() {
        let folder = tempfile::tempdir().unwrap();
        let (state, ctx) = server(folder.path());
        let default = psf_guard_studio_pictures::studio_home::default_folder(
            &folder.path().join("config.json"),
            "test",
        )
        .unwrap();
        assert!(list(&state, &ctx).await.is_ok());
        assert!(!default.exists(), "a list makes no folder");
        assert!(create(&state, &ctx).await.is_ok());
        assert_eq!(StudioDocuments::at(default).usage().unwrap().pictures, 1);
    }
}
