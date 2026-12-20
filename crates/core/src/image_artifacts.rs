//! Cached image artifacts: where one is stored, the token that changes with
//! its source file, and serving it with a validator so an unchanged file
//! completes with a bodyless 304.

use axum::{
    http::{
        header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH},
        HeaderMap, HeaderValue, StatusCode,
    },
    response::{IntoResponse, Response},
};
use psf_guard_api::error::AppError;
use psf_stacking::ids::ImageId;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path as FsPath, PathBuf};

use psf_stacking::db::Database;

/// Shared DB lookup for the image handlers: the acquired-image row, the FITS
/// basename (from `metadata.FileName`), and the target name.
pub fn resolve_image_meta(
    catalog: &crate::catalog::Catalog,
    image_id: ImageId,
) -> Result<(psf_stacking::models::AcquiredImage, String, String), AppError> {
    catalog.read_blocking(|conn| image_meta(conn, image_id))
}

/// [`resolve_image_meta`], read on a blocking thread.
pub async fn read_image_meta(
    catalog: &crate::catalog::Catalog,
    image_id: ImageId,
) -> Result<(psf_stacking::models::AcquiredImage, String, String), AppError> {
    catalog.read(move |conn| image_meta(conn, image_id)).await
}

/// Frame `image_id`, the name of its file without folders, and its
/// target's name.
pub fn image_meta(
    conn: &rusqlite::Connection,
    image_id: ImageId,
) -> Result<(psf_stacking::models::AcquiredImage, String, String), AppError> {
    let db = Database::new(conn);

    let image = psf_stacking::db::images::by_ids(&db, &[image_id])
        .map_err(AppError::db)?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound)?;

    let target = psf_stacking::db::targets::by_ids(&db, &[image.target_id])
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

pub fn finish_cache_token(hasher: Sha256) -> String {
    let digest = hasher.finalize();
    let mut token = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        let _ = write!(&mut token, "{byte:02x}");
    }
    token
}

/// Where an artifact lives, in the format new ones are written in, creating
/// the folder for `category` (`"previews"` or `"annotated"`).
///
/// The extension differs per format, so a PNG cache and a JPEG cache coexist:
/// changing the setting misses and regenerates rather than serving one as the
/// other, and changing it back finds the originals still valid.
pub fn artifact_cache_path(
    catalog: &crate::catalog::Catalog,
    category: &str,
    key: &str,
    encoding: crate::preview_format::PreviewEncoding,
) -> Result<PathBuf, AppError> {
    let cm = catalog.cache();
    cm.ensure_category_dir(category)
        .map_err(|e| AppError::InternalError(format!("Failed to create cache directory: {}", e)))?;
    Ok(cm.get_cached_path(category, key, encoding.extension()))
}

/// Serve a cached image, labelled as whatever it was written as rather than as
/// whatever the setting says now.
pub async fn serve_cached_png(
    cache_path: &std::path::Path,
    request_headers: &HeaderMap,
) -> Result<Response, AppError> {
    // The cache culls least recently used previews first when its volume
    // fills, so a preview someone looks at is marked as used.
    crate::cache::note_served_soon(cache_path);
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

/// A token for the file at `path`: its resolved path, size and
/// modification time, so a rewritten file misses the cache.
pub fn source_file_cache_token(path: &FsPath) -> Option<String> {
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

/// The immediate "not ready — poll for it" response on a cache miss. `<img>`
/// treats the non-image body as an error and the frontend then batch-polls the
/// generation-status endpoint.
pub fn generating_response() -> Response {
    (
        StatusCode::ACCEPTED,
        [(CACHE_CONTROL, "no-store")],
        axum::Json(psf_guard_api::response::ApiResponse::success(
            crate::preview_generation::GenerationStatus {
                state: crate::preview_generation::GenerationState::Generating,
                error: None,
            },
        )),
    )
        .into_response()
}
