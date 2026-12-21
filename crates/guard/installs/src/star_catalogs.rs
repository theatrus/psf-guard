//! Checking and installing the star catalogs plate solving uses.

use std::sync::Arc;

use axum::{extract::State, Json};
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;

use crate::InstallHost;

/// Report which Seiza resources are configured and can be opened. Normal
/// capability checks are bounded header/index opens, not exhaustive scans.
pub async fn get_astrometry_capabilities<H: InstallHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<psf_guard_quality::astrometry::AstrometryCapabilities>>, AppError> {
    let astrometry = Arc::clone(state.astrometry());
    let capabilities = tokio::task::spawn_blocking(move || astrometry.capabilities())
        .await
        .map_err(|error| {
            AppError::InternalError(format!("Astrometry capability task failed: {error}"))
        })?;
    Ok(Json(ApiResponse::success(capabilities)))
}

/// Exhaustively validate every configured Seiza catalog. This deliberately
/// runs on the blocking pool and participates in the interactive-work gauge.
pub async fn validate_astrometry_catalogs<H: InstallHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<psf_guard_quality::astrometry::AstrometryValidationReport>>, AppError>
{
    let guard = state.begin_named_interactive_job("a star catalog check");
    let astrometry = Arc::clone(state.astrometry());
    let report = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        astrometry.try_validate_all()
    })
    .await
    .map_err(|error| {
        AppError::InternalError(format!("Astrometry validation task failed: {error}"))
    })?
    .map_err(AppError::BadRequest)?;
    Ok(Json(ApiResponse::success(report)))
}

/// Report the current background Seiza catalog installation.
pub async fn get_astrometry_catalog_install<H: InstallHost>(
    State(state): State<Arc<H>>,
) -> Result<Json<ApiResponse<crate::catalog_install::CatalogInstallStatus>>, AppError> {
    Ok(Json(ApiResponse::success(
        state.installs().catalogs.status(),
    )))
}

/// Download and install one hosted Seiza catalog package. The destination is
/// the server's own configured catalog directory, so it takes no path from
/// the client and an editor may start it. The work continues after the
/// request returns.
pub async fn start_astrometry_catalog_install<H: InstallHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<crate::catalog_install::CatalogInstallRequest>,
) -> Result<Json<ApiResponse<crate::catalog_install::CatalogInstallStatus>>, AppError> {
    use crate::catalog_install::{gaia_dr4_cells, CatalogInstallPreset};
    let output_dir = state.astrometry().catalog_install_dir();
    // Checked before the job starts, so a bad request is refused at once.
    let cells = match request.preset {
        CatalogInstallPreset::GaiaDr4 => Some(
            gaia_dr4_cells(&request.gaia_dr4_cells)
                .map_err(AppError::BadRequest)?
                .to_vec(),
        ),
        _ => None,
    };
    let guard = state.begin_named_interactive_job("a star catalog installation");
    let status = match cells {
        Some(cells) => {
            state
                .installs()
                .catalogs
                .start_gaia_dr4(cells, output_dir, guard, state.shutdown())
        }
        None => state.installs().catalogs.start(
            request.preset,
            output_dir,
            state.astrometry().catalog_one_folder(),
            guard,
            state.shutdown(),
        ),
    };
    Ok(Json(ApiResponse::success(status)))
}

/// The Gaia DR4 sky cells a picture touches, as its calibration report
/// lists them.
#[derive(Debug, serde::Deserialize)]
pub struct GaiaDr4OfferRequest {
    pub cells: Vec<u16>,
}

/// How long the check waits for Seiza's inventory.
const GAIA_DR4_OFFER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// What Seiza publishes of Gaia DR4 for a picture's sky cells, and what
/// of it the server's catalog directory lacks: the size a preview card
/// shows before it installs anything. It reads Seiza's inventory, a small
/// file, over the network.
pub async fn check_gaia_dr4_offer<H: InstallHost>(
    State(state): State<Arc<H>>,
    Json(request): Json<GaiaDr4OfferRequest>,
) -> Result<Json<ApiResponse<crate::catalog_install::GaiaDr4Offer>>, AppError> {
    let cells =
        crate::catalog_install::gaia_dr4_cells(&request.cells).map_err(AppError::BadRequest)?;
    let folder = state.astrometry().catalog_install_dir();
    let offer = tokio::time::timeout(
        GAIA_DR4_OFFER_TIMEOUT,
        crate::catalog_install::gaia_dr4_offer(cells, &folder),
    )
    .await
    .map_err(|_| {
        AppError::InternalError("Seiza's catalog inventory did not answer in time".into())
    })?
    .map_err(|error| {
        AppError::InternalError(format!(
            "Seiza's catalog inventory could not be read: {error}"
        ))
    })?;
    Ok(Json(ApiResponse::success(offer.into())))
}

/// Stop the star catalog installation under way. Files already installed
/// stay. Replies whether one was running.
pub async fn stop_astrometry_catalog_install<H: InstallHost>(
    State(state): State<Arc<H>>,
) -> Json<ApiResponse<bool>> {
    Json(ApiResponse::success(state.installs().catalogs.stop()))
}
