//! Signing in, users, access tokens, PSF Studio connections and a user's preferences.

use crate::server::*;

/// Routes under `/api`.
pub(super) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/auth/status", get(auth::status))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/studio/connect", post(studio_connect::connect_route))
        .route(
            "/auth/studio/approve",
            get(studio_connect::waiting_route).post(studio_connect::approve_route),
        )
        .route("/auth/studio/ticket", post(studio_connect::ticket_route))
        .route("/auth/studio/token", post(studio_connect::token_route))
        .route(
            "/auth/studio/disconnect",
            post(studio_connect::disconnect_route),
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
            get(user_preferences::get_preferences)
                .patch(user_preferences::patch_preferences)
                .put(user_preferences::put_preferences)
                .layer(DefaultBodyLimit::max(
                    psf_guard_core::user_preferences::MAX_REQUEST_BYTES,
                )),
        )
}
