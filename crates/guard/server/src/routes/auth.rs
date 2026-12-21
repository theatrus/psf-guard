//! Signing in, users, access tokens, PSF Studio connections and a user's preferences.

use crate::*;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/auth/status", get(psf_guard_auth::status::<AppState>))
        .route("/auth/login", post(psf_guard_auth::login::<AppState>))
        .route("/auth/logout", post(psf_guard_auth::logout::<AppState>))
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
        .route(
            "/auth/users",
            get(user_admin::list_users).post(user_admin::create_user),
        )
        .route(
            "/auth/users/{username}",
            put(user_admin::update_user).delete(user_admin::remove_user),
        )
        .route(
            "/auth/tokens",
            get(user_admin::list_tokens).post(user_admin::create_token),
        )
        .route("/auth/tokens/{id}", delete(user_admin::revoke_token))
        .route(
            "/me/preferences",
            get(settings::user_preferences::get_preferences)
                .patch(settings::user_preferences::patch_preferences)
                .put(settings::user_preferences::put_preferences)
                .layer(DefaultBodyLimit::max(
                    psf_guard_core::user_preferences::MAX_REQUEST_BYTES,
                )),
        )
}
