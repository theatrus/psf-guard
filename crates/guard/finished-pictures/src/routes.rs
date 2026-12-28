//! The finished pictures' routes, under `/api/finished-pictures`.

use crate::host::{store, PictureHost};
use crate::model::{FinishedPicture, FinishedPictureId, Place, PlacedBy, ProjectKey, StudioSource};
use crate::read::{kept_extension, media_type};
use crate::store::{Incoming, NewFile};
use crate::view::{self, FinishedPictureView};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::response::Response;
use axum::{Extension, Json, Router};
use http_body_util::BodyExt;
use psf_guard_api::access::RequestAccess;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::sky_preview::SkyTanWcs;
use psf_guard_stack_preview::catalog::project_guid;
use psf_stacking::ids::{DatabaseId, ProjectId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;

/// The largest file a person can add.
const MAX_FILE_BYTES: u64 = 4 << 30;
const MAX_NAME: usize = 120;

type Answer<T> = Result<Json<ApiResponse<T>>, AppError>;

/// Runs work that reads databases and files off the async runtime.
async fn off_runtime<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))?
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Answer<T> {
    Ok(Json(ApiResponse::success(off_runtime(work).await?)))
}

/// Who adds a picture: the signed-in user, or "this computer" on a server
/// without accounts.
fn added_by(access: Option<Extension<RequestAccess>>) -> String {
    access
        .and_then(|Extension(access)| access.username)
        .unwrap_or_else(|| "this computer".to_string())
}

fn shown<H: PictureHost>(
    state: &H,
    picture: FinishedPicture,
) -> Result<FinishedPictureView, AppError> {
    view::view(state, picture).ok_or_else(|| {
        AppError::NotFoundMessage("The project of that picture is no longer there".into())
    })
}

/// A name a person gave, without characters no file name or label needs.
fn clean_name(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_NAME)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The name of a file a person chose, without the folders some browsers
/// send, and the extension it is kept with.
fn file_name(name: &str) -> Result<(String, &'static str), AppError> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let extension = kept_extension(name).ok_or_else(|| {
        AppError::BadRequest("A finished picture is a JPEG, PNG or TIFF file".into())
    })?;
    let name = clean_name(name)
        .filter(|name| kept_extension(name) == Some(extension))
        .unwrap_or_else(|| format!("picture.{extension}"));
    Ok((name, extension))
}

/// The project a new picture is of.
fn project_key<H: PictureHost>(
    state: &H,
    catalog: DatabaseId,
    project: ProjectId,
) -> Result<ProjectKey, AppError> {
    let stacks = state.stacks_of(&catalog).ok_or(AppError::NotFound)?;
    let guid = project_guid(&*stacks, project)?.ok_or_else(|| {
        AppError::BadRequest(
            "This project has no GUID, which a finished picture is kept under. Fill in the \
             database's GUIDs in Settings › Databases first."
                .into(),
        )
    })?;
    Ok(ProjectKey {
        catalog,
        project: guid,
    })
}

async fn list<H: PictureHost>(State(state): State<Arc<H>>) -> Answer<Vec<FinishedPictureView>> {
    blocking(move || view::list(&*state)).await
}

/// The project and the name of a file that is uploaded as the request's
/// body.
#[derive(Debug, Clone, Deserialize)]
pub struct AddQuery {
    pub catalog: DatabaseId,
    pub project_id: ProjectId,
    /// The file's name.
    pub file: String,
}

async fn add<H: PictureHost>(
    State(state): State<Arc<H>>,
    access: Option<Extension<RequestAccess>>,
    Query(query): Query<AddQuery>,
    body: Body,
) -> Answer<FinishedPictureView> {
    let (name, extension) = file_name(&query.file)?;
    let looked = Arc::clone(&state);
    let of = off_runtime(move || project_key(&*looked, query.catalog, query.project_id)).await?;
    let incoming = receive(&state, body).await?;
    let by = added_by(access);
    blocking(move || {
        let title = std::path::Path::new(&name)
            .file_stem()
            .and_then(|stem| clean_name(stem.to_str()?))
            .unwrap_or_else(|| "Finished picture".into());
        let picture = store(&*state)?.add(
            new_picture(of, title, by),
            Some(NewFile {
                incoming,
                name,
                extension,
            }),
        )?;
        crate::job::ask(&state, picture.id);
        shown(&*state, picture)
    })
    .await
}

fn new_picture(of: ProjectKey, name: String, by: String) -> FinishedPicture {
    FinishedPicture {
        id: FinishedPictureId::new(),
        of,
        revision: 1,
        name,
        file: None,
        studio: None,
        added_at: psf_guard_core::auth_registry::unix_now(),
        added_by: by,
        drawn: None,
        place: None,
        problem: None,
    }
}

/// A PSF Studio picture of a project, to copy as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct AddStudioPictureRequest {
    pub catalog: DatabaseId,
    pub project_id: ProjectId,
    pub document_id: String,
    /// The finished picture that this one replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub replaces: Option<FinishedPictureId>,
}

async fn add_from_studio<H: PictureHost>(
    State(state): State<Arc<H>>,
    access: Option<Extension<RequestAccess>>,
    Json(request): Json<AddStudioPictureRequest>,
) -> Answer<FinishedPictureView> {
    let by = added_by(access);
    blocking(move || {
        let catalog = state
            .stacks_of(&request.catalog)
            .ok_or(AppError::NotFound)?;
        let of = project_key(&*state, request.catalog, request.project_id)?;
        let title = psf_guard_stack_preview::studio_render::newest_file::picture_name(
            &*state,
            &*catalog,
            &request.document_id,
            request.project_id,
        )?;
        let studio = StudioSource {
            document_id: request.document_id,
            revision: None,
            left_out: Vec::new(),
        };
        let store = store(&*state)?;
        let picture = match request.replaces {
            None => {
                let mut picture = new_picture(of, title, by);
                picture.studio = Some(studio);
                store.add(picture, None)?
            }
            Some(id) => {
                if !store.picture(id)?.of.is(&of) {
                    return Err(AppError::BadRequest(
                        "That finished picture is of another project".into(),
                    ));
                }
                crate::job::stop(&*state, id);
                store.change(id, None, |picture| {
                    replaced(picture, by);
                    picture.name = title;
                    picture.file = None;
                    picture.studio = Some(studio);
                })?
            }
        };
        crate::job::ask(&state, picture.id);
        shown(&*state, picture)
    })
    .await
}

/// Makes a picture ready for another file. Its place is kept, and used if
/// the new file has the same size and its own stars give none.
fn replaced(picture: &mut FinishedPicture, by: String) {
    picture.studio = None;
    picture.drawn = None;
    picture.problem = None;
    picture.added_at = psf_guard_core::auth_registry::unix_now();
    picture.added_by = by;
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReplaceQuery {
    /// The file's name.
    pub file: String,
}

async fn replace<H: PictureHost>(
    State(state): State<Arc<H>>,
    access: Option<Extension<RequestAccess>>,
    Path(id): Path<FinishedPictureId>,
    Query(query): Query<ReplaceQuery>,
    body: Body,
) -> Answer<FinishedPictureView> {
    let (name, extension) = file_name(&query.file)?;
    let looked = Arc::clone(&state);
    off_runtime(move || Ok(store(&*looked)?.picture(id)?)).await?;
    let incoming = receive(&state, body).await?;
    let by = added_by(access);
    blocking(move || {
        crate::job::stop(&*state, id);
        let file = NewFile {
            incoming,
            name,
            extension,
        };
        let picture = store(&*state)?.change(id, Some(file), |picture| replaced(picture, by))?;
        crate::job::ask(&state, id);
        shown(&*state, picture)
    })
    .await
}

/// Writes a request's body to a file of its own.
async fn receive<H: PictureHost>(state: &Arc<H>, mut body: Body) -> Result<Incoming, AppError> {
    let looked = Arc::clone(state);
    let incoming = off_runtime(move || Ok(store(&*looked)?.incoming()?)).await?;
    let failed = |error: std::io::Error| AppError::InternalError(error.to_string());
    let mut file = tokio::fs::File::create(incoming.path())
        .await
        .map_err(failed)?;
    let mut size: u64 = 0;
    while let Some(frame) = body.frame().await {
        let frame =
            frame.map_err(|error| AppError::BadRequest(format!("The upload stopped: {error}")))?;
        let Ok(bytes) = frame.into_data() else {
            continue;
        };
        size += bytes.len() as u64;
        if size > MAX_FILE_BYTES {
            return Err(AppError::BadRequest(format!(
                "A finished picture may be at most {} GB",
                MAX_FILE_BYTES >> 30
            )));
        }
        file.write_all(&bytes).await.map_err(failed)?;
    }
    if size == 0 {
        return Err(AppError::BadRequest("The file is empty".into()));
    }
    file.sync_all().await.map_err(failed)?;
    Ok(incoming)
}

/// A new name for a picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct RenameFinishedPictureRequest {
    pub name: String,
}

async fn rename<H: PictureHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FinishedPictureId>,
    Json(request): Json<RenameFinishedPictureRequest>,
) -> Answer<FinishedPictureView> {
    let name = clean_name(&request.name)
        .ok_or_else(|| AppError::BadRequest("Give the picture a name".into()))?;
    blocking(move || {
        let picture = store(&*state)?.rename(id, name)?;
        shown(&*state, picture)
    })
    .await
}

/// Where a person put a picture, on the pixels of the image they saw.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(deny_unknown_fields)]
pub struct PlaceByHandRequest {
    pub wcs: SkyTanWcs,
    pub width: u32,
    pub height: u32,
}

impl PlaceByHandRequest {
    fn is_on_the_sky(&self) -> bool {
        let wcs = &self.wcs;
        let numbers = [
            wcs.crpix1, wcs.crpix2, wcs.crval1, wcs.crval2, wcs.cd11, wcs.cd12, wcs.cd21, wcs.cd22,
        ];
        let area = (wcs.cd11 * wcs.cd22 - wcs.cd12 * wcs.cd21).abs();
        // A pixel between a thousandth of an arcsecond and a degree wide.
        numbers.iter().all(|number| number.is_finite())
            && wcs.crval2.abs() <= 90.0
            && (1e-13..=1.0).contains(&area)
    }
}

async fn place<H: PictureHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FinishedPictureId>,
    Json(request): Json<PlaceByHandRequest>,
) -> Answer<FinishedPictureView> {
    if !request.is_on_the_sky() {
        return Err(AppError::BadRequest(
            "That is not a place on the sky".into(),
        ));
    }
    blocking(move || {
        let store = store(&*state)?;
        let now = store.picture(id)?;
        if now
            .drawn
            .as_ref()
            .is_none_or(|drawn| (drawn.width, drawn.height) != (request.width, request.height))
        {
            return Err(AppError::Conflict(
                "The picture was replaced while you placed it. Place the new one.".into(),
            ));
        }
        crate::job::stop(&*state, id);
        let picture = store.change(id, None, |picture| {
            picture.problem = None;
            picture.place = Some(Place {
                wcs: request.wcs,
                width: request.width,
                height: request.height,
                by: PlacedBy::Hand,
            });
        })?;
        shown(&*state, picture)
    })
    .await
}

/// Looks for the picture's place from its stars, again.
async fn solve<H: PictureHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FinishedPictureId>,
) -> Answer<FinishedPictureView> {
    blocking(move || {
        let picture = store(&*state)?.change(id, None, |picture| picture.problem = None)?;
        crate::job::ask(&state, id);
        shown(&*state, picture)
    })
    .await
}

async fn stop<H: PictureHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FinishedPictureId>,
) -> Answer<()> {
    blocking(move || {
        let store = store(&*state)?;
        // One that waited has no work left to say that it was stopped.
        if crate::job::stop(&*state, id) && crate::job::job_of(&*state, id).is_none() {
            store.change(id, None, |picture| {
                picture.problem = Some("Stopped before its place on the sky was found.".into());
            })?;
        }
        Ok(())
    })
    .await
}

/// Removes a picture with its files. The PSF Studio picture it is a copy
/// of stays.
async fn remove<H: PictureHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FinishedPictureId>,
) -> Answer<()> {
    blocking(move || {
        let store = store(&*state)?;
        store.remove(id)?;
        crate::job::stop(&*state, id);
        Ok(())
    })
    .await
}

/// The image the Sky draws. A browser may keep it: another image has
/// another address.
async fn image<H: PictureHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FinishedPictureId>,
) -> Result<Response, AppError> {
    let path = off_runtime(move || {
        let store = store(&*state)?;
        let drawn = store.picture(id)?.drawn.ok_or(AppError::NotFound)?;
        Ok(store.file(id, &drawn.stored))
    })
    .await?;
    send(&path, "image/jpeg", None).await
}

/// The original, as it was added.
async fn original<H: PictureHost>(
    State(state): State<Arc<H>>,
    Path(id): Path<FinishedPictureId>,
) -> Result<Response, AppError> {
    let (path, name) = off_runtime(move || {
        let store = store(&*state)?;
        let file = store.picture(id)?.file.ok_or(AppError::NotFound)?;
        Ok((store.file(id, &file.stored), file.name))
    })
    .await?;
    let kind = media_type(&name);
    send(&path, kind, Some(&name))
        .await
        .map_err(|error| match error {
            AppError::NotFound => AppError::NotFoundMessage(
                "The original file is not on this server. A backup leaves it out.".into(),
            ),
            error => error,
        })
}

async fn send(
    path: &std::path::Path,
    kind: &'static str,
    download_as: Option<&str>,
) -> Result<Response, AppError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| AppError::NotFound)?;
    let length = file
        .metadata()
        .await
        .map_err(|error| AppError::InternalError(error.to_string()))?
        .len();
    let mut response = Response::builder()
        .header(CONTENT_TYPE, kind)
        .header(CONTENT_LENGTH, length);
    response = match download_as {
        Some(name) => response
            .header(CONTENT_DISPOSITION, attachment(name))
            .header(CACHE_CONTROL, "private, no-cache"),
        None => response.header(CACHE_CONTROL, "private, max-age=31536000, immutable"),
    };
    response
        .body(psf_guard_core::file_body::file_body(file))
        .map_err(|error| AppError::InternalError(error.to_string()))
}

/// A header value that saves a download as `name`, in any script.
fn attachment(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|character| match character {
            '"' | '\\' => '_',
            ' '..='~' => character,
            _ => '_',
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{encoded}")
}

pub fn routes<H: PictureHost>() -> Router<Arc<H>> {
    use axum::routing::{get, post, put};
    // These receive a file as their body, whose size is limited as it
    // arrives.
    let uploads = Router::new()
        .route("/finished-pictures", post(add::<H>))
        .route("/finished-pictures/{id}/file", put(replace::<H>))
        .layer(DefaultBodyLimit::disable());
    Router::new()
        .route("/finished-pictures", get(list::<H>))
        .route("/finished-pictures/from-studio", post(add_from_studio::<H>))
        .route(
            "/finished-pictures/{id}",
            put(rename::<H>).delete(remove::<H>),
        )
        .route("/finished-pictures/{id}/place", put(place::<H>))
        .route("/finished-pictures/{id}/solve", post(solve::<H>))
        .route("/finished-pictures/{id}/stop", post(stop::<H>))
        .route("/finished-pictures/{id}/image", get(image::<H>))
        .route("/finished-pictures/{id}/file", get(original::<H>))
        .merge(uploads)
}

#[cfg(test)]
mod tests;
