//! A database-to-database Target Scheduler sync as the management UI and
//! the planner ask for it, and the counts it reports.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{types::ValueRef, Connection, OpenFlags};
use std::fmt::Write as _;

use psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags;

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

#[derive(Clone)]
pub struct FingerprintQuery {
    pub label: &'static str,
    pub sql: Cow<'static, str>,
    pub ignored_columns: &'static [&'static str],
}

pub fn fingerprint_queries(request: &SchedulerSyncRequest) -> Vec<FingerprintQuery> {
    const EXPOSURE_TEMPLATE: FingerprintQuery = FingerprintQuery {
        label: "exposuretemplate",
        ignored_columns: &[],
        sql: Cow::Borrowed("SELECT * FROM exposuretemplate ORDER BY rowid"),
    };
    const PROJECT: FingerprintQuery = FingerprintQuery {
        label: "project",
        ignored_columns: &[],
        sql: Cow::Borrowed("SELECT * FROM project ORDER BY rowid"),
    };
    const RULE_WEIGHT: FingerprintQuery = FingerprintQuery {
        label: "ruleweight",
        ignored_columns: &[],
        sql: Cow::Borrowed("SELECT * FROM ruleweight ORDER BY rowid"),
    };
    const TARGET: FingerprintQuery = FingerprintQuery {
        label: "target",
        ignored_columns: &[],
        sql: Cow::Borrowed("SELECT * FROM target ORDER BY rowid"),
    };
    const EXPOSURE_PLAN: FingerprintQuery = FingerprintQuery {
        label: "exposureplan",
        ignored_columns: &[],
        sql: Cow::Borrowed("SELECT * FROM exposureplan ORDER BY rowid"),
    };
    const ACQUIRED_IMAGE: FingerprintQuery = FingerprintQuery {
        label: "acquiredimage",
        ignored_columns: &[],
        sql: Cow::Borrowed("SELECT * FROM acquiredimage ORDER BY rowid"),
    };
    const IMAGE_DATA_KEYS: FingerprintQuery = FingerprintQuery {
        label: "imagedata-keys",
        ignored_columns: &[],
        sql: Cow::Borrowed(
            "SELECT acquiredimageid, tag FROM imagedata \
              ORDER BY acquiredimageid, tag, Id",
        ),
    };
    const GRADES: FingerprintQuery = FingerprintQuery {
        label: "grades",
        ignored_columns: &[],
        sql: Cow::Borrowed(
            "SELECT guid, gradingStatus, rejectreason FROM acquiredimage ORDER BY guid, Id",
        ),
    };

    match request.kind {
        SchedulerSyncKind::Pull => {
            let mut queries = vec![
                EXPOSURE_TEMPLATE,
                PROJECT,
                RULE_WEIGHT,
                TARGET,
                EXPOSURE_PLAN,
                ACQUIRED_IMAGE,
            ];
            if request.with_image_data.unwrap_or(true) {
                queries.push(IMAGE_DATA_KEYS);
            }
            queries
        }
        SchedulerSyncKind::PushPlanning => vec![
            EXPOSURE_TEMPLATE,
            PROJECT,
            RULE_WEIGHT,
            TARGET,
            FingerprintQuery {
                ignored_columns: &["acquired", "accepted"],
                ..EXPOSURE_PLAN
            },
        ],
        SchedulerSyncKind::PushGrades => vec![GRADES],
    }
}

/// Guard only rows this frozen planning source can affect, including GUID
/// collisions outside its projects and shared templates. Unrelated projects
/// may change without invalidating an independently approved activation.
pub fn planning_destination_fingerprint(
    source: &Connection,
    destination: &Connection,
) -> Result<String> {
    fn guids(source: &Connection, table: &str) -> Result<String> {
        let values = source
            .prepare(&format!(
                "SELECT guid FROM {table} WHERE guid IS NOT NULL ORDER BY guid"
            ))?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // SQL text literals, never identifiers. An empty set matches no GUID.
        Ok(if values.is_empty() {
            "NULL".into()
        } else {
            values
                .iter()
                .map(|v| format!("'{}'", v.replace('\'', "''")))
                .collect::<Vec<_>>()
                .join(",")
        })
    }
    let projects = format!("guid IN ({})", guids(source, "project")?);
    let targets = format!(
        "guid IN ({}) OR projectid IN (SELECT Id FROM project WHERE {projects})",
        guids(source, "target")?
    );
    let plans = format!(
        "guid IN ({}) OR targetid IN (SELECT Id FROM target WHERE {targets})",
        guids(source, "exposureplan")?
    );
    let templates = format!(
        "guid IN ({}) OR Id IN (SELECT exposureTemplateId FROM exposureplan WHERE {plans})",
        guids(source, "exposuretemplate")?
    );
    let request = SchedulerSyncRequest {
        peer_db_id: String::new(),
        kind: SchedulerSyncKind::PushPlanning,
        dry_run: true,
        with_image_data: Some(false),
        project: None,
        target: None,
        status: None,
        reviewed_only: true,
    };
    let mut queries = fingerprint_queries(&request);
    for query in &mut queries {
        let filter = match query.label {
            "project" => projects.clone(),
            "target" => targets.clone(),
            "exposureplan" => plans.clone(),
            "exposuretemplate" => templates.clone(),
            "ruleweight" => format!("projectid IN (SELECT Id FROM project WHERE {projects})"),
            _ => unreachable!("planning tables only"),
        };
        query.sql = Cow::Owned(format!(
            "SELECT * FROM {} WHERE {filter} ORDER BY rowid",
            query.label
        ));
    }
    connection_fingerprint(destination, &queries)
}

pub fn database_fingerprint(path: &Path, queries: &[FingerprintQuery]) -> Result<String> {
    let connection = open_scheduler_connection_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("opening {} for sync fingerprint", path.display()))?;
    connection_fingerprint(&connection, queries)
}

pub fn connection_fingerprint(
    connection: &Connection,
    queries: &[FingerprintQuery],
) -> Result<String> {
    let mut hasher = Sha256::new();

    for query in queries {
        hash_part(&mut hasher, query.label.as_bytes());
        let mut statement = connection
            .prepare(query.sql.as_ref())
            .with_context(|| format!("reading {} for sync fingerprint", query.label))?;
        let columns: Vec<usize> = statement
            .column_names()
            .enumerate()
            .filter(|(_, column)| {
                !query
                    .ignored_columns
                    .iter()
                    .any(|ignored| column.eq_ignore_ascii_case(ignored))
            })
            .map(|(index, column)| {
                hash_part(&mut hasher, column.as_bytes());
                index
            })
            .collect();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            hasher.update([0xff]);
            for &index in &columns {
                match row.get_ref(index)? {
                    ValueRef::Null => hasher.update([0]),
                    ValueRef::Integer(value) => {
                        hasher.update([1]);
                        hasher.update(value.to_le_bytes());
                    }
                    ValueRef::Real(value) => {
                        hasher.update([2]);
                        hasher.update(value.to_bits().to_le_bytes());
                    }
                    ValueRef::Text(value) => {
                        hasher.update([3]);
                        hash_part(&mut hasher, value);
                    }
                    ValueRef::Blob(value) => {
                        hasher.update([4]);
                        hash_part(&mut hasher, value);
                    }
                }
            }
        }
    }

    let mut fingerprint = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut fingerprint, "{byte:02x}").expect("writing to a String cannot fail");
    }
    Ok(fingerprint)
}

fn hash_part(hasher: &mut Sha256, value: &[u8]) {
    hasher.update((value.len() as u64).to_le_bytes());
    hasher.update(value);
}

/// The transfer a planning activation stages for database `slug`'s
/// Target Scheduler file.
pub fn ts_planning_request(slug: &str) -> SchedulerSyncRequest {
    SchedulerSyncRequest {
        peer_db_id: format!("ts:{slug}"),
        kind: SchedulerSyncKind::PushPlanning,
        dry_run: true,
        with_image_data: Some(false),
        project: None,
        target: None,
        status: None,
        reviewed_only: true,
    }
}
