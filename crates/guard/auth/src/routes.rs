//! The routes under `/api` for signing in, managing users and tokens, and a
//! user's view preferences.

use std::sync::Arc;

use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, post, put},
    Router,
};

use crate::{preferences, users, AuthHost};

/// Routes under `/api`.
pub fn routes<H: AuthHost>() -> Router<Arc<H>> {
    Router::new()
        .route("/auth/status", get(crate::status::<H>))
        .route("/auth/login", post(crate::login::<H>))
        .route("/auth/logout", post(crate::logout::<H>))
        .route(
            "/auth/users",
            get(users::list_users::<H>).post(users::create_user::<H>),
        )
        .route(
            "/auth/users/{username}",
            put(users::update_user::<H>).delete(users::remove_user::<H>),
        )
        .route(
            "/auth/tokens",
            get(users::list_tokens::<H>).post(users::create_token::<H>),
        )
        .route("/auth/tokens/{id}", delete(users::revoke_token::<H>))
        .route(
            "/me/preferences",
            get(preferences::get_preferences::<H>)
                .patch(preferences::patch_preferences::<H>)
                .put(preferences::put_preferences::<H>)
                .layer(DefaultBodyLimit::max(
                    psf_guard_core::user_preferences::MAX_REQUEST_BYTES,
                )),
        )
}
