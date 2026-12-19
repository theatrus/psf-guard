//! What the server answers a remote client that uploaded an image: where it
//! went, and the light or calibration frame it became.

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
    pub kind: crate::calibration::CalibrationKind,
}

#[derive(Debug, Serialize)]
pub struct RemoteImageUploadResponse {
    pub database_id: String,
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
