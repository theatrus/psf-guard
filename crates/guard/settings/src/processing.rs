//! Shared processing defaults and explicit database overrides. Legacy
//! registrations retain their choices; newly added databases inherit.
use axum::{extract::State, Json};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::db_registry::{DbRegistry, ProcessingDefaults, ProcessingOverrides};
use psf_guard_core::host::require_registry_path;
use psf_guard_core::host::ServerSettings;
use psf_stacking::ids::DatabaseId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The server the processing settings apply to.
pub trait ProcessingHost: ServerSettings {
    /// Sets the open catalog `id`'s processing switches to `choices`, and
    /// starts quality work on new frames when analysis has just turned on.
    /// Does nothing when catalog `id` is not open.
    fn apply_processing(self: &Arc<Self>, id: &DatabaseId, choices: ProcessingDefaults);
}

#[derive(Serialize)]
pub struct DatabaseProcessing {
    id: DatabaseId,
    name: String,
    overrides: ProcessingOverrides,
    effective: ProcessingDefaults,
}
#[derive(Serialize)]
pub struct ProcessingSettings {
    defaults: ProcessingDefaults,
    databases: Vec<DatabaseProcessing>,
}
fn snapshot(registry: &DbRegistry) -> ProcessingSettings {
    ProcessingSettings {
        defaults: registry.processing_defaults,
        databases: registry
            .databases
            .iter()
            .map(|entry| DatabaseProcessing {
                id: entry.id.clone(),
                name: entry.name.clone(),
                overrides: entry.processing_overrides(),
                effective: ProcessingDefaults {
                    analyze_new_frames: entry.analyze_new_frames,
                    pair_calibrated_copies: entry.pair_calibrated_copies,
                    scan_calibrated_copies: entry.scan_calibrated_copies,
                },
            })
            .collect(),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateProcessing {
    /// Absent edits shared defaults; present edits only this registration.
    pub database_id: Option<DatabaseId>,
    /// Only included fields change. JSON null restores inheritance.
    pub values: std::collections::BTreeMap<String, Option<bool>>,
}
pub async fn get<H: ProcessingHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<ProcessingSettings>>, AppError> {
    let registry = match state.registry_path() {
        Some(path) => DbRegistry::load_or_init(&path)
            .map_err(|error| AppError::InternalError(error.to_string()))?,
        None => DbRegistry::default(),
    };
    Ok(Json(ApiResponse::success(snapshot(&registry))))
}
pub async fn update<H: ProcessingHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<UpdateProcessing>,
) -> Result<Json<ApiResponse<ProcessingSettings>>, AppError> {
    Ok(Json(ApiResponse::success(save(&state, request).await?)))
}
/// Saves `request` to the registry and applies the result to every open
/// catalog. Database management must be allowed.
pub async fn save<H: ProcessingHost>(
    state: &Arc<H>,
    request: UpdateProcessing,
) -> Result<ProcessingSettings, AppError> {
    state.require_database_management()?;
    let path = require_registry_path(&**state)?;
    let _guard = state.registry_lock().lock().await;
    let mut registry = DbRegistry::load_or_init(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    for key in request.values.keys() {
        if !matches!(
            key.as_str(),
            "analyze_new_frames" | "pair_calibrated_copies" | "scan_calibrated_copies"
        ) {
            return Err(AppError::BadRequest(format!(
                "Unknown processing setting: {key}"
            )));
        }
    }
    if let Some(id) = &request.database_id {
        let entry = registry
            .databases
            .iter_mut()
            .find(|entry| &entry.id == id)
            .ok_or(AppError::NotFound)?;
        let mut own = entry.processing_overrides();
        for (key, value) in request.values {
            match key.as_str() {
                "analyze_new_frames" => own.analyze_new_frames = value,
                "pair_calibrated_copies" => own.pair_calibrated_copies = value,
                "scan_calibrated_copies" => own.scan_calibrated_copies = value,
                _ => unreachable!(),
            }
        }
        entry.processing_overrides = Some(own);
    } else {
        for (key, value) in request.values {
            let value = value.ok_or_else(|| {
                AppError::BadRequest("A shared default must be on or off.".into())
            })?;
            match key.as_str() {
                "analyze_new_frames" => registry.processing_defaults.analyze_new_frames = value,
                "pair_calibrated_copies" => {
                    registry.processing_defaults.pair_calibrated_copies = value
                }
                "scan_calibrated_copies" => {
                    registry.processing_defaults.scan_calibrated_copies = value
                }
                _ => unreachable!(),
            }
        }
    }
    for entry in &mut registry.databases {
        entry.resolve_processing(registry.processing_defaults);
    }
    registry
        .save(&path)
        .map_err(|error| AppError::InternalError(error.to_string()))?;
    // Publish under the same write lock as persistence so a concurrent save
    // cannot leave live settings older than the saved registry.
    for entry in &registry.databases {
        state.apply_processing(
            &entry.id,
            ProcessingDefaults {
                analyze_new_frames: entry.analyze_new_frames,
                pair_calibrated_copies: entry.pair_calibrated_copies,
                scan_calibrated_copies: entry.scan_calibrated_copies,
            },
        );
    }
    Ok(snapshot(&registry))
}
