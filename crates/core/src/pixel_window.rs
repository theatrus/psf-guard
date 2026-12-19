//! Small rectangles of an image file's samples, for the image viewers'
//! pointer readout. Only the rectangle's rows are read from the file, so a
//! readout over a stack of several gigabytes reads a few kilobytes a tile
//! and holds nothing once it answers.
//!
//! Each route that downloads a linear FITS has a `…/window` route beside it
//! that resolves the same file; frames have `/images/{id}/window`.

use std::path::PathBuf;

use axum::Json;
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;

/// The largest edge of a window. The readout asks for 64-pixel tiles.
pub const MAX_WINDOW_EDGE: usize = 256;

/// The rectangle a window route reads, in the file's pixels counted from 0
/// at its first stored row. The route's other parameters, such as `v` or
/// `copy`, are read beside it.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct WindowQuery {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// The samples of the part of a window that lies on the image.
#[derive(Debug, Serialize)]
pub struct PixelWindowResponse {
    pub image_width: usize,
    pub image_height: usize,
    pub planes: usize,
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    /// Little-endian f32 samples, base64: plane by plane, then row by row.
    /// Not-a-number marks a blank sample.
    pub values: String,
}

impl From<seiza_image_io::ImageWindow> for PixelWindowResponse {
    fn from(window: seiza_image_io::ImageWindow) -> Self {
        let bytes: Vec<u8> = window
            .values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        Self {
            image_width: window.image_width,
            image_height: window.image_height,
            planes: window.planes,
            x: window.x,
            y: window.y,
            width: window.width,
            height: window.height,
            values: base64::engine::general_purpose::STANDARD.encode(bytes),
        }
    }
}

/// Read a window of the image file at `path`, off the async runtime.
pub async fn read(
    path: PathBuf,
    query: WindowQuery,
) -> Result<Json<ApiResponse<PixelWindowResponse>>, AppError> {
    let edge = 1..=MAX_WINDOW_EDGE;
    if !edge.contains(&query.width) || !edge.contains(&query.height) {
        return Err(AppError::BadRequest(format!(
            "A pixel window is 1 to {MAX_WINDOW_EDGE} pixels on each side"
        )));
    }
    let window = tokio::task::spawn_blocking(move || {
        if !path.is_file() {
            return Err(AppError::NotFound);
        }
        psf_studio_core::image_io::read_window(&path, query.x, query.y, query.width, query.height)
            .map_err(|error| {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                AppError::InternalError(format!(
                    "Pixel values could not be read from {name}: {}",
                    error.cause()
                ))
            })
    })
    .await
    .map_err(|_| AppError::InternalError("Reading pixel values stopped".into()))??;
    Ok(Json(ApiResponse::success(window.into())))
}
