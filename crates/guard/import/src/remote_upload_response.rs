//! How large an image a remote client may upload, and what the server
//! answers: where the image went, and the light or calibration frame it
//! became.

/// The largest frame a remote client may upload, in bytes.
pub const MAX_IMAGE_BYTES: u64 = 512 * 1024 * 1024;
/// The largest upload request body: one frame plus room for its form fields.
pub const MAX_MULTIPART_BYTES: usize = MAX_IMAGE_BYTES as usize + 1024 * 1024;

use psf_stacking::ids::DatabaseId;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct RemoteImageResolution {
    pub image_id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub target_id: i64,
    pub target_name: String,
}

#[derive(Debug, Serialize)]
pub struct RemoteCalibrationResolution {
    pub frame_uuid: String,
    pub rig_uuid: String,
    pub kind: psf_stacking::calibration::CalibrationKind,
}

#[derive(Debug, Serialize)]
pub struct RemoteImageUploadResponse {
    pub database_id: DatabaseId,
    pub filename: String,
    pub bytes: u64,
    pub sha256: String,
    pub already_present: bool,
    pub frame_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<RemoteImageResolution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration: Option<RemoteCalibrationResolution>,
    pub import: crate::commands::import::ImportOutcome,
}
