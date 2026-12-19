//! Connecting PSF Studio to this server: a short code approved in the
//! browser, or a one-time ticket from **Open in PSF-Studio**, traded for a
//! Studio token.
//!
//! 1. Studio starts a connect at `POST /api/auth/studio/connect` and gets a
//!    secret connect id and a short user code.
//! 2. The person opens the **Connect PSF Studio** page, signed in, checks
//!    the code and allows it at `POST /api/auth/studio/approve`.
//! 3. Studio asks `POST /api/auth/studio/token` with the connect id until
//!    the answer is approved, denied or expired. The approved answer
//!    carries the token, once.
//!
//! A ticket, which a signed-in person's click mints, stands for an approval:
//! Studio trades it at the same token endpoint.
//!
//! The token is minted when Studio collects it, so the server never holds a
//! token's secret. Pending connects and tickets live in memory: a restart
//! means starting the connect again.

use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::{Deserialize, Serialize};

use psf_guard_api::response::ApiResponse;
use psf_guard_core::auth_registry::{unix_now, AuthRegistry, TokenScope};

use crate::server::registry_edits::require_registry_path;
use crate::server::state::AppState;
use psf_guard_api::access::RequestAccess;
use psf_guard_api::error::AppError;
use psf_guard_core::auth_registry::AccessRole;
use psf_guard_studio_pictures::connects::{
    client_name, normal_code, Decision, Trade, POLL_SECONDS, STUDIO_TOKEN_DAYS,
};

/// The signed-in browser user a request comes from, or why it is refused.
fn session_user(state: &AppState, access: &RequestAccess) -> Result<String, AppError> {
    if state.access.server_auth().is_none() {
        return Err(AppError::BadRequest(
            "This server has no sign-in, so PSF Studio connects without a code".to_string(),
        ));
    }
    if access.api_token {
        return Err(AppError::Forbidden(
            "Sign in with a browser to connect PSF Studio".to_string(),
        ));
    }
    access
        .username
        .clone()
        .ok_or_else(|| AppError::Forbidden("Sign in to connect PSF Studio".to_string()))
}

fn too_many() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(axum::http::header::RETRY_AFTER, "1")],
        Json(ApiResponse::<()>::error(
            "Too many attempts; wait a moment and try again".to_string(),
        )),
    )
        .into_response()
}

#[derive(Debug, Default, Deserialize)]
pub struct ConnectRequest {
    #[serde(default)]
    pub client_name: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ConnectStarted {
    /// The secret Studio trades for the token. Only Studio sees it.
    pub connect_id: String,
    /// The code the person checks on the approval page.
    pub user_code: String,
    /// The approval page, from the server's root.
    pub approve_path: String,
    pub expires_at: i64,
    pub poll_seconds: u64,
}

/// `POST /api/auth/studio/connect`, open without sign-in.
pub async fn connect_route(
    State(state): State<Arc<AppState>>,
    Json(request): Json<ConnectRequest>,
) -> Response {
    if state.access.server_auth().is_none() {
        return AppError::BadRequest(
            "This server has no sign-in, so PSF Studio connects without a code".to_string(),
        )
        .into_response();
    }
    let name = client_name(request.client_name.as_deref());
    let started = if state.studio.connects.claim_start() {
        state.studio.connects.start(name.clone(), unix_now())
    } else {
        None
    };
    let Some((connect_id, user_code, expires_at)) = started else {
        return too_many();
    };
    tracing::info!("PSF Studio on {name} started a connect");
    Json(ApiResponse::success(ConnectStarted {
        approve_path: format!("/#/studio-connect?code={user_code}"),
        connect_id,
        user_code,
        expires_at,
        poll_seconds: POLL_SECONDS,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct CodeQuery {
    pub code: String,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "StudioConnectWaiting")]
pub struct WaitingConnect {
    pub user_code: String,
    pub client_name: String,
    pub expires_at: i64,
    /// Whether a Studio connection of this account may save documents.
    pub saves_documents: bool,
}

/// `GET /api/auth/studio/approve?code=…`: the approval page's details for
/// a waiting code, for a signed-in person.
pub async fn waiting_route(
    State(state): State<Arc<AppState>>,
    Extension(access): Extension<RequestAccess>,
    Query(query): Query<CodeQuery>,
) -> Response {
    if let Err(error) = session_user(&state, &access) {
        return error.into_response();
    }
    match state.studio.connects.waiting(&query.code, unix_now()) {
        Some((client_name, expires_at)) => Json(ApiResponse::success(WaitingConnect {
            user_code: normal_code(&query.code),
            client_name,
            expires_at,
            saves_documents: access.role == AccessRole::ReadWrite,
        }))
        .into_response(),
        None => AppError::NotFoundMessage(
            "No PSF Studio is waiting with this code. It may have expired: start the \
             connection again in PSF Studio."
                .to_string(),
        )
        .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct ApproveRequest {
    pub code: String,
    pub allow: bool,
}

#[derive(Debug, Serialize)]
pub struct Approved {
    pub client_name: String,
    pub allowed: bool,
}

/// `POST /api/auth/studio/approve`: allow or deny a waiting code, for a
/// signed-in person.
pub async fn approve_route(
    State(state): State<Arc<AppState>>,
    Extension(access): Extension<RequestAccess>,
    Json(request): Json<ApproveRequest>,
) -> Response {
    let username = match session_user(&state, &access) {
        Ok(username) => username,
        Err(error) => return error.into_response(),
    };
    let decision = if request.allow {
        Decision::Allowed(username.clone())
    } else {
        Decision::Denied
    };
    match state
        .studio
        .connects
        .decide(&request.code, decision, unix_now())
    {
        Some(client_name) => {
            tracing::info!(
                "{username} {} PSF Studio on {client_name}",
                if request.allow { "allowed" } else { "denied" }
            );
            Json(ApiResponse::success(Approved {
                client_name,
                allowed: request.allow,
            }))
            .into_response()
        }
        None => {
            // A wrong code spends a sign-in attempt, so codes cannot be
            // guessed quickly.
            if let Some(auth) = state.access.server_auth()
                && !auth.claim_login_slot()
            {
                return too_many();
            }
            AppError::NotFoundMessage(
                "No PSF Studio is waiting with this code. Check the code PSF Studio shows."
                    .to_string(),
            )
            .into_response()
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TicketIssued {
    pub ticket: String,
    pub expires_at: i64,
}

/// `POST /api/auth/studio/ticket`: a one-time ticket for the link a
/// signed-in person's **Open in PSF-Studio** click opens.
pub async fn ticket_route(
    State(state): State<Arc<AppState>>,
    Extension(access): Extension<RequestAccess>,
) -> Response {
    let username = match session_user(&state, &access) {
        Ok(username) => username,
        Err(error) => return error.into_response(),
    };
    let (ticket, expires_at) = state.studio.connects.issue_ticket(&username, unix_now());
    Json(ApiResponse::success(TicketIssued { ticket, expires_at })).into_response()
}

#[derive(Debug, Default, Deserialize)]
pub struct TokenRequest {
    #[serde(default)]
    pub connect_id: Option<String>,
    #[serde(default)]
    pub ticket: Option<String>,
    /// For a ticket: the computer's name, for the token's label.
    #[serde(default)]
    pub client_name: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TokenStatus {
    Waiting,
    Denied,
    Expired,
    Approved,
}

#[derive(Debug, Serialize)]
pub struct TokenAnswer {
    pub status: TokenStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// The role of the account the token belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<AccessRole>,
    /// Whether the token may save Studio documents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saves_documents: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

impl TokenAnswer {
    fn only(status: TokenStatus) -> Self {
        Self {
            status,
            token: None,
            username: None,
            role: None,
            saves_documents: None,
            expires_at: None,
        }
    }
}

/// `POST /api/auth/studio/token`, open without sign-in: trade a connect id
/// or a ticket.
pub async fn token_route(
    State(state): State<Arc<AppState>>,
    Json(request): Json<TokenRequest>,
) -> Response {
    let Some(auth) = state.access.server_auth() else {
        return AppError::BadRequest(
            "This server has no sign-in, so PSF Studio connects without a token".to_string(),
        )
        .into_response();
    };
    let now = unix_now();
    let trade = match (&request.connect_id, &request.ticket) {
        (Some(connect_id), None) => state.studio.connects.trade_connect(connect_id, now),
        (None, Some(ticket)) => {
            if !auth.claim_login_slot() {
                return too_many();
            }
            state.studio.connects.trade_ticket(
                ticket,
                client_name(request.client_name.as_deref()),
                now,
            )
        }
        _ => {
            return AppError::BadRequest("Send a connect_id or a ticket".to_string())
                .into_response();
        }
    };
    let (username, client_name) = match trade {
        Trade::Waiting => {
            return Json(ApiResponse::success(TokenAnswer::only(
                TokenStatus::Waiting,
            )))
            .into_response()
        }
        Trade::Denied => {
            return Json(ApiResponse::success(TokenAnswer::only(TokenStatus::Denied)))
                .into_response()
        }
        Trade::Expired => {
            return Json(ApiResponse::success(TokenAnswer::only(
                TokenStatus::Expired,
            )))
            .into_response()
        }
        Trade::Mint {
            username,
            client_name,
        } => (username, client_name),
    };
    let registry_path = match require_registry_path(&state) {
        Ok(path) => AuthRegistry::path_for_database_registry(&path),
        Err(error) => return error.into_response(),
    };
    let label = format!("PSF Studio on {client_name}");
    let worker = auth.clone();
    let minted = tokio::task::spawn_blocking(move || {
        worker.create_token(
            &registry_path,
            &username,
            &label,
            true,
            Some(STUDIO_TOKEN_DAYS),
            TokenScope::Studio,
        )
    })
    .await;
    let minted = match minted {
        Ok(Ok(minted)) => minted,
        Ok(Err(error)) => return AppError::BadRequest(error.to_string()).into_response(),
        Err(error) => {
            return AppError::InternalError(format!("Token task failed: {error}")).into_response();
        }
    };
    let user_role = auth
        .token_access(&minted.token)
        .map_or(AccessRole::ReadOnly, |grant| grant.user_role);
    tracing::info!(
        "{} connected PSF Studio on {client_name}",
        minted.summary.username
    );
    Json(ApiResponse::success(TokenAnswer {
        status: TokenStatus::Approved,
        username: Some(minted.summary.username.clone()),
        role: Some(user_role),
        saves_documents: Some(user_role == AccessRole::ReadWrite),
        expires_at: minted.summary.expires_at,
        token: Some(minted.token),
    }))
    .into_response()
}

/// `POST /api/auth/studio/disconnect`: a Studio token revokes itself, when
/// PSF Studio signs out.
pub async fn disconnect_route(
    State(state): State<Arc<AppState>>,
    Extension(access): Extension<RequestAccess>,
    headers: axum::http::HeaderMap,
) -> Response {
    let (Some(auth), Some(secret)) = (
        state.access.server_auth(),
        crate::server::auth::bearer_token(&headers),
    ) else {
        return AppError::BadRequest("Send the PSF Studio token to revoke".to_string())
            .into_response();
    };
    if access.scope != TokenScope::Studio {
        return AppError::Forbidden(
            "Only a PSF Studio token revokes itself here; revoke other tokens in Settings"
                .to_string(),
        )
        .into_response();
    }
    let Some(id) = auth.token_id_of(secret) else {
        return AppError::NotFound.into_response();
    };
    let registry_path = match require_registry_path(&state) {
        Ok(path) => AuthRegistry::path_for_database_registry(&path),
        Err(error) => return error.into_response(),
    };
    let worker = auth.clone();
    match tokio::task::spawn_blocking(move || worker.revoke_token(&registry_path, &id, None)).await
    {
        Ok(Ok(())) => {
            tracing::info!(
                "PSF Studio signed out: {:?} revoked its token",
                access.username
            );
            Json(ApiResponse::success(())).into_response()
        }
        Ok(Err(error)) => AppError::BadRequest(error.to_string()).into_response(),
        Err(error) => {
            AppError::InternalError(format!("Token task failed: {error}")).into_response()
        }
    }
}
