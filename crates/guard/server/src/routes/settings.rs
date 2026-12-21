//! Server settings and processing setups.

use crate::*;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .merge(psf_guard_settings::routes::<AppState>())
        .route(
            "/settings/calibration",
            get(psf_guard_calibration::settings::get_calibration_settings::<AppState>)
                .put(psf_guard_calibration::settings::update_calibration_settings::<AppState>),
        )
        .route(
            "/settings/calibration/rigs/{rig_uuid}",
            put(psf_guard_calibration::settings::update_rig_calibration_settings::<AppState>)
                .delete(
                    psf_guard_calibration::settings::delete_rig_calibration_settings::<AppState>,
                ),
        )
        .route(
            "/settings/calibration/rigs/{rig_uuid}/overscan",
            put(psf_guard_calibration::settings::update_rig_overscan::<AppState>)
                .delete(psf_guard_calibration::settings::delete_rig_overscan::<AppState>),
        )
        .route(
            "/settings/calibration/rigs/{rig_uuid}/filters",
            put(psf_guard_calibration::settings::update_rig_filters::<AppState>),
        )
        .route(
            "/settings/processing",
            get(settings::processing_settings::get).put(settings::processing_settings::update),
        )
        .route(
            "/settings/alerts",
            get(crate::handlers::alert_routes::get_alert_settings)
                .put(crate::handlers::alert_routes::update_alert_settings),
        )
        .route(
            "/settings/alerts/test",
            axum::routing::post(crate::handlers::alert_routes::send_test_alert),
        )
        .route(
            "/settings/alerts/pair",
            axum::routing::post(crate::handlers::alert_routes::pair_alert_destination),
        )
        .route(
            "/settings/astrobin",
            get(astrobin_export::get_astrobin_settings)
                .put(astrobin_export::update_astrobin_settings),
        )
        .route(
            "/settings/pixinsight",
            get(psf_guard_stack_preview::wbpp_run::get_pixinsight_settings)
                .put(psf_guard_stack_preview::wbpp_run::update_pixinsight_settings),
        )
        .route(
            "/settings/noise-model",
            put(psf_guard_installs::noise_model::update_settings::<AppState>),
        )
        .route(
            "/settings/sky-maps",
            put(psf_guard_installs::sky_map_admin::update_settings::<AppState>),
        )
}
