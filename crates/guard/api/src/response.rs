//! The envelope every API response comes in, and the small bodies many
//! routes return.

use serde::Serialize;

#[derive(Debug, Serialize, Clone, PartialEq, ts_rs::TS)]
pub enum ApiRefreshStatus {
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "loading")]
    Loading,
    #[serde(rename = "refreshing")]
    Refreshing,
}

/// `{"updated": true}`: the change was saved.
#[derive(Debug, Serialize)]
pub struct Updated {
    pub updated: bool,
}

impl Updated {
    pub const YES: Self = Self { updated: true };
}

/// `{"deleted": true}`: the item was deleted.
#[derive(Debug, Serialize)]
pub struct Deleted {
    pub deleted: bool,
}

/// `{"saved": true}`: the settings were saved.
#[derive(Debug, Serialize)]
pub struct Saved {
    pub saved: bool,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct ApiResponse<T> {
    pub success: bool,
    pub data: Option<T>,
    pub error: Option<String>,
    pub status: Option<ApiRefreshStatus>,
    /// Which kind of refusal `error` is, for a page that acts differently
    /// on two refusals with one HTTP status.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub code: Option<ApiErrorCode>,
}

/// A refusal's kind, so a page need not read the message to tell two
/// refusals with one HTTP status apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum ApiErrorCode {
    /// A record changed since the page read it.
    Changed,
    /// The rig's mode, Director or Target Scheduler, does not take the
    /// request.
    RigMode,
}

/// 409 Conflict for a change that another change beat: the message says
/// what happened, and `data` is the record as it is now, so the page can
/// show it.
pub fn changed_response<T: Serialize>(message: String, data: T) -> axum::response::Response {
    use axum::response::IntoResponse;
    (
        axum::http::StatusCode::CONFLICT,
        axum::Json(ApiResponse {
            success: false,
            error: Some(message),
            data: Some(data),
            status: None,
            code: Some(ApiErrorCode::Changed),
        }),
    )
        .into_response()
}

impl<T> ApiResponse<T> {
    pub fn success(data: T) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
            status: Some(ApiRefreshStatus::Ready),
            code: None,
        }
    }

    pub fn success_with_status(data: T, status: ApiRefreshStatus) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
            status: Some(status),
            code: None,
        }
    }

    pub fn loading() -> Self {
        Self {
            success: true,
            data: None,
            error: None,
            status: Some(ApiRefreshStatus::Loading),
            code: None,
        }
    }

    pub fn error(message: String) -> Self {
        Self {
            success: false,
            data: None,
            error: Some(message),
            status: None,
            code: None,
        }
    }
}
