//! A database-to-database Target Scheduler sync as the management UI and
//! the planner ask for it, and the counts it reports.

use serde::{Deserialize, Serialize};

/// Database-to-database operations exposed by the management UI.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum SchedulerSyncKind {
    /// Telescope → local: structure, captures, and optional image data.
    Pull,
    /// Local → telescope: planning settings only.
    PushPlanning,
    /// Local → telescope: grading state and reject reasons only.
    PushGrades,
}

fn default_true() -> bool {
    true
}

/// Body of `POST /api/databases/{db_id}/sync`. `db_id` is the local working
/// database; `peer_db_id` is the telescope scheduler database.
#[derive(Debug, Clone, Deserialize, Serialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct SchedulerSyncRequest {
    pub peer_db_id: String,
    pub kind: SchedulerSyncKind,
    /// Plan and count without changing either database. Omitted means true:
    /// callers must opt in to a live write.
    #[serde(default = "default_true")]
    #[ts(optional, as = "Option<_>")]
    pub dry_run: bool,
    /// Pull image-data BLOBs. Defaults to true and has no effect on a planning
    /// push.
    #[serde(default)]
    pub with_image_data: Option<bool>,
    /// Optional project-name substring filter.
    #[serde(default)]
    pub project: Option<String>,
    /// Optional target-name substring filter for grade pushes.
    #[serde(default)]
    pub target: Option<String>,
    /// Optional exact source grade for grade pushes.
    #[serde(default)]
    #[ts(optional, type = "'pending' | 'accepted' | 'rejected'")]
    pub status: Option<String>,
    /// When no exact status is selected, send Accepted and Rejected rows but
    /// leave Pending rows alone. Defaults to true.
    #[serde(default = "default_true")]
    #[ts(optional, as = "Option<_>")]
    pub reviewed_only: bool,
}

/// Insert/update counts for one scheduler table.
#[derive(Debug, Clone, Default, Deserialize, Serialize, ts_rs::TS)]
pub struct SchedulerSyncTableCounts {
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub skipped: usize,
    /// Rows deleted because the source catalog deleted their project and
    /// nothing was captured for it in the destination; for exposure
    /// templates, the destination's repeated templates merged into another.
    /// Absent on older responses.
    #[serde(default)]
    pub deleted: usize,
}

impl From<&crate::commands::sync::TableCounts> for SchedulerSyncTableCounts {
    fn from(value: &crate::commands::sync::TableCounts) -> Self {
        Self {
            inserted: value.inserted,
            updated: value.updated,
            unchanged: value.unchanged,
            skipped: value.skipped,
            deleted: value.deleted,
        }
    }
}

/// PSF Guard's calibration library as a full pull carries it.
#[derive(Debug, Clone, Default, Deserialize, Serialize, ts_rs::TS)]
pub struct SchedulerSyncCalibrationCounts {
    /// Calibration frame records.
    pub frames: SchedulerSyncTableCounts,
    /// Their measurements, grades and choices.
    pub grades: SchedulerSyncTableCounts,
    /// Frames the pull sets to Keep out.
    pub kept_out: usize,
    /// Frames the pull sets to Use anyway.
    pub used_anyway: usize,
    /// Frames whose choice the pull clears, leaving their grade to decide.
    pub cleared: usize,
    /// Splits and joins of flat groups the pull sets or resets.
    #[serde(default)]
    pub flat_groups: usize,
    /// Lights whose side of a flat change, or group, the pull sets or
    /// resets.
    #[serde(default)]
    pub flat_lights: usize,
}

/// Grade-push counts. Present only for `push_grades`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, ts_rs::TS)]
pub struct SchedulerSyncGradeCounts {
    pub source_considered: usize,
    pub source_no_guid: usize,
    pub matched: usize,
    pub changed: usize,
    pub unchanged: usize,
    pub unmatched_source: usize,
    pub destination_only: usize,
    pub duplicate_guids: usize,
    pub transitions: std::collections::BTreeMap<String, usize>,
}

/// Result of a database-to-database scheduler sync or dry-run preview.
#[derive(Debug, Clone, Deserialize, Serialize, ts_rs::TS)]
pub struct SchedulerSyncResponse {
    pub kind: SchedulerSyncKind,
    pub dry_run: bool,
    pub source_db_id: String,
    pub destination_db_id: String,
    pub exposuretemplate: SchedulerSyncTableCounts,
    pub project: SchedulerSyncTableCounts,
    pub ruleweight: SchedulerSyncTableCounts,
    pub target: SchedulerSyncTableCounts,
    pub exposureplan: SchedulerSyncTableCounts,
    /// Present only for a full pull.
    pub acquiredimage: Option<SchedulerSyncTableCounts>,
    /// Present only for a full pull with image-data syncing enabled.
    pub imagedata: Option<SchedulerSyncTableCounts>,
    /// Present only for a grade push.
    pub grades: Option<SchedulerSyncGradeCounts>,
    /// Present only for a full pull. A Keep out or Use anyway it carries
    /// changes which frames the destination's masters take.
    #[serde(default)]
    pub calibration: Option<SchedulerSyncCalibrationCounts>,
    pub grade_filled: usize,
    pub grade_preserved: usize,
    /// Local rows (import or upload) recognized as telescope frames and
    /// updated in place rather than duplicated. Absent on older responses.
    #[serde(default)]
    pub adopted: usize,
    pub imagedata_bytes: u64,
    pub total_inserted: usize,
    pub total_updated: usize,
    /// Human-readable per-entity change lines ("update target <guid>",
    /// "grade <guid>: Pending → Rejected"), capped — the tail line says how
    /// many more there are. Empty on responses stored before this field.
    #[serde(default)]
    pub changes: Vec<String>,
}
