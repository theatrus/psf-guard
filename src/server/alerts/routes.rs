//! `/api/settings/alerts`: read and save the alerts settings, send a test
//! message, and pair a Chatstronomy destination. Only an editor may use them,
//! even to read: a destination's address or token lets whoever holds it post
//! to that channel. A Chatstronomy pairing's credential never leaves the
//! server.

use psf_guard_core::host::require_registry_path;
use std::sync::Arc;

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};

use super::{
    deliver, Alert, AlertSettings, Destination, MAX_BAD_FRAMES, MAX_MINUTES_BEFORE_DUSK,
    MIN_BAD_FRAMES,
};
use crate::server::registry_edits::update_registry;
use crate::server::state::AppState;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::db_registry::DbRegistry;

#[derive(Debug, Serialize, schemars::JsonSchema, ts_rs::TS)]
pub struct AlertSettingsResponse {
    pub settings: AlertSettings,
    /// Whether this server keeps settings. A server started without a
    /// registry file cannot save them.
    pub can_save: bool,
    pub min_bad_frames: u32,
    pub max_bad_frames: u32,
    /// The longest before dusk tonight's plan can be sent, in minutes.
    pub max_minutes_before_dusk: u32,
    /// The ids of the Chatstronomy destinations paired with their Hub.
    pub paired: Vec<String>,
}

pub(super) fn response(mut settings: AlertSettings, can_save: bool) -> AlertSettingsResponse {
    let mut paired = Vec::new();
    for destination in &mut settings.destinations {
        if destination.pairing.take().is_some() {
            paired.push(destination.id.clone());
        }
    }
    AlertSettingsResponse {
        settings,
        can_save,
        min_bad_frames: MIN_BAD_FRAMES,
        max_bad_frames: MAX_BAD_FRAMES,
        max_minutes_before_dusk: MAX_MINUTES_BEFORE_DUSK,
        paired,
    }
}

/// The saved alerts settings, pairings included.
fn stored(state: &AppState) -> Result<AlertSettings, AppError> {
    let path = require_registry_path(state)?;
    Ok(DbRegistry::load_or_init(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?
        .alerts
        .unwrap_or_default())
}

/// `GET /api/settings/alerts`
pub async fn get_alert_settings(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<AlertSettingsResponse>>, AppError> {
    if require_registry_path(&state).is_err() {
        return Ok(Json(ApiResponse::success(response(
            super::current(),
            false,
        ))));
    }
    Ok(Json(ApiResponse::success(response(stored(&state)?, true))))
}

/// `PUT /api/settings/alerts`: save the settings. Each database's regular
/// look starts when an alert is on.
pub async fn update_alert_settings(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AlertSettings>,
) -> Result<Json<ApiResponse<AlertSettingsResponse>>, AppError> {
    let mut settings = request.checked().map_err(AppError::BadRequest)?;
    let saved = update_registry(&state, |registry| {
        // The browser never holds a pairing: keep each one the registry has
        // for the same destination and Hub.
        settings.keep_pairings(registry.alerts.as_ref());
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
pub struct PairAlertRequest {
    /// A saved Chatstronomy destination.
    pub destination_id: String,
    /// The one-time code from the Hub, `csdp_…`.
    pub code: String,
}

/// `POST /api/settings/alerts/pair`: pair a saved Chatstronomy destination
/// with its Hub, and keep the credential the Hub returns.
pub async fn pair_alert_destination(
    State(state): State<Arc<AppState>>,
    Json(request): Json<PairAlertRequest>,
) -> Result<Json<ApiResponse<AlertSettingsResponse>>, AppError> {
    let saved = stored(&state)?;
    let Some(destination) = saved
        .destinations
        .iter()
        .find(|destination| destination.id == request.destination_id)
        .filter(|destination| destination.kind == super::DestinationKind::Chatstronomy)
        .cloned()
    else {
        return Err(AppError::BadRequest(
            "Save the Chatstronomy destination, then pair it.".into(),
        ));
    };
    // A PSF Guard keeps its installation ID when it pairs again.
    let installation_id = destination
        .pairing
        .as_ref()
        .map(|pairing| pairing.installation_id)
        .unwrap_or_else(uuid::Uuid::new_v4);
    let pairing = super::chatstronomy::pair(
        &deliver::client(),
        &destination,
        &request.code,
        installation_id,
    )
    .await
    .map_err(|error| AppError::BadRequest(format!("{}: {error}", destination.name)))?;
    let saved = update_registry(&state, |registry| {
        let mut settings = registry.alerts.clone().unwrap_or_default();
        let Some(entry) = settings.destinations.iter_mut().find(|entry| {
            entry.id == destination.id
                && entry.kind == destination.kind
                && entry.url == destination.url
        }) else {
            return Err(AppError::Conflict(
                "The destination changed while it was being paired. Pair it again.".into(),
            ));
        };
        entry.pairing = Some(pairing);
        registry.alerts = Some(settings.clone());
        super::configure(registry.alerts.as_ref());
        Ok(settings)
    })
    .await?;
    tracing::info!(destination = %destination.name, "Alerts destination paired with its Chatstronomy Hub");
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
    State(state): State<Arc<AppState>>,
    Json(request): Json<TestAlertRequest>,
) -> Result<Json<ApiResponse<psf_guard_core::alert_message::Delivery>>, AppError> {
    let mut checked = AlertSettings {
        destinations: vec![request.destination],
        server_address: request.server_address,
        ..AlertSettings::default()
    }
    .checked()
    .map_err(AppError::BadRequest)?;
    // A Chatstronomy test uses the saved pairing for the same Hub.
    let saved = stored(&state).ok().or_else(|| Some(super::current()));
    checked.keep_pairings(saved.as_ref());
    let destination = &checked.destinations[0];
    let alert = Alert {
        key: super::AlertKey::Test,
        profile_id: None,
        preview: None,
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
