//! The records and requests of Target Scheduler flat-coverage history: what
//! the Sync and Director plugins send about the scheduler's flat history
//! rows, and what the server answers.
//!
//! Scheduler history rows have no GUID. Their origin, local row ID and
//! capture fingerprint identify one observed generation.

use psf_guard_api::error::AppError;
use serde::{Deserialize, Serialize};

pub const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_RECORDS: usize = 1_000;
pub const TABLE: &str = "psf_guard_scheduler_flat_history";

#[derive(Debug, Clone, Deserialize)]
pub struct Scope {
    pub protocol_version: u32,
    pub catalog_id: String,
    pub origin_id: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, ts_rs::TS)]
pub struct CaptureRecord {
    pub source_row_id: i64,
    pub fingerprint: String,
    pub target_guid: Option<String>,
    pub target_name: Option<String>,
    pub profile_id: String,
    pub light_session_date: Option<i64>,
    #[serde(default)]
    pub light_session_id: i64,
    pub flats_taken_date: Option<i64>,
    pub flats_type: Option<String>,
    pub filter_name: Option<String>,
    pub gain: Option<i64>,
    pub offset: Option<i64>,
    pub bin: Option<i64>,
    pub readout_mode: Option<i64>,
    pub rotation: Option<f64>,
    pub roi: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct SnapshotRequest {
    #[serde(flatten)]
    pub scope: Scope,
    pub source_name: String,
    pub records: Vec<CaptureRecord>,
}

#[derive(Debug, Serialize)]
pub struct SnapshotResponse {
    pub catalog_id: String,
    pub origin_id: String,
    pub received: usize,
}

#[derive(Debug, Deserialize)]
pub struct PendingRequest {
    #[serde(flatten)]
    pub scope: Scope,
    pub target_guid: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Decision {
    pub record_id: String,
    pub source_row_id: i64,
    pub fingerprint: String,
    pub target_guid: Option<String>,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct PendingResponse {
    pub catalog_id: String,
    pub origin_id: String,
    pub decisions: Vec<Decision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize, ts_rs::TS)]
#[ts(rename = "FlatHistoryState")]
#[serde(rename_all = "snake_case")]
pub enum HistoryState {
    Recorded,
    Pending,
    Removed,
    Absent,
    Conflict,
    Superseded,
}

impl HistoryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recorded => "recorded",
            Self::Pending => "pending",
            Self::Removed => "removed",
            Self::Absent => "absent",
            Self::Conflict => "conflict",
            Self::Superseded => "superseded",
        }
    }
    pub fn parse(value: &str) -> Result<Self, AppError> {
        match value {
            "recorded" => Ok(Self::Recorded),
            "pending" => Ok(Self::Pending),
            "removed" => Ok(Self::Removed),
            "absent" => Ok(Self::Absent),
            "conflict" => Ok(Self::Conflict),
            "superseded" => Ok(Self::Superseded),
            _ => Err(AppError::DatabaseError(
                "invalid stored flat-history state".into(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcknowledgeStatus {
    Removed,
    Absent,
    Conflict,
}

impl AcknowledgeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Removed => "removed",
            Self::Absent => "absent",
            Self::Conflict => "conflict",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct AcknowledgeResult {
    pub record_id: String,
    pub source_row_id: i64,
    pub fingerprint: String,
    pub status: AcknowledgeStatus,
    pub detail: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AcknowledgeRequest {
    #[serde(flatten)]
    pub scope: Scope,
    pub results: Vec<AcknowledgeResult>,
}

#[derive(Debug, Serialize)]
pub struct AcknowledgeResponse {
    pub catalog_id: String,
    pub origin_id: String,
    pub acknowledged: usize,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "SchedulerFlatHistoryRecord")]
pub struct HistoryRecord {
    pub record_id: String,
    pub origin_id: String,
    pub source_name: String,
    #[serde(flatten)]
    pub capture: CaptureRecord,
    pub state: HistoryState,
    pub reason: Option<String>,
    pub invalidated_at: Option<i64>,
    pub last_seen: i64,
    pub acknowledged_at: Option<i64>,
    pub detail: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub state: Option<HistoryState>,
    pub q: Option<String>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "SchedulerFlatHistoryPage")]
pub struct HistoryList {
    pub records: Vec<HistoryRecord>,
    pub total: usize,
}

#[derive(Debug, Deserialize)]
pub struct InvalidateRequest {
    pub record_ids: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct InvalidateResponse {
    pub invalidated: usize,
}
