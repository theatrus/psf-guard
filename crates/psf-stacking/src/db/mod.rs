use anyhow::{Context, Result};
use rusqlite::{Connection, Transaction, TransactionBehavior};

pub mod grades;
pub mod images;
pub mod projects;
pub mod stats;
pub mod targets;
/// Earliest and latest acquisition for one target, in Unix seconds. Either
/// end is `None` when the target has no dated images.
pub(crate) type AcquisitionSpan = (Option<i64>, Option<i64>);

/// Schema version detection - checks if guid columns exist
#[derive(Debug, Clone, Copy, Default)]
pub struct SchemaCapabilities {
    pub has_acquiredimage_guid: bool,
    pub has_project_guid: bool,
    pub has_project_state: bool,
    pub has_target_guid: bool,
}

impl SchemaCapabilities {
    /// Detect schema capabilities by checking for guid columns
    pub fn detect(conn: &Connection) -> Self {
        Self {
            has_acquiredimage_guid: crate::ts_schema::has_column(conn, "acquiredimage", "guid"),
            has_project_guid: crate::ts_schema::has_column(conn, "project", "guid"),
            has_project_state: crate::ts_schema::has_column(conn, "project", "state"),
            has_target_guid: crate::ts_schema::has_column(conn, "target", "guid"),
        }
    }
}

/// Recompute `exposureplan.accepted` from the images each plan actually has.
///
/// Target Scheduler plans a filter by `desired` vs `accepted`, and it
/// maintains that counter itself only when its own grader runs. Every place
/// PSF Guard changes `gradingStatus` — grading endpoints, undo, grade sync,
/// catalog pulls — must call this afterwards, or the scheduler keeps
/// planning against counts that no longer match the grades.
///
/// Images link to their plan through `acquiredimage.exposureId` (TS schema
/// v17+). Rows with `exposureId` 0 predate the link and are left out — the
/// same rows the plugin's own grader cannot attribute. A schema without the
/// link (or without plans at all) is a no-op. Returns the number of plans
/// whose counter changed.
pub fn reconcile_accepted_counts(conn: &Connection) -> Result<usize> {
    let has_column =
        |table: &str, column: &str| -> bool { crate::ts_schema::has_column(conn, table, column) };
    if !has_column("acquiredimage", "exposureId") || !has_column("exposureplan", "accepted") {
        return Ok(0);
    }
    let changed = conn.execute(
        "UPDATE exposureplan SET accepted = (
             SELECT COUNT(*) FROM acquiredimage ai
             WHERE ai.exposureId = exposureplan.Id AND ai.gradingStatus = 1)
         WHERE IFNULL(accepted, -1) <> (
             SELECT COUNT(*) FROM acquiredimage ai
             WHERE ai.exposureId = exposureplan.Id AND ai.gradingStatus = 1)",
        [],
    )?;
    Ok(changed)
}

/// The table that dates each rejected frame; see [`record_rejection_times`].
const REJECTED_AT_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS psf_guard_rejected_at (
    acquired_image_guid TEXT PRIMARY KEY NOT NULL,
    rejected_at INTEGER NOT NULL
)";

/// Date every rejected frame, so removing rejects can wait out a grace
/// period first (docs/design/reject-removal.md). Every place PSF Guard
/// changes grades calls this beside [`reconcile_accepted_counts`] (Sync
/// through [`record_rejection_times_where_kept`]); a reject made elsewhere,
/// by Target Scheduler's own grader or on a Sync peer, is dated when PSF
/// Guard first notices it. A frame graded away from rejected
/// loses its date, so rejecting it again starts the wait over. Frames
/// without a GUID are left out, since removal keys on it. Returns how many
/// dates were added or dropped.
pub fn record_rejection_times(conn: &Connection) -> Result<usize> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    record_rejection_times_at(conn, now)
}

/// [`record_rejection_times`] for Sync: only in a database that already
/// keeps the dates, so a rig's Target Scheduler copy never gains the table.
pub fn record_rejection_times_where_kept(conn: &Connection) -> Result<usize> {
    let kept: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'psf_guard_rejected_at')",
        [],
        |row| row.get(0),
    )?;
    if kept {
        record_rejection_times(conn)
    } else {
        Ok(0)
    }
}

/// [`record_rejection_times`] with the clock given, in Unix seconds.
pub fn record_rejection_times_at(conn: &Connection, now: i64) -> Result<usize> {
    if !crate::ts_schema::has_column(conn, "acquiredimage", "guid")
        || !crate::ts_schema::has_column(conn, "acquiredimage", "gradingStatus")
    {
        return Ok(0);
    }
    conn.execute(REJECTED_AT_SCHEMA, [])?;
    let added = conn.execute(
        "INSERT OR IGNORE INTO psf_guard_rejected_at (acquired_image_guid, rejected_at)
         SELECT guid, ?1 FROM acquiredimage
         WHERE gradingStatus = 2 AND guid IS NOT NULL AND TRIM(guid) <> ''",
        [now],
    )?;
    let dropped = conn.execute(
        "DELETE FROM psf_guard_rejected_at WHERE acquired_image_guid NOT IN (
             SELECT guid FROM acquiredimage WHERE gradingStatus = 2 AND guid IS NOT NULL)",
        [],
    )?;
    Ok(added + dropped)
}

/// A catalog connection and the optional Target Scheduler columns it has.
/// The queries are free functions by subject: [`projects`], [`targets`],
/// [`images`], [`grades`] and [`stats`].
pub struct Database<'a> {
    conn: &'a Connection,
    schema: SchemaCapabilities,
}

/// Indexes PSF Guard adds to a Target Scheduler catalog so its own queries do
/// not scan.
///
/// Target Scheduler ships `acquiredimage` with no index but its primary key,
/// so every lookup by `targetId` or `projectId` — the two things nearly
/// everything here filters by — reads the whole table. On a ten-thousand
/// image catalog that is seconds per query, and it is why the Overview page
/// could take a minute.
///
/// Adding an index is additive and invisible: SQLite picks it up on its own,
/// and Target Scheduler's queries keep working exactly as before, so this
/// stays inside the compatibility contract. The names carry the `psf_guard`
/// prefix so it is obvious who added them and safe to drop.
///
/// The first two indexes only find rows; the summaries then read each row,
/// and a row of `acquiredimage` sits beside its metadata JSON, so a summary
/// of twelve thousand images still touched every one of the table's 3,700
/// pages. On a catalog reached over NFS each page is a round trip, and the
/// Overview paid seconds per catalog for a handful of counts. The wider
/// indexes below carry the columns the summaries read, so those queries
/// never leave the index: the same set of Overview statements went from
/// 26,570 page reads to 226 on that catalog. A catalog whose file is open
/// read-only keeps working without them, only slower.
const QUERY_INDEXES: &[(&str, &str)] = &[
    (
        "idx_psf_guard_acquiredimage_target",
        "CREATE INDEX IF NOT EXISTS idx_psf_guard_acquiredimage_target
             ON acquiredimage(targetId)",
    ),
    (
        "idx_psf_guard_acquiredimage_project",
        "CREATE INDEX IF NOT EXISTS idx_psf_guard_acquiredimage_project
             ON acquiredimage(projectId)",
    ),
    // Per-target counts by grade, capture spans, and filters.
    (
        "idx_psf_guard_acquiredimage_target_summary",
        "CREATE INDEX IF NOT EXISTS idx_psf_guard_acquiredimage_target_summary
             ON acquiredimage(targetId, gradingStatus, acquireddate, filtername)",
    ),
    // Per-project counts, spans, filters, and the newest frames per project;
    // also the catalog-wide totals, which scan this index instead of the table.
    (
        "idx_psf_guard_acquiredimage_project_summary",
        "CREATE INDEX IF NOT EXISTS idx_psf_guard_acquiredimage_project_summary
             ON acquiredimage(projectId, acquireddate, gradingStatus, filtername, targetId)",
    ),
    // The distinct filters of a catalog.
    (
        "idx_psf_guard_acquiredimage_filter",
        "CREATE INDEX IF NOT EXISTS idx_psf_guard_acquiredimage_filter
             ON acquiredimage(filtername)",
    ),
    // The grid's newest-first page, which otherwise sorts the whole table.
    (
        "idx_psf_guard_acquiredimage_date",
        "CREATE INDEX IF NOT EXISTS idx_psf_guard_acquiredimage_date
             ON acquiredimage(acquireddate)",
    ),
];

/// Create any of [`QUERY_INDEXES`] this catalog is missing, and report
/// whether anything was created.
///
/// Building an index takes a write lock, so a catalog that N.I.N.A. is
/// writing to right now waits out the connection's busy timeout. That happens
/// once per catalog: afterwards every call is a cheap no-op.
pub fn ensure_query_indexes(conn: &Connection) -> Result<bool> {
    let has_table = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'acquiredimage'",
            [],
            |_| Ok(()),
        )
        .is_ok();
    if !has_table {
        return Ok(false);
    }
    let mut created = false;
    for (name, statement) in QUERY_INDEXES {
        let exists = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [name],
                |_| Ok(()),
            )
            .is_ok();
        if exists {
            continue;
        }
        conn.execute_batch(statement)
            .with_context(|| format!("creating {name}"))?;
        created = true;
    }
    Ok(created)
}

/// A target's Target Scheduler fields to change; `None` leaves a field as
/// it is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TargetSchedulerFields {
    pub active: Option<bool>,
    /// Right ascension in decimal hours, as Target Scheduler stores it.
    pub ra_hours: Option<f64>,
    pub dec_degrees: Option<f64>,
    pub epoch_code: Option<i32>,
    pub rotation: Option<f64>,
    pub roi: Option<f64>,
}

impl<'a> Database<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        let schema = SchemaCapabilities::detect(conn);
        Database { conn, schema }
    }

    // Transaction helpers
    pub fn with_transaction<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&rusqlite::Transaction) -> Result<T>,
    {
        let tx = Transaction::new_unchecked(self.conn, TransactionBehavior::Immediate)?;
        let result = f(&tx)?;
        tx.commit()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{ImageId, ProjectId, TargetId};
    use crate::models::{GradingStatus, TargetNavigation};

    fn rejection_dates(conn: &Connection) -> Vec<(String, i64)> {
        let mut statement = conn
            .prepare(
                "SELECT acquired_image_guid, rejected_at FROM psf_guard_rejected_at ORDER BY 1",
            )
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn a_reject_keeps_its_first_date_until_it_is_graded_otherwise() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE acquiredimage (Id INTEGER PRIMARY KEY, gradingStatus INTEGER NOT NULL, guid TEXT);
             INSERT INTO acquiredimage VALUES (1, 2, 'a'), (2, 1, 'b'), (3, 2, NULL), (4, 2, ' ');",
        )
        .unwrap();
        // Rows without a GUID cannot be removed, so they are not dated.
        assert_eq!(record_rejection_times_at(&conn, 100).unwrap(), 1);
        assert_eq!(rejection_dates(&conn), [("a".to_string(), 100)]);
        // Seen again later, a reject keeps its first date.
        conn.execute(
            "UPDATE acquiredimage SET gradingStatus = 2 WHERE Id = 2",
            [],
        )
        .unwrap();
        record_rejection_times_at(&conn, 200).unwrap();
        assert_eq!(
            rejection_dates(&conn),
            [("a".to_string(), 100), ("b".to_string(), 200)]
        );
        // Accepted, it loses its date; rejected again, the wait starts over.
        conn.execute(
            "UPDATE acquiredimage SET gradingStatus = 1 WHERE Id = 1",
            [],
        )
        .unwrap();
        record_rejection_times_at(&conn, 300).unwrap();
        assert_eq!(rejection_dates(&conn), [("b".to_string(), 200)]);
        conn.execute(
            "UPDATE acquiredimage SET gradingStatus = 2 WHERE Id = 1",
            [],
        )
        .unwrap();
        record_rejection_times_at(&conn, 400).unwrap();
        assert_eq!(
            rejection_dates(&conn),
            [("a".to_string(), 400), ("b".to_string(), 200)]
        );
    }

    #[test]
    fn sync_dates_rejects_only_where_they_are_already_kept() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE acquiredimage (Id INTEGER PRIMARY KEY, gradingStatus INTEGER NOT NULL, guid TEXT);
             INSERT INTO acquiredimage VALUES (1, 2, 'a');",
        )
        .unwrap();
        // A rig's Target Scheduler copy never gains PSF Guard's table.
        assert_eq!(record_rejection_times_where_kept(&conn).unwrap(), 0);
        record_rejection_times_at(&conn, 100).unwrap();
        conn.execute("INSERT INTO acquiredimage VALUES (2, 2, 'b')", [])
            .unwrap();
        assert_eq!(record_rejection_times_where_kept(&conn).unwrap(), 1);
    }

    #[test]
    fn dating_rejects_skips_a_schema_without_guids() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE acquiredimage (Id INTEGER PRIMARY KEY, gradingStatus INTEGER NOT NULL);
             INSERT INTO acquiredimage VALUES (1, 2);",
        )
        .unwrap();
        assert_eq!(record_rejection_times_at(&conn, 100).unwrap(), 0);
        let tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'psf_guard_rejected_at'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0);
    }

    #[test]
    fn grading_a_frame_rejected_dates_it() {
        let conn = Connection::open_in_memory().unwrap();
        crate::ts_schema::apply_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO project (Id, profileId, name) VALUES (1, 'test', 'P');
             INSERT INTO target (Id, name, active, epochcode, projectId) VALUES (10, 'T', 1, 0, 1);
             INSERT INTO acquiredimage
                (Id, projectId, targetId, acquireddate, filtername, gradingStatus, metadata, guid) VALUES
                (1, 1, 10, 100, 'R', 0, '{}', 'g1'), (2, 1, 10, 200, 'R', 0, '{}', 'g2');",
        )
        .unwrap();
        let db = Database::new(&conn);
        super::grades::set_many(
            &db,
            &[(ImageId(1), GradingStatus::Rejected, Some("Clouds".into()))],
        )
        .unwrap();
        let dated = rejection_dates(&conn);
        assert_eq!(dated.len(), 1);
        assert_eq!(dated[0].0, "g1");
        super::grades::set(&db, ImageId(1), GradingStatus::Accepted, None).unwrap();
        assert!(rejection_dates(&conn).is_empty());
    }

    #[test]
    fn empty_catalog_statistics_are_zero() {
        let conn = Connection::open_in_memory().unwrap();
        crate::ts_schema::apply_schema(&conn).unwrap();
        let db = Database::new(&conn);

        let stats = super::stats::overall(&db).unwrap();
        assert_eq!(stats.total_images, 0);
        assert_eq!(stats.accepted_images, 0);
        assert_eq!(stats.rejected_images, 0);
        assert_eq!(stats.pending_images, 0);
        assert_eq!(stats.total_projects, 0);
        assert_eq!(stats.active_projects, 0);
        assert_eq!(stats.total_targets, 0);
        assert_eq!(stats.active_targets, 0);
        assert!(stats.unique_filters.is_empty());
        assert_eq!(stats.earliest_date, None);
        assert_eq!(stats.latest_date, None);
    }

    #[test]
    fn empty_project_statistics_stay_zero_beside_populated_projects() {
        let conn = Connection::open_in_memory().unwrap();
        crate::ts_schema::apply_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO project (Id, profileId, name) VALUES
                (1, 'test', 'Populated'), (2, 'test', 'Awaiting sync');
             INSERT INTO target (Id, name, active, epochcode, projectId) VALUES
                (10, 'First', 1, 0, 1), (20, 'Empty', 1, 0, 2);
             INSERT INTO acquiredimage
                (Id, projectId, targetId, acquireddate, filtername, gradingStatus, metadata) VALUES
                (1, 1, 10, 100, 'R', 0, '{}'),
                (2, 1, 10, 200, 'G', 1, '{}'),
                (3, 1, 10, 300, 'B', 2, '{}');",
        )
        .unwrap();
        let db = Database::new(&conn);

        for project_id in [2, 999].map(ProjectId) {
            let stats = super::stats::project_overview(&db, project_id).unwrap();
            assert_eq!(stats.total_images, 0);
            assert_eq!(stats.accepted_images, 0);
            assert_eq!(stats.rejected_images, 0);
            assert_eq!(stats.pending_images, 0);
            assert!(stats.filters_used.is_empty());
            assert_eq!(stats.earliest_date, None);
            assert_eq!(stats.latest_date, None);
        }

        let project = super::stats::project_overview(&db, ProjectId(1)).unwrap();
        let overall = super::stats::overall(&db).unwrap();
        assert_eq!(project.total_images, 3);
        assert_eq!(overall.total_images, 3);
        assert_eq!(project.accepted_images, 1);
        assert_eq!(overall.accepted_images, 1);
        assert_eq!(project.rejected_images, 1);
        assert_eq!(overall.rejected_images, 1);
        assert_eq!(project.pending_images, 1);
        assert_eq!(overall.pending_images, 1);
        assert_eq!(overall.total_projects, 2);
        assert_eq!(overall.active_projects, 1);
        assert_eq!(overall.total_targets, 2);
        assert_eq!(overall.active_targets, 1);
        assert_eq!(project.filters_used, vec!["B", "G", "R"]);
        assert_eq!(overall.unique_filters, project.filters_used);
        assert_eq!(project.earliest_date, Some(100));
        assert_eq!(overall.earliest_date, Some(100));
        assert_eq!(project.latest_date, Some(300));
        assert_eq!(overall.latest_date, Some(300));
    }

    #[test]
    fn test_schema_capabilities_default() {
        let caps = SchemaCapabilities::default();
        assert!(!caps.has_acquiredimage_guid);
        assert!(!caps.has_project_guid);
        assert!(!caps.has_target_guid);
    }

    #[test]
    fn test_schema_detection_new_schema() {
        // Test with the new schema database (has guid columns)
        let db_path = std::path::Path::new("schedulerdb-2.sqlite");
        if !db_path.exists() {
            eprintln!("Skipping test: schedulerdb-2.sqlite not found");
            return;
        }

        let conn = Connection::open(db_path).expect("Failed to open new schema database");
        let caps = SchemaCapabilities::detect(&conn);

        assert!(
            caps.has_acquiredimage_guid,
            "New schema should have acquiredimage.guid"
        );
        assert!(caps.has_project_guid, "New schema should have project.guid");
        assert!(caps.has_target_guid, "New schema should have target.guid");
    }

    #[test]
    fn scoped_image_query_filters_and_paginates_in_sql() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE project (
                Id INTEGER PRIMARY KEY, profileId TEXT NOT NULL,
                name TEXT NOT NULL, description TEXT
             );
             CREATE TABLE target (
                Id INTEGER PRIMARY KEY, name TEXT NOT NULL, active INTEGER NOT NULL,
                ra REAL, dec REAL, projectId INTEGER NOT NULL
             );
             CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, projectId INTEGER NOT NULL,
                targetId INTEGER NOT NULL, acquireddate INTEGER,
                filtername TEXT NOT NULL, gradingStatus INTEGER NOT NULL,
                metadata TEXT NOT NULL, rejectreason TEXT, profileId TEXT
             );
             INSERT INTO project VALUES (1, 'profile', 'Project', NULL);
             INSERT INTO target VALUES (10, 'First', 1, NULL, NULL, 1);
             INSERT INTO target VALUES (11, 'Second', 1, NULL, NULL, 1);
             INSERT INTO acquiredimage VALUES
                (1, 1, 10, 100, 'R', 0, '{}', NULL, 'profile'),
                (2, 1, 10, 200, 'G', 1, '{}', NULL, 'profile'),
                (3, 1, 11, 300, 'B', 2, '{}', NULL, 'profile');",
        )
        .unwrap();

        let db = Database::new(&conn);
        let target_rows =
            super::images::query_scoped(&db, None, None, Some(TargetId(10)), None, 0).unwrap();
        assert_eq!(
            target_rows
                .iter()
                .map(|(image, _, _)| image.id)
                .collect::<Vec<_>>(),
            [2, 1].map(ImageId)
        );

        let accepted = super::images::query_scoped(
            &db,
            Some(GradingStatus::Accepted),
            Some(ProjectId(1)),
            None,
            Some(1),
            0,
        )
        .unwrap();
        assert_eq!(accepted.len(), 1);
        assert_eq!(accepted[0].0.id, ImageId(2));

        let second_project_row =
            super::images::query_scoped(&db, None, Some(ProjectId(1)), None, Some(1), 1).unwrap();
        assert_eq!(second_project_row[0].0.id, ImageId(2));

        // Lights captured at the same time come newest id first, so a page
        // at a time reads each once.
        conn.execute_batch(
            "INSERT INTO acquiredimage VALUES
                (4, 1, 10, 200, 'R', 0, '{}', NULL, 'profile'),
                (5, 1, 10, 200, 'B', 0, '{}', NULL, 'profile');",
        )
        .unwrap();
        let paged: Vec<ImageId> = (0..5)
            .flat_map(|offset| {
                super::images::query_scoped(&db, None, None, Some(TargetId(10)), Some(1), offset)
                    .unwrap()
            })
            .map(|(image, _, _)| image.id)
            .collect();
        assert_eq!(paged, [5, 4, 2, 1].map(ImageId));
    }

    #[test]
    fn batch_grading_updates_mixed_statuses_in_one_transaction() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, projectId INTEGER NOT NULL,
                targetId INTEGER NOT NULL, acquireddate INTEGER,
                filtername TEXT NOT NULL, gradingStatus INTEGER NOT NULL,
                metadata TEXT NOT NULL, rejectreason TEXT, profileId TEXT,
                exposureId INTEGER DEFAULT 0
             );
             CREATE TABLE exposureplan (
                Id INTEGER PRIMARY KEY, profileId TEXT, exposure REAL,
                desired INTEGER, acquired INTEGER, accepted INTEGER,
                targetid INTEGER, exposureTemplateId INTEGER
             );
             INSERT INTO exposureplan VALUES (7, 'p', 300, 20, 3, 1, 10, 1);
             INSERT INTO acquiredimage VALUES
                (1, 1, 10, 100, 'R', 0, '{}', NULL, 'p', 7),
                (2, 1, 10, 200, 'G', 1, '{}', NULL, 'p', 7),
                (3, 1, 10, 300, 'B', 2, '{}', 'Clouds', 'p', 7);",
        )
        .unwrap();

        let db = Database::new(&conn);
        // The previous grades a batch handler returns for undo state.
        let before = super::images::by_ids(&db, &[ImageId(1), ImageId(2), ImageId(3)]).unwrap();
        assert_eq!(before.len(), 3);

        // Mixed statuses in one call — the shape an undo restore sends.
        super::grades::set_many(
            &db,
            &[
                (
                    ImageId(1),
                    GradingStatus::Rejected,
                    Some("Poor stars".to_string()),
                ),
                (
                    ImageId(2),
                    GradingStatus::Rejected,
                    Some("Poor stars".to_string()),
                ),
                (ImageId(3), GradingStatus::Accepted, None),
            ],
        )
        .unwrap();

        let after = super::images::by_ids(&db, &[ImageId(1), ImageId(2), ImageId(3)]).unwrap();
        let by_id: std::collections::HashMap<ImageId, _> =
            after.into_iter().map(|image| (image.id, image)).collect();
        assert_eq!(by_id[&ImageId(1)].grading_status, 2);
        assert_eq!(
            by_id[&ImageId(1)].reject_reason.as_deref(),
            Some("Poor stars")
        );
        assert_eq!(by_id[&ImageId(2)].grading_status, 2);
        assert_eq!(by_id[&ImageId(3)].grading_status, 1);
        assert_eq!(by_id[&ImageId(3)].reject_reason, None);

        // Target Scheduler plans against exposureplan.accepted, so grading
        // must reconcile it: exactly one image (id 3) is now accepted.
        let accepted: i64 = conn
            .query_row("SELECT accepted FROM exposureplan WHERE Id = 7", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(accepted, 1);

        // Single-image grading reconciles too.
        super::grades::set(&db, ImageId(2), GradingStatus::Accepted, None).unwrap();
        let accepted: i64 = conn
            .query_row("SELECT accepted FROM exposureplan WHERE Id = 7", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(accepted, 2);
    }

    #[test]
    fn reconciling_accepted_counts_skips_schemas_without_the_link() {
        // Pre-v17 schema: no exposureId column, nothing to maintain.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, gradingStatus INTEGER NOT NULL
             );
             CREATE TABLE exposureplan (Id INTEGER PRIMARY KEY, accepted INTEGER);",
        )
        .unwrap();
        assert_eq!(reconcile_accepted_counts(&conn).unwrap(), 0);
    }

    #[test]
    fn reconciling_accepted_counts_leaves_unlinked_legacy_rows_out() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, gradingStatus INTEGER NOT NULL,
                exposureId INTEGER DEFAULT 0
             );
             CREATE TABLE exposureplan (Id INTEGER PRIMARY KEY, accepted INTEGER);
             INSERT INTO exposureplan VALUES (1, 99), (2, NULL);
             INSERT INTO acquiredimage VALUES
                (1, 1, 1), (2, 1, 1), (3, 2, 1),
                (4, 1, 0),  -- legacy row: accepted but linked to no plan
                (5, 1, 2);",
        )
        .unwrap();
        let changed = reconcile_accepted_counts(&conn).unwrap();
        assert_eq!(changed, 2);
        let plan1: i64 = conn
            .query_row("SELECT accepted FROM exposureplan WHERE Id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        let plan2: i64 = conn
            .query_row("SELECT accepted FROM exposureplan WHERE Id = 2", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(plan1, 2);
        assert_eq!(plan2, 1);
    }

    #[test]
    fn query_indexes_are_created_once_and_turn_a_scan_into_a_search() {
        let conn = Connection::open_in_memory().unwrap();
        // A catalog exactly as Target Scheduler ships it: no index but the key.
        conn.execute_batch(
            "CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, projectId INTEGER NOT NULL,
                targetId INTEGER NOT NULL, acquireddate INTEGER,
                filtername TEXT, gradingStatus INTEGER NOT NULL
             );",
        )
        .unwrap();
        let plan = |sql: &str| -> String {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            stmt.query_map([], |row| row.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
                .join(" | ")
        };
        let by_target = "SELECT 1 FROM acquiredimage WHERE targetId = 1";
        assert!(plan(by_target).contains("SCAN"), "{}", plan(by_target));

        assert!(ensure_query_indexes(&conn).unwrap(), "there was work to do");
        let after = plan(by_target);
        assert!(
            after.contains("SEARCH") && after.contains("idx_psf_guard_acquiredimage_target"),
            "{after}"
        );
        let by_project = plan("SELECT 1 FROM acquiredimage WHERE projectId = 1");
        assert!(
            by_project.contains("SEARCH")
                && by_project.contains("idx_psf_guard_acquiredimage_project"),
            "{by_project}"
        );

        // The summaries never leave an index: per target, per project, the
        // whole catalog, the distinct filters, and the newest-first grid.
        for sql in [
            "SELECT targetId, MIN(acquireddate), MAX(acquireddate) FROM acquiredimage GROUP BY targetId",
            "SELECT targetId, filtername FROM acquiredimage WHERE filtername IS NOT NULL GROUP BY targetId, filtername",
            "SELECT COUNT(*), SUM(gradingStatus = 1), MIN(acquireddate), MAX(acquireddate) FROM acquiredimage WHERE projectId = 1",
            "SELECT COUNT(*), SUM(gradingStatus = 1), MIN(acquireddate), MAX(acquireddate) FROM acquiredimage",
            "SELECT DISTINCT filtername FROM acquiredimage WHERE filtername IS NOT NULL ORDER BY filtername",
        ] {
            let covering = plan(sql);
            assert!(covering.contains("COVERING INDEX"), "{sql}: {covering}");
        }
        let newest = plan("SELECT Id FROM acquiredimage ORDER BY acquireddate DESC LIMIT 50");
        assert!(
            newest.contains("idx_psf_guard_acquiredimage_date") && !newest.contains("TEMP B-TREE"),
            "{newest}"
        );

        // Idempotent: opening the same catalog again writes nothing.
        assert!(!ensure_query_indexes(&conn).unwrap());
    }

    #[test]
    fn query_indexes_skip_a_database_with_no_image_table() {
        // A registry can point at a file that is not a scheduler catalog, and
        // opening it must not fail or create tables.
        let conn = Connection::open_in_memory().unwrap();
        assert!(!ensure_query_indexes(&conn).unwrap());
    }

    #[test]
    fn query_indexes_are_named_so_their_owner_is_obvious() {
        // They live in someone else's schema, so they have to be traceable
        // back to us and safe to drop by hand.
        for (name, statement) in QUERY_INDEXES {
            assert!(name.starts_with("idx_psf_guard_"), "{name}");
            assert!(statement.contains("IF NOT EXISTS"), "{name}");
            assert!(statement.contains(name), "{name}");
        }
    }

    #[test]
    fn overview_reads_every_target_span_and_filter_set_in_one_pass() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, projectId INTEGER NOT NULL,
                targetId INTEGER NOT NULL, acquireddate INTEGER,
                filtername TEXT, gradingStatus INTEGER NOT NULL
             );
             INSERT INTO acquiredimage VALUES
                (1, 1, 10, 300, 'R',    0),
                (2, 1, 10, 100, 'Ha',   1),
                (3, 1, 10, 200, 'Ha',   2),
                (4, 2, 20, 150, NULL,   0),
                (5, 2, 20, 250, 'OIII', 1),
                (6, 2, 30, NULL, 'B',   0);",
        )
        .unwrap();

        let db = Database::new(&conn);

        let spans = super::targets::acquisition_spans(&db).unwrap();
        assert_eq!(spans.get(&TargetId(10)), Some(&(Some(100), Some(300))));
        assert_eq!(spans.get(&TargetId(20)), Some(&(Some(150), Some(250))));
        // A target whose only image carries no date still appears, with no span.
        assert_eq!(spans.get(&TargetId(30)), Some(&(None, None)));
        assert_eq!(spans.len(), 3);

        let filters = super::targets::filters(&db).unwrap();
        // Sorted and de-duplicated per target, as the per-target query was.
        assert_eq!(
            filters.get(&TargetId(10)).unwrap(),
            &vec!["Ha".to_string(), "R".to_string()]
        );
        // A NULL filter is left out rather than becoming an empty name.
        assert_eq!(
            filters.get(&TargetId(20)).unwrap(),
            &vec!["OIII".to_string()]
        );
        assert_eq!(filters.get(&TargetId(30)).unwrap(), &vec!["B".to_string()]);
    }

    #[test]
    fn overview_lookups_scan_the_image_table_once_each() {
        // Target Scheduler ships no index on acquiredimage, so every lookup
        // by targetId is a full scan. The overview used to run two of them
        // per target; the whole point of these two queries is that the cost
        // no longer multiplies by the number of targets.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, projectId INTEGER NOT NULL,
                targetId INTEGER NOT NULL, acquireddate INTEGER,
                filtername TEXT, gradingStatus INTEGER NOT NULL
             );",
        )
        .unwrap();
        let plan = |sql: &str| -> Vec<String> {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            stmt.query_map([], |row| row.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        for sql in [
            "SELECT targetId, MIN(acquireddate), MAX(acquireddate) FROM acquiredimage GROUP BY targetId",
            "SELECT targetId, filtername FROM acquiredimage WHERE filtername IS NOT NULL \
             GROUP BY targetId, filtername ORDER BY targetId, filtername",
        ] {
            let steps = plan(sql);
            let scans = steps
                .iter()
                .filter(|step| step.contains("SCAN") || step.contains("SEARCH"))
                .count();
            assert_eq!(scans, 1, "expected a single pass over acquiredimage: {steps:?}");
        }
    }

    #[test]
    fn recent_images_are_limited_and_sorted_per_project() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE target (
                Id INTEGER PRIMARY KEY, name TEXT NOT NULL, projectId INTEGER NOT NULL
             );
             CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, projectId INTEGER NOT NULL,
                targetId INTEGER NOT NULL, acquireddate INTEGER,
                filtername TEXT NOT NULL, gradingStatus INTEGER NOT NULL
             );
             INSERT INTO target VALUES
                (10, 'Alpha', 1),
                (20, 'Beta', 2);
             INSERT INTO acquiredimage VALUES
                (1, 1, 10, 100, 'R', 0),
                (2, 1, 10, 200, 'G', 1),
                (3, 1, 10, 300, 'B', 2),
                (4, 2, 20, 150, 'Ha', 0),
                (5, 2, 20, 250, 'OIII', 1);",
        )
        .unwrap();

        let db = Database::new(&conn);
        let rows = super::images::recent_by_project(&db, 2).unwrap();
        assert_eq!(
            rows.iter().map(|image| image.id).collect::<Vec<_>>(),
            vec![3, 2, 5, 4]
        );
        assert_eq!(rows[0].target_name, "Alpha");
        assert_eq!(rows[2].filter_name, "OIII");
        assert!(super::images::recent_by_project(&db, 0).unwrap().is_empty());
    }

    #[test]
    fn project_navigation_metadata_includes_state_and_latest_capture() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE project (Id INTEGER PRIMARY KEY, state INTEGER);
             CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, projectId INTEGER NOT NULL, acquireddate INTEGER
             );
             INSERT INTO project VALUES (1, 1), (2, 3);
             INSERT INTO acquiredimage VALUES (1, 1, 100), (2, 1, 300), (3, 2, 200);",
        )
        .unwrap();

        let db = Database::new(&conn);
        let metadata = super::projects::navigation_metadata(&db).unwrap();
        assert_eq!(metadata[&ProjectId(1)].state, 1);
        assert_eq!(metadata[&ProjectId(1)].latest_image_date, Some(300));
        assert_eq!(metadata[&ProjectId(2)].state, 3);
        assert_eq!(metadata[&ProjectId(2)].latest_image_date, Some(200));
    }

    #[test]
    fn project_navigation_metadata_defaults_state_for_old_schemas() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE project (Id INTEGER PRIMARY KEY);
             CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY, projectId INTEGER NOT NULL, acquireddate INTEGER
             );
             INSERT INTO project VALUES (1);
             INSERT INTO acquiredimage VALUES (1, 1, 100);",
        )
        .unwrap();

        let db = Database::new(&conn);
        let metadata = super::projects::navigation_metadata(&db).unwrap();
        assert_eq!(metadata[&ProjectId(1)].state, 1);
        assert_eq!(metadata[&ProjectId(1)].latest_image_date, Some(100));
    }

    #[test]
    fn project_picker_navigation_does_not_require_the_acquisition_table() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE project (
                Id INTEGER PRIMARY KEY,
                profileId TEXT NOT NULL,
                name TEXT NOT NULL,
                description TEXT,
                state INTEGER
             );
             INSERT INTO project VALUES
                (2, 'rig', 'Closed', NULL, 3),
                (1, 'rig', 'Active', 'description', 1);",
        )
        .unwrap();

        let projects = super::projects::for_navigation(&Database::new(&conn)).unwrap();
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0].0.project.name, "Active");
        assert_eq!(projects[0].1, 1);
        assert_eq!(projects[1].0.project.name, "Closed");
        assert_eq!(projects[1].1, 3);
    }

    #[test]
    fn target_navigation_does_not_require_the_acquisition_table() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE target (
                Id INTEGER PRIMARY KEY,
                projectId INTEGER NOT NULL,
                name TEXT NOT NULL,
                active INTEGER NOT NULL
             );
             INSERT INTO target VALUES
                (20, 2, 'Zeta Field', 0),
                (10, 1, 'Alpha Field', 1);",
        )
        .unwrap();

        let db = Database::new(&conn);
        let targets = super::targets::navigation(&db).unwrap();
        assert_eq!(
            targets,
            vec![
                TargetNavigation {
                    id: TargetId(10),
                    project_id: ProjectId(1),
                    name: "Alpha Field".into(),
                    active: true,
                },
                TargetNavigation {
                    id: TargetId(20),
                    project_id: ProjectId(2),
                    name: "Zeta Field".into(),
                    active: false,
                },
            ]
        );
    }

    #[test]
    fn test_database_queries_new_schema() {
        let db_path = std::path::Path::new("schedulerdb-2.sqlite");
        if !db_path.exists() {
            eprintln!("Skipping test: schedulerdb-2.sqlite not found");
            return;
        }

        let conn = Connection::open(db_path).expect("Failed to open new schema database");
        let db = Database::new(&conn);

        // Verify schema detection
        assert!(db.schema.has_acquiredimage_guid);

        // Test basic queries work
        let projects = super::projects::all(&db).expect("Failed to get projects");
        assert!(!projects.is_empty(), "Should have projects");

        let stats = super::stats::overall(&db).expect("Failed to get stats");
        assert!(stats.total_images > 0, "Should have images");

        // Test image queries include guid
        let targets = super::targets::with_project_info(&db).expect("Failed to get targets");
        assert!(!targets.is_empty(), "Should have targets with images");
    }
}
