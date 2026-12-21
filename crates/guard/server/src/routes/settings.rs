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
            "/settings/alerts",
            get(psf_guard_catalog::alert_settings::get_alert_settings::<AppState>)
                .put(psf_guard_catalog::alert_settings::update_alert_settings::<AppState>),
        )
        .route(
            "/settings/alerts/test",
            axum::routing::post(psf_guard_catalog::alert_settings::send_test_alert::<AppState>),
        )
        .route(
            "/settings/alerts/pair",
            axum::routing::post(
                psf_guard_catalog::alert_settings::pair_alert_destination::<AppState>,
            ),
        )
        .route(
            "/settings/astrobin",
            get(psf_guard_catalog::routes::astrobin::get_astrobin_settings::<AppState>)
                .put(psf_guard_catalog::routes::astrobin::update_astrobin_settings::<AppState>),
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
