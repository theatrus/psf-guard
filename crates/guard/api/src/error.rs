//! The error an API handler returns, and the response it becomes.

use crate::response::ApiResponse;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

// Error handling
#[derive(Debug)]
pub enum AppError {
    NotFound,
    /// 404 that explains itself — for resources that legitimately disappear,
    /// where "Resource not found" would read as an auth failure.
    NotFoundMessage(String),
    DatabaseError(String),
    BadRequest(String),
    Conflict(String),
    Forbidden(String),
    /// 410: the request asks for something this catalog removed on
    /// purpose, so retrying it cannot succeed.
    Gone(String),
    InternalError(String),
    /// 503 with `Retry-After`: the work is fine but the server is busy
    /// with the same kind of work; the client tries again.
    Busy(String),
    NotImplemented,
}

impl AppError {
    /// Wrap any database-layer failure, preserving its message —
    /// `map_err(AppError::db)`. Losing the underlying rusqlite error (as the
    /// old unit `DatabaseError` did) made lock contention ("database is
    /// locked") indistinguishable from corruption or I/O failures in the logs.
    pub fn db(err: impl std::fmt::Display) -> Self {
        AppError::DatabaseError(err.to_string())
    }

    /// What a person reads, for an error a job records rather than answers.
    pub fn message(&self) -> String {
        match self {
            AppError::NotFound => "Resource not found".into(),
            AppError::NotImplemented => "Not implemented".into(),
            AppError::DatabaseError(message) => format!("Database error: {message}"),
            AppError::NotFoundMessage(message)
            | AppError::BadRequest(message)
            | AppError::Conflict(message)
            | AppError::Forbidden(message)
            | AppError::Gone(message)
            | AppError::Busy(message)
            | AppError::InternalError(message) => message.clone(),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, error_message) = match &self {
            AppError::NotFound => {
                tracing::warn!("Resource not found");
                (StatusCode::NOT_FOUND, "Resource not found")
            }
            AppError::NotFoundMessage(msg) => {
                tracing::warn!("Resource not found: {}", msg);
                return (
                    StatusCode::NOT_FOUND,
                    Json(ApiResponse::<()>::error(msg.clone())),
                )
                    .into_response();
            }
            AppError::DatabaseError(msg) => {
                tracing::error!("Database error: {}", msg);
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(ApiResponse::<()>::error(format!("Database error: {}", msg))),
                )
                    .into_response();
            }
            AppError::BadRequest(msg) => {
                tracing::warn!("Bad request: {}", msg);
                return (
                    StatusCode::BAD_REQUEST,
                    Json(ApiResponse::<()>::error(msg.clone())),
                )
                    .into_response();
            }
            AppError::Conflict(msg) => {
                tracing::warn!("Conflict: {}", msg);
                return (
                    StatusCode::CONFLICT,
                    Json(ApiResponse::<()>::error(msg.clone())),
                )
                    .into_response();
            }
            AppError::Forbidden(msg) => {
                tracing::warn!("Forbidden: {}", msg);
                return (
                    StatusCode::FORBIDDEN,
                    Json(ApiResponse::<()>::error(msg.clone())),
                )
                    .into_response();
            }
            AppError::Gone(msg) => {
                tracing::warn!("Gone: {}", msg);
                return (
                    StatusCode::GONE,
                    Json(ApiResponse::<()>::error(msg.clone())),
                )
                    .into_response();
            }
            AppError::InternalError(msg) => {
                tracing::error!("Internal server error: {}", msg);
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(ApiResponse::<()>::error(msg.clone())),
                )
                    .into_response();
            }
            AppError::Busy(msg) => {
                tracing::debug!("⏳ Busy: {}", msg);
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    [(axum::http::header::RETRY_AFTER, "5")],
                    Json(ApiResponse::<()>::error(msg.clone())),
                )
                    .into_response();
            }
            AppError::NotImplemented => {
                tracing::debug!("Not implemented endpoint accessed");
                (StatusCode::NOT_IMPLEMENTED, "Not implemented yet")
            }
        };

        (
            status,
            Json(ApiResponse::<()>::error(error_message.to_string())),
        )
            .into_response()
    }
}
