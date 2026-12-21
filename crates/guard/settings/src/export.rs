//! The export defaults settings panel: one process-global block in the
//! database registry, shared by every database and both serving modes.
//!
//! GET is open to viewers so the panel and the export dialog can show the
//! current default; PUT lands in `requires_write`. The dialog still offers
//! every layout on each export — this only seeds the choice.

use axum::{extract::State, Json};
use psf_guard_core::host::require_registry_path;
use psf_guard_core::host::ServerSettings;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;
use psf_guard_core::db_registry::{DbRegistry, ExportSettings};
use psf_guard_core::host::update_registry;
use psf_guard_core::wbpp_options::WbppOptions;
use psf_stacking::hosted::ExportLayout;

#[derive(Debug, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "ExportSettings")]
pub struct ExportSettingsResponse {
    /// The layout the export dialog starts from. Never absent: an
    /// unconfigured registry resolves to the standard layout.
    pub default_layout: ExportLayout,
    /// The stacking program settings an export or an in-app run starts
    /// from. Never
    /// absent: an unconfigured registry resolves to the defaults.
    pub wbpp: WbppOptions,
}

#[derive(Debug, Deserialize)]
pub struct UpdateExportSettingsRequest {
    pub default_layout: ExportLayout,
    /// Absent keeps the stored WBPP settings.
    #[serde(default)]
    pub wbpp: Option<WbppOptions>,
}

fn current_response(settings: Option<&ExportSettings>) -> ExportSettingsResponse {
    ExportSettingsResponse {
        default_layout: settings
            .and_then(|settings| settings.default_layout)
            .unwrap_or_default(),
        wbpp: settings
            .and_then(|settings| settings.wbpp.clone())
            .unwrap_or_default(),
    }
}

/// GET /api/settings/export
pub async fn get_export_settings<H: ServerSettings>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<ExportSettingsResponse>>, AppError> {
    // A server without a persistent registry still has a current value: the
    // default. The panel shows it read-only rather than erroring.
    let settings = match require_registry_path(&state) {
        Ok(path) => {
            DbRegistry::load_or_init(&path)
                .map_err(|error| AppError::InternalError(error.to_string()))?
                .export
        }
        Err(_) => None,
    };
    Ok(Json(ApiResponse::success(current_response(
        settings.as_ref(),
    ))))
}

/// PUT /api/settings/export
pub async fn update_export_settings<H: ServerSettings>(
    State(state): State<Arc<H>>,
    Json(request): Json<UpdateExportSettingsRequest>,
) -> Result<Json<ApiResponse<ExportSettingsResponse>>, AppError> {
    let export = update_registry(&state, |registry| {
        // The defaults are what an absent block already means; storing
        // nothing keeps the registry clean for older builds reading the file.
        let wbpp = request
            .wbpp
            .or_else(|| {
                registry
                    .export
                    .as_ref()
                    .and_then(|export| export.wbpp.clone())
            })
            .filter(|wbpp| *wbpp != WbppOptions::default());
        let default_layout = match request.default_layout {
            ExportLayout::Standard => None,
            layout => Some(layout),
        };
        registry.export = if default_layout.is_none() && wbpp.is_none() {
            None
        } else {
            Some(ExportSettings {
                default_layout,
                wbpp,
            })
        };
        Ok(registry.export.clone())
    })
    .await?;
    Ok(Json(ApiResponse::success(current_response(
        export.as_ref(),
    ))))
}
