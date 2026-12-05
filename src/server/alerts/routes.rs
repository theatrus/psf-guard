//! `/api/settings/alerts`: read and save the alerts settings, and send a
//! test message. Only an editor may use them, even to read: a destination's
//! address or token lets whoever holds it post to that channel.

use std::sync::Arc;

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};

use super::{deliver, Alert, AlertSettings, Destination, MAX_BAD_FRAMES, MIN_BAD_FRAMES};
use crate::db_registry::DbRegistry;
use crate::server::api::ApiResponse;
use crate::server::handlers::{require_registry_path, update_registry, AppError};
use crate::server::state::AppState;

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct AlertSettingsResponse {
    pub settings: AlertSettings,
    /// Whether this server keeps settings. A server started without a
    /// registry file cannot save them.
    pub can_save: bool,
    pub min_bad_frames: u32,
    pub max_bad_frames: u32,
}

fn response(settings: AlertSettings, can_save: bool) -> AlertSettingsResponse {
    AlertSettingsResponse {
        settings,
        can_save,
        min_bad_frames: MIN_BAD_FRAMES,
        max_bad_frames: MAX_BAD_FRAMES,
    }
}

/// `GET /api/settings/alerts`
pub async fn get_alert_settings(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<AlertSettingsResponse>>, AppError> {
    let Ok(path) = require_registry_path(&state) else {
        return Ok(Json(ApiResponse::success(response(
            super::current(),
            false,
        ))));
    };
    let stored = DbRegistry::load_or_init(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?
        .alerts
        .unwrap_or_default();
    Ok(Json(ApiResponse::success(response(stored, true))))
}

/// `PUT /api/settings/alerts`: save the settings. Each database's regular
/// look starts when an alert is on.
pub async fn update_alert_settings(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AlertSettings>,
) -> Result<Json<ApiResponse<AlertSettingsResponse>>, AppError> {
    let settings = request.checked().map_err(AppError::BadRequest)?;
    let saved = update_registry(&state, |registry| {
        // Absent means every alert off: store nothing for that, so the
        // registry stays clean for older builds.
        registry.alerts = (settings != AlertSettings::default()).then(|| settings.clone());
        // Under the registry's lock, so two saves cannot leave the server
        // using one and the registry holding the other.
        super::configure(registry.alerts.as_ref());
        Ok(settings)
    })
    .await?;
    super::note_start(&state);
    Ok(Json(ApiResponse::success(response(saved, true))))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TestAlertRequest {
    /// The destination as the form shows it, saved or not.
    pub destination: Destination,
    #[serde(default)]
    pub server_address: Option<String>,
}

/// `POST /api/settings/alerts/test`: send a test message to one
/// destination, and say whether it accepted it.
pub async fn send_test_alert(
    Json(request): Json<TestAlertRequest>,
) -> Result<Json<ApiResponse<deliver::Delivery>>, AppError> {
    let checked = AlertSettings {
        destinations: vec![request.destination],
        server_address: request.server_address,
        ..AlertSettings::default()
    }
    .checked()
    .map_err(AppError::BadRequest)?;
    let destination = &checked.destinations[0];
    let alert = Alert {
        key: super::AlertKey::Test,
        event: "test",
        title: "PSF Guard test message".into(),
        message: format!(
            "This is a test of the {} destination \"{}\". Night alerts will arrive here.",
            destination.kind.label(),
            destination.name
        ),
        database: String::new(),
        target: None,
        filter: None,
        link: checked.server_address.clone(),
        at: super::rfc3339(super::unix_now()),
    };
    Ok(Json(ApiResponse::success(
        deliver::send_one(destination, &alert).await,
    )))
}
