//! Rendered image artifacts: previews, star marks and PSF grids. Their cache
//! keys and files, the frame copies they are drawn from, and serving them.

use axum::{
    http::{
        header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH},
        HeaderMap, HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
    Json,
};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use crate::db::Database;
use crate::server::database_context::DatabaseContext;
use crate::server::state::AppState;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;

/// Shared DB lookup for the image handlers: the acquired-image row, the FITS
/// basename (from `metadata.FileName`), and the target name.
pub(crate) fn resolve_image_meta(
    ctx: &dyn crate::server::stack_preview::catalog::StackCatalog,
    image_id: i32,
) -> Result<(crate::models::AcquiredImage, String, String), AppError> {
    let conn = ctx.catalog().db();
    let conn = conn.lock().map_err(AppError::db)?;
    let db = Database::new(&conn);

    let image = db
        .get_images_by_ids(&[image_id])
        .map_err(AppError::db)?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound)?;

    let target = db
        .get_targets_by_ids(&[image.target_id])
        .map_err(AppError::db)?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound)?;
    let target_name = target.name.clone();

    let metadata: serde_json::Value = serde_json::from_str(&image.metadata)
        .map_err(|_| AppError::BadRequest("Invalid metadata".to_string()))?;
    let filename = metadata["FileName"]
        .as_str()
        .ok_or_else(|| AppError::BadRequest("No filename in metadata".to_string()))?;
    let file_only = filename
        .split(&['\\', '/'][..])
        .next_back()
        .ok_or_else(|| AppError::BadRequest("Invalid filename format".to_string()))?
        .to_string();

    Ok((image, file_only, target_name))
}

/// How a preview is drawn: its size, whether and how it is stretched, and
/// whether a mosaic is shown in colour.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewLook<'a> {
    pub(crate) size: &'a str,
    pub(crate) stretch: bool,
    pub(crate) midtone: f64,
    pub(crate) shadow: f64,
    pub(crate) color: bool,
}

/// Cache key for a preview PNG. The preview route, the status route and
/// background pre-generation must all address the same file.
///
/// Shared with background pre-generation rather than reimplemented there:
/// two constructions of one key drift, and when they do the mismatch is
/// silent — the wrong artifact is served, or a warmed one is never found.
pub(crate) fn preview_cache_key(
    image: &crate::models::AcquiredImage,
    file_only: &str,
    look: PreviewLook<'_>,
    mapping_revision: Option<&str>,
) -> String {
    let PreviewLook {
        size,
        stretch,
        midtone,
        shadow,
        color,
    } = look;
    let mut key = format!(
        "{}_{}_{}_{}_{}_{}_{}_{}_{}_{}",
        image.id,
        image.project_id,
        image.target_id,
        image.acquired_date.unwrap_or(0),
        file_only.replace(&['.', ' ', '-'][..], "_"),
        size,
        if stretch { "stretch" } else { "linear" },
        (midtone * 10000.0) as i32,
        (shadow * 10000.0) as i32,
        image_file_identity_cache_token(image),
    );
    if let Some(revision) = mapping_revision {
        let _ = write!(&mut key, "_mapping_{revision}");
    }
    // The colour marker remains last, so existing unmapped keys do not move.
    if color {
        key.push_str("_color");
    }
    key
}

pub(crate) fn image_file_identity_cache_token(image: &crate::models::AcquiredImage) -> String {
    let mut hasher = Sha256::new();
    hasher.update(image.metadata.as_bytes());
    hasher.update([0]);
    hasher.update(image.filter_name.as_bytes());
    hasher.update([0]);
    hasher.update(image.acquired_date.unwrap_or_default().to_le_bytes());
    finish_cache_token(hasher)
}

pub(crate) fn finish_cache_token(hasher: Sha256) -> String {
    let digest = hasher.finalize();
    let mut token = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        let _ = write!(&mut token, "{byte:02x}");
    }
    token
}

pub(crate) fn star_detection_cache_key(
    image: &crate::models::AcquiredImage,
    file_only: &str,
    source_token: &str,
) -> String {
    format!(
        "stars_v4_{}_{}_{}_{}_{}_{}_{}",
        image.id,
        image.project_id,
        image.target_id,
        image.acquired_date.unwrap_or(0),
        file_only.replace(&['.', ' ', '-'][..], "_"),
        image_file_identity_cache_token(image),
        source_token,
    )
}

/// Which stars a PSF grid shows and how it lays them out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PsfGridLook<'a> {
    pub(crate) num_stars: usize,
    pub(crate) psf_type: &'a str,
    pub(crate) sort_by: &'a str,
    pub(crate) selection: &'a str,
    pub(crate) grid_cols: Option<usize>,
}

pub(crate) fn psf_multi_cache_key(
    image: &crate::models::AcquiredImage,
    file_only: &str,
    look: PsfGridLook<'_>,
    source_token: &str,
) -> String {
    let PsfGridLook {
        num_stars,
        psf_type,
        sort_by,
        selection,
        grid_cols,
    } = look;
    format!(
        "psf_multi_v2_{}_{}_{}_{}_{}_{}_{}_{}_{}_{}_{}_{}",
        image.id,
        image.project_id,
        image.target_id,
        image.acquired_date.unwrap_or(0),
        file_only.replace(&['.', ' ', '-'][..], "_"),
        num_stars,
        psf_type,
        sort_by,
        selection,
        grid_cols.unwrap_or(0),
        image_file_identity_cache_token(image),
        source_token,
    )
}

/// Cache key for an annotated (star-marked) PNG. Same stability requirement.
pub(crate) fn annotated_cache_key(
    image: &crate::models::AcquiredImage,
    file_only: &str,
    size: &str,
    max_stars: usize,
    mapping_revision: Option<&str>,
) -> String {
    // v3: stars now carry HFR labels (v2: telescope-class presets), so
    // earlier renders are stale.
    let mut key = format!(
        "annotated_v4_{}_{}_{}_{}_{}_{}_{}_{}",
        image.id,
        image.project_id,
        image.target_id,
        image.acquired_date.unwrap_or(0),
        file_only.replace(&['.', ' ', '-'][..], "_"),
        size,
        max_stars,
        image_file_identity_cache_token(image),
    );
    if let Some(revision) = mapping_revision {
        let _ = write!(&mut key, "_mapping_{revision}");
    }
    key
}

/// A light's calibrated or registered copy, found on disk for a view.
pub(crate) struct ResolvedCopy {
    pub record: crate::frame_derivatives::DerivativeRecord,
    pub path: PathBuf,
    /// The file's fingerprint, so a rewritten copy renders anew.
    pub token: String,
}

/// Find copy `uuid` of this light. Not found when the copy belongs to
/// another light, when the light has no guid, or when no file of its name
/// and size is under the image roots.
pub(crate) fn resolve_copy(
    ctx: &DatabaseContext,
    image: &crate::models::AcquiredImage,
    uuid: &str,
) -> Result<ResolvedCopy, AppError> {
    let guid = image.guid.as_deref().ok_or(AppError::NotFound)?;
    let record = {
        let connection = ctx.db();
        let connection = connection.lock().map_err(AppError::db)?;
        crate::frame_derivatives::record_by_uuid(&connection, uuid)
            .map_err(|error| AppError::InternalError(format!("reading copy: {error:#}")))?
    }
    .filter(|record| record.acquired_image_guid == guid)
    .ok_or(AppError::NotFound)?;
    let tree = ctx
        .get_directory_tree()
        .map_err(|error| AppError::InternalError(format!("listing image folders: {error:#}")))?;
    let path = tree
        .find_file(&record.file_name)
        .and_then(|candidates| crate::frame_derivatives::resolve_record_path(&record, candidates))
        .ok_or(AppError::NotFound)?;
    let token = source_file_cache_token(&path)
        .ok_or_else(|| AppError::Conflict("The copy is not ready".to_string()))?;
    Ok(ResolvedCopy {
        record,
        path,
        token,
    })
}

pub(crate) async fn resolve_copy_async(
    ctx: &Arc<DatabaseContext>,
    image: &crate::models::AcquiredImage,
    uuid: Option<&str>,
) -> Result<Option<ResolvedCopy>, AppError> {
    let Some(uuid) = uuid else {
        return Ok(None);
    };
    let ctx = Arc::clone(ctx);
    let image = image.clone();
    let uuid = uuid.to_string();
    tokio::task::spawn_blocking(move || resolve_copy(&ctx, &image, &uuid).map(Some))
        .await
        .map_err(|error| AppError::InternalError(format!("copy lookup failed: {error}")))?
}

/// A rendered artifact of a copy lives beside the light's own under a key
/// that names the copy and its file fingerprint, so the light's keys stay
/// where they are and a rewritten copy renders anew.
pub(crate) fn with_copy(key: String, copy: Option<&ResolvedCopy>) -> String {
    match copy {
        Some(copy) => format!("{key}_copy_{}_{}", copy.record.derivative_uuid, copy.token),
        None => key,
    }
}

/// The durable upload mapping is part of rendered-artifact identity. A worker
/// that started before a remap keeps writing its old key, while new requests
/// immediately address the new mapping's key.
pub(crate) fn rendered_artifact_mapping_revision(
    ctx: &DatabaseContext,
    image: &crate::models::AcquiredImage,
) -> Result<Option<String>, AppError> {
    use crate::server::remote_upload::{resolve_mapped_light_file, MappedLightFile};

    let mapping = {
        let connection = ctx.db();
        let connection = connection.lock().map_err(AppError::db)?;
        resolve_mapped_light_file(&connection, &ctx.image_dir_paths, image)?
    };
    match mapping {
        MappedLightFile::Absent => Ok(None),
        MappedLightFile::Invalid => Err(AppError::Conflict(
            "remote image provenance no longer matches this scheduler row".into(),
        )),
        MappedLightFile::Missing { artifact_revision }
        | MappedLightFile::Ready {
            artifact_revision, ..
        } => Ok(Some(artifact_revision)),
    }
}

/// Where an artifact lives, in the format new ones are written in, creating
/// the folder for `category` (`"previews"` or `"annotated"`).
///
/// The extension differs per format, so a PNG cache and a JPEG cache coexist:
/// changing the setting misses and regenerates rather than serving one as the
/// other, and changing it back finds the originals still valid.
pub(crate) fn artifact_cache_path(
    ctx: &DatabaseContext,
    category: &str,
    key: &str,
    encoding: crate::preview_format::PreviewEncoding,
) -> Result<PathBuf, AppError> {
    let cm = ctx.cache();
    cm.ensure_category_dir(category)
        .map_err(|e| AppError::InternalError(format!("Failed to create cache directory: {}", e)))?;
    Ok(cm.get_cached_path(category, key, encoding.extension()))
}

/// Serve a cached image, labelled as whatever it was written as rather than as
/// whatever the setting says now.
pub(crate) async fn serve_cached_png(
    cache_path: &std::path::Path,
    request_headers: &HeaderMap,
) -> Result<Response, AppError> {
    // The cache culls least recently used previews first when its volume
    // fills, so a preview someone looks at is marked as used.
    crate::server::cache_budget::note_served_soon(cache_path);
    let metadata = tokio::fs::metadata(cache_path)
        .await
        .map_err(|_| AppError::InternalError("Failed to read cache".to_string()))?;
    let mut etag_hash = Sha256::new();
    etag_hash.update(cache_path.to_string_lossy().as_bytes());
    etag_hash.update(metadata.len().to_le_bytes());
    if let Ok(modified) = metadata.modified()
        && let Ok(elapsed) = modified.duration_since(std::time::UNIX_EPOCH)
    {
        etag_hash.update(elapsed.as_secs().to_le_bytes());
        etag_hash.update(elapsed.subsec_nanos().to_le_bytes());
    }
    let digest = etag_hash.finalize();
    let mut etag = String::with_capacity(26);
    etag.push('"');
    for byte in digest.iter().take(12) {
        let _ = write!(&mut etag, "{byte:02x}");
    }
    etag.push('"');
    let not_modified = request_headers
        .get(IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|values| {
            values.split(',').any(|value| {
                let value = value.trim();
                value == etag || value.strip_prefix("W/") == Some(etag.as_str())
            })
        });

    let mut response = if not_modified {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let buffer = tokio::fs::read(cache_path)
            .await
            .map_err(|_| AppError::InternalError("Failed to read cache".to_string()))?;
        (
            StatusCode::OK,
            [(
                CONTENT_TYPE,
                crate::preview_format::PreviewFormat::of_path(cache_path).content_type(),
            )],
            buffer,
        )
            .into_response()
    };
    // The URL names a scheduler row, not the current upload mapping. Require
    // revalidation, then let unchanged artifacts complete with a bodyless 304.
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response.headers_mut().insert(
        ETAG,
        HeaderValue::from_str(&etag)
            .map_err(|_| AppError::InternalError("Invalid cache ETag".to_string()))?,
    );
    Ok(response)
}

pub(crate) async fn write_cache_atomic(path: &FsPath, contents: &[u8]) -> std::io::Result<()> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("cache");
    let temporary =
        path.with_extension(format!("{extension}.tmp.{}", uuid::Uuid::new_v4().simple()));
    if let Err(error) = tokio::fs::write(&temporary, contents).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(error);
    }
    if let Err(error) = tokio::fs::rename(&temporary, path).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        if !path.is_file() {
            return Err(error);
        }
    }
    Ok(())
}

pub(crate) fn tracked_cache_matches_source(
    state: &AppState,
    cache_path: &FsPath,
    source_path: &FsPath,
) -> Result<bool, AppError> {
    if !cache_path.is_file() {
        return Ok(false);
    }
    if state
        .image_previews
        .queue
        .cached_source_matches(cache_path, source_path)
    {
        return Ok(true);
    }
    if let Err(error) = std::fs::remove_file(cache_path) {
        tracing::warn!(
            "Could not invalidate a preview whose delayed source changed: {}",
            error
        );
        return Err(AppError::InternalError(
            "Cached preview could not be refreshed".to_string(),
        ));
    }
    state
        .image_previews
        .queue
        .forget_completed_source(cache_path);
    Ok(false)
}

/// The immediate "not ready — poll for it" response on a cache miss. `<img>`
/// treats the non-image body as an error and the frontend then batch-polls the
/// generation-status endpoint.
pub(crate) fn generating_response() -> Response {
    (
        StatusCode::ACCEPTED,
        [(CACHE_CONTROL, "no-store")],
        Json(ApiResponse::success(
            crate::server::preview_queue::GenerationStatus {
                state: crate::server::preview_queue::GenerationState::Generating,
                error: None,
            },
        )),
    )
        .into_response()
}

/// A token for the file at `path`: its resolved path, size and
/// modification time, so a rewritten file misses the cache.
pub(crate) fn source_file_cache_token(path: &FsPath) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(
        std::fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .as_bytes(),
    );
    hasher.update([0]);
    hasher.update(metadata.len().to_le_bytes());
    if let Ok(modified) = metadata.modified()
        && let Ok(since_epoch) = modified.duration_since(std::time::UNIX_EPOCH)
    {
        hasher.update(since_epoch.as_nanos().to_le_bytes());
    }
    Some(finish_cache_token(hasher))
}
