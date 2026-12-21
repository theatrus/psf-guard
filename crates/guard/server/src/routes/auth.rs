//! Signing in, users, access tokens, PSF Studio connections and a user's preferences.

use crate::*;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .merge(psf_guard_auth::routes::<AppState>())
        .route(
            "/auth/studio/connect",
            post(psf_guard_studio_pictures::connect_routes::connect_route),
        )
        .route(
            "/auth/studio/approve",
            get(psf_guard_studio_pictures::connect_routes::waiting_route)
                .post(psf_guard_studio_pictures::connect_routes::approve_route),
        )
        .route(
            "/auth/studio/ticket",
            post(psf_guard_studio_pictures::connect_routes::ticket_route),
        )
        .route(
            "/auth/studio/token",
            post(psf_guard_studio_pictures::connect_routes::token_route),
        )
        .route(
            "/auth/studio/disconnect",
            post(psf_guard_studio_pictures::connect_routes::disconnect_route),
        )
}
