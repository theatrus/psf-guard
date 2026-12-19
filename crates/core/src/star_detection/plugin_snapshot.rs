//! The snapshot of a N.I.N.A. profile's star detection settings that a PSF
//! Guard plugin sends as it captures, and the answer it gets.

use axum::Json;
use psf_guard_api::error::AppError;
use serde::{Deserialize, Serialize};

use super::nina_profile::ProfileSettings;

/// The largest plugin snapshot accepted.
pub const MAX_PLUGIN_BODY_BYTES: usize = 64 * 1024;

/// What a PSF Guard N.I.N.A. plugin sends as it captures with a profile.
/// The Sync plugin sends its catalog's id; the Director plugin's comes from its
/// rig's pairing, so it sends none.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginProfileRequest {
    pub protocol_version: u32,
    /// The registry id of the catalog the Sync plugin is paired with.
    #[serde(default)]
    pub catalog_id: Option<String>,
    pub profile_id: String,
    #[serde(default)]
    pub profile_name: Option<String>,
    /// When the plugin read these settings.
    pub captured_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    pub nina_version: Option<String>,
    /// Hocus Focus's version, such as `4.0.0.21`; absent when it is not
    /// installed.
    #[serde(default)]
    pub hocus_focus_version: Option<String>,
    #[serde(deserialize_with = "super::nina_profile::strict_settings")]
    pub settings: ProfileSettings,
}

#[derive(Debug, Serialize)]
pub struct PluginProfileResponse {
    pub profile_id: String,
    /// False when the profile already had these settings in effect, from
    /// either plugin or an import.
    pub stored: bool,
}

/// A plugin body that does not parse, answered 400 like a snapshot that
/// fails validation, so both plugins hold it until it changes rather than
/// retrying axum's 422.
pub fn plugin_body(
    body: Result<Json<PluginProfileRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<PluginProfileRequest, AppError> {
    body.map(|Json(request)| request)
        .map_err(|rejection| AppError::BadRequest(rejection.body_text()))
}
