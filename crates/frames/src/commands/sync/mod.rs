//! Two-database sync between N.I.N.A. Target Scheduler databases.
//!
//! - [`sync_grades`] pushes grading state (our DB → telescope), matched by
//!   `acquiredimage.guid`.
//! - [`sync_pull`] pulls structure + captured images (telescope → our DB),
//!   matched by guid with FK remapping, preserving local grading work.
//! - [`sync_planning`] pushes project, target, template, plan, and rule settings
//!   back to the telescope without changing capture history or grades.
//!
//! The server's `sync_client::remote` runs these against a remote PSF
//! Guard over HTTP instead of a second local file, so the two catalogs can
//! live on different machines.
//!
//! All three cores are pure DB logic; CLI glue (argument resolution,
//! connection opening, reporting) lives in `cli_main.rs`. Shared helpers —
//! `--from`/`--to` resolution, status parsing, the v22 capability guard — live
//! here in the module root.

mod grades;
mod planning;
mod pull;

pub use grades::sync_grades_in_transaction;
pub use grades::{sync_grades, GradeChange, SyncGradesOptions, SyncSummary};
pub use planning::sync_planning_in_transaction;
pub use planning::{sync_planning, PlanningOptions, PlanningSummary};
pub use pull::{
    calibration_choice_line, sync_pull, PullOptions, PullSummary, SourceDeletionRules,
    SyncDestination, TableCounts,
};
pub use pull::{sync_arrivals, sync_pull_in_transaction, ChangedAcquiredImage};

use anyhow::{anyhow, Result};
use psf_stacking::models::GradingStatus;
use psf_stacking::ts_schema::has_column;
use rusqlite::Connection;

/// Parse a grading-status filter string (`pending|accepted|rejected`).
pub fn parse_status(s: &str) -> Result<GradingStatus> {
    match s.to_lowercase().as_str() {
        "pending" => Ok(GradingStatus::Pending),
        "accepted" => Ok(GradingStatus::Accepted),
        "rejected" => Ok(GradingStatus::Rejected),
        other => Err(anyhow!(
            "Invalid status '{}'. Use pending, accepted, or rejected",
            other
        )),
    }
}

/// Core entity tables that must carry a `guid` column (TS plugin schema v22+)
/// for `sync pull` to match rows across databases.
pub const PULL_GUID_TABLES: &[&str] = &[
    "project",
    "target",
    "exposuretemplate",
    "exposureplan",
    "acquiredimage",
];

/// Planning tables that must carry stable guids. Unlike a full pull, a
/// planning push never reads or writes acquired images.
pub const PLANNING_GUID_TABLES: &[&str] =
    &["project", "target", "exposuretemplate", "exposureplan"];

/// Refuse to operate against a database that lacks `guid` columns on the core
/// entity tables (added in TS plugin schema v22). `sync pull` matches rows by
/// guid, so without it we cannot reliably remap entities across databases.
pub fn require_pull_capable(conn: &Connection) -> Result<()> {
    require_guid_tables(conn, PULL_GUID_TABLES, "sync pull")
}

/// Refuse planning sync when scheduler structure lacks stable guids.
pub fn require_planning_capable(conn: &Connection) -> Result<()> {
    require_guid_tables(conn, PLANNING_GUID_TABLES, "sync planning")
}

fn require_guid_tables(conn: &Connection, tables: &[&'static str], operation: &str) -> Result<()> {
    let missing: Vec<&str> = tables
        .iter()
        .copied()
        .filter(|t| !has_column(conn, t, "guid"))
        .collect();
    if !missing.is_empty() {
        return Err(anyhow!(
            "This Target Scheduler database is missing the `guid` column on: {} \
             (added in plugin schema v22). `{}` matches rows by guid to \
             remap entities across databases.\n\nUpgrade by opening the database \
             in a recent N.I.N.A. + Target Scheduler version.",
            missing.join(", "),
            operation,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_column_detects_guid() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE project (Id INTEGER, name TEXT, guid TEXT);")
            .unwrap();
        assert!(has_column(&conn, "project", "guid"));
        assert!(has_column(&conn, "project", "GUID")); // case-insensitive
        assert!(!has_column(&conn, "project", "nope"));
    }
}
