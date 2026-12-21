//! Astrometry catalogs, sky maps, comets and the tools the server can install.

use crate::*;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/comets", get(databases::comets::search_comets))
        .route(
            "/astrometry/capabilities",
            get(handlers::get_astrometry_capabilities),
        )
        .route(
            "/tools/rc-astro",
            get(psf_guard_stack_preview::rc_astro::get_rc_astro_capabilities),
        )
        .route(
            "/tools/processing",
            get(psf_guard_stack_preview::rc_astro::get_rc_astro_capabilities),
        )
        .route(
            "/tools/noise-model/download",
            post(psf_guard_installs::noise_model::start_download::<AppState>),
        )
        .route(
            "/tools/noise-model/download/stop",
            post(psf_guard_installs::noise_model::stop_download::<AppState>),
        )
        .route(
            "/sky-maps",
            get(psf_guard_installs::sky_map_admin::get_view::<AppState>),
        )
        .route(
            "/sky-maps/install",
            post(psf_guard_installs::sky_map_admin::start_install::<AppState>),
        )
        .route(
            "/sky-maps/install/stop",
            post(psf_guard_installs::sky_map_admin::stop_install::<AppState>),
        )
        .route(
            "/sky-maps/installed/{folder}",
            delete(psf_guard_installs::sky_map_admin::remove_map::<AppState>),
        )
        .route(
            "/sky-maps/installed/{folder}/move",
            post(psf_guard_installs::sky_map_admin::move_map::<AppState>),
        )
        .route(
            "/astrometry/catalogs/validate",
            post(handlers::validate_astrometry_catalogs),
        )
        .route(
            "/astrometry/catalogs/install",
            get(handlers::get_astrometry_catalog_install)
                .post(handlers::start_astrometry_catalog_install),
        )
        .route(
            "/astrometry/catalogs/install/stop",
            post(handlers::stop_astrometry_catalog_install),
        )
        .route(
            "/astrometry/catalogs/gaia-dr4/offer",
            post(handlers::check_gaia_dr4_offer),
        )
        // The catalog and model files, for a linked PSF Studio: read in
        // place on this computer, downloaded on another.
        .route(
            "/astrometry/catalogs/files",
            get(psf_guard_installs::catalog_files::list::<AppState>),
        )
        .route(
            "/astrometry/catalogs/files/{*key}",
            get(psf_guard_installs::catalog_files::download::<AppState>),
        )
}
