use crate::models::{
    AcquiredImage, GradingStatus, OverallDesiredStats, OverallStats, Profile, Project,
    ProjectDesiredStats, ProjectNavigationMetadata, ProjectOverviewStats, ProjectWithProfile,
    RecentImageSummary, Target, TargetNavigation, TargetWithDesiredStats, TargetWithStats,
};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use std::collections::HashMap;

/// Earliest and latest acquisition for one target, in Unix seconds. Either
/// end is `None` when the target has no dated images.
type AcquisitionSpan = (Option<i64>, Option<i64>);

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

/// Database access layer for PSF Guard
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

    /// Get schema capabilities for this database
    pub fn schema_capabilities(&self) -> &SchemaCapabilities {
        &self.schema
    }

    // Profile queries
    pub fn get_all_profiles(&self) -> Result<Vec<Profile>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT profileId FROM project WHERE profileId IS NOT NULL ORDER BY profileId",
        )?;

        let profiles = stmt
            .query_map([], |row| {
                let profile_id: String = row.get(0)?;
                Ok(Profile {
                    id: profile_id.clone(),
                    name: profile_id, // Use ID as name since we don't have a separate profile table
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(profiles)
    }

    pub fn get_profile_count(&self) -> Result<i32> {
        let mut stmt = self
            .conn
            .prepare("SELECT COUNT(DISTINCT profileId) FROM project WHERE profileId IS NOT NULL")?;
        let count = stmt.query_row([], |row| row.get::<_, i32>(0))?;
        Ok(count)
    }

    // Project queries
    pub fn get_all_projects(&self) -> Result<Vec<Project>> {
        let query = if self.schema.has_project_guid {
            "SELECT Id, profileId, name, description, guid FROM project ORDER BY name"
        } else {
            "SELECT Id, profileId, name, description FROM project ORDER BY name"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_project_guid;

        let projects = stmt
            .query_map([], |row| {
                Ok(Project {
                    id: row.get(0)?,
                    profile_id: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                    guid: if has_guid { row.get(4)? } else { None },
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(projects)
    }

    pub fn get_projects_with_images(&self) -> Result<Vec<Project>> {
        let query = if self.schema.has_project_guid {
            "SELECT DISTINCT p.Id, p.profileId, p.name, p.description, p.guid
             FROM project p
             INNER JOIN acquiredimage ai ON p.Id = ai.projectId
             ORDER BY p.name"
        } else {
            "SELECT DISTINCT p.Id, p.profileId, p.name, p.description
             FROM project p
             INNER JOIN acquiredimage ai ON p.Id = ai.projectId
             ORDER BY p.name"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_project_guid;

        let projects = stmt
            .query_map([], |row| {
                Ok(Project {
                    id: row.get(0)?,
                    profile_id: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                    guid: if has_guid { row.get(4)? } else { None },
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(projects)
    }

    pub fn get_projects_with_profile_info(&self) -> Result<Vec<ProjectWithProfile>> {
        let query = if self.schema.has_project_guid {
            "SELECT Id, profileId, name, description, guid FROM project ORDER BY profileId, name"
        } else {
            "SELECT Id, profileId, name, description FROM project ORDER BY profileId, name"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_project_guid;

        let projects = stmt
            .query_map([], |row| {
                let project = Project {
                    id: row.get(0)?,
                    profile_id: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                    guid: if has_guid { row.get(4)? } else { None },
                };
                Ok(ProjectWithProfile {
                    profile_name: project.profile_id.clone(), // Use profile_id as name
                    project,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(projects)
    }

    /// Load project identity and scheduler state for the header picker.
    ///
    /// This stays on the small `project` table. The file cache supplies latest
    /// capture dates after its existing background image walk.
    /// Project names that appear under more than one profile — the only
    /// case where a profile tag on the display name disambiguates anything.
    pub fn ambiguous_project_names(&self) -> Result<std::collections::HashSet<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT name FROM project GROUP BY name HAVING COUNT(DISTINCT profileid) > 1",
        )?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        Ok(names)
    }

    pub fn get_projects_for_navigation(&self) -> Result<Vec<(ProjectWithProfile, i32)>> {
        let guid = if self.schema.has_project_guid {
            ", guid"
        } else {
            ""
        };
        let state = if self.schema.has_project_state {
            "COALESCE(state, 1)"
        } else {
            "1"
        };
        let query = format!(
            "SELECT Id, profileId, name, description{guid}, {state}
             FROM project
             ORDER BY profileId, name"
        );
        let mut stmt = self.conn.prepare(&query)?;
        let has_guid = self.schema.has_project_guid;
        let projects = stmt
            .query_map([], |row| {
                let project = Project {
                    id: row.get(0)?,
                    profile_id: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                    guid: if has_guid { row.get(4)? } else { None },
                };
                let state_column = if has_guid { 5 } else { 4 };
                Ok((
                    ProjectWithProfile {
                        profile_name: project.profile_id.clone(),
                        project,
                    },
                    row.get(state_column)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(projects)
    }

    pub fn get_projects_with_images_and_profile_info(&self) -> Result<Vec<ProjectWithProfile>> {
        let query = if self.schema.has_project_guid {
            "SELECT DISTINCT p.Id, p.profileId, p.name, p.description, p.guid
             FROM project p
             INNER JOIN acquiredimage ai ON p.Id = ai.projectId
             ORDER BY p.profileId, p.name"
        } else {
            "SELECT DISTINCT p.Id, p.profileId, p.name, p.description
             FROM project p
             INNER JOIN acquiredimage ai ON p.Id = ai.projectId
             ORDER BY p.profileId, p.name"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_project_guid;

        let projects = stmt
            .query_map([], |row| {
                let project = Project {
                    id: row.get(0)?,
                    profile_id: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                    guid: if has_guid { row.get(4)? } else { None },
                };
                Ok(ProjectWithProfile {
                    profile_name: project.profile_id.clone(), // Use profile_id as name
                    project,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(projects)
    }

    /// Load the scheduler state and last captured frame for every project.
    ///
    /// Older and lightweight databases may not have the scheduler `state`
    /// column. Treat those projects as active instead of hiding them.
    pub fn get_project_navigation_metadata(
        &self,
    ) -> Result<HashMap<crate::ids::ProjectId, ProjectNavigationMetadata>> {
        let state = if self.schema.has_project_state {
            "COALESCE(p.state, 1)"
        } else {
            "1"
        };
        let query = format!(
            "SELECT p.Id, {state}, MAX(ai.acquireddate)
             FROM project p
             LEFT JOIN acquiredimage ai ON ai.projectId = p.Id
             GROUP BY p.Id"
        );
        let mut stmt = self.conn.prepare(&query)?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, crate::ids::ProjectId>(0)?,
                ProjectNavigationMetadata {
                    state: row.get(1)?,
                    latest_image_date: row.get(2)?,
                },
            ))
        })?;

        Ok(rows.collect::<Result<HashMap<_, _>, _>>()?)
    }

    pub fn find_project_id_by_name(&self, name: &str) -> Result<crate::ids::ProjectId> {
        let mut stmt = self.conn.prepare("SELECT Id FROM project WHERE name = ?")?;
        stmt.query_row([name], |row| row.get(0))
            .with_context(|| format!("Project '{}' not found", name))
    }

    // Target queries
    /// Load the small target fields needed by the cross-project picker.
    ///
    /// This query must stay independent of `acquiredimage`: the header polls
    /// it for every configured database, including databases on slow storage.
    pub fn get_target_navigation(&self) -> Result<Vec<TargetNavigation>> {
        let mut stmt = self.conn.prepare(
            "SELECT Id, projectId, name, active
             FROM target
             ORDER BY name",
        )?;
        let targets = stmt
            .query_map([], |row| {
                Ok(TargetNavigation {
                    id: row.get(0)?,
                    project_id: row.get(1)?,
                    name: row.get(2)?,
                    active: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(targets)
    }

    pub fn get_targets_with_stats(
        &self,
        project_id: crate::ids::ProjectId,
    ) -> Result<Vec<(Target, i32, i32, i32)>> {
        let query = if self.schema.has_target_guid {
            "SELECT t.Id, t.name, t.active, t.ra, t.dec, t.guid,
                    COUNT(ai.Id) as image_count,
                    SUM(CASE WHEN ai.gradingStatus = 1 THEN 1 ELSE 0 END) as accepted_count,
                    SUM(CASE WHEN ai.gradingStatus = 2 THEN 1 ELSE 0 END) as rejected_count
             FROM target t
             LEFT JOIN acquiredimage ai ON t.Id = ai.targetId
             WHERE t.projectid = ?
             GROUP BY t.Id, t.name, t.active, t.ra, t.dec, t.guid
             ORDER BY t.name"
        } else {
            "SELECT t.Id, t.name, t.active, t.ra, t.dec,
                    COUNT(ai.Id) as image_count,
                    SUM(CASE WHEN ai.gradingStatus = 1 THEN 1 ELSE 0 END) as accepted_count,
                    SUM(CASE WHEN ai.gradingStatus = 2 THEN 1 ELSE 0 END) as rejected_count
             FROM target t
             LEFT JOIN acquiredimage ai ON t.Id = ai.targetId
             WHERE t.projectid = ?
             GROUP BY t.Id, t.name, t.active, t.ra, t.dec
             ORDER BY t.name"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_target_guid;

        let targets = stmt
            .query_map([project_id], |row| {
                let (guid, offset) = if has_guid {
                    (row.get(5)?, 6)
                } else {
                    (None, 5)
                };
                Ok((
                    Target {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        active: row.get(2)?,
                        ra: row.get(3)?,
                        dec: row.get(4)?,
                        project_id,
                        guid,
                    },
                    row.get::<_, i32>(offset)?,     // image_count
                    row.get::<_, i32>(offset + 1)?, // accepted_count
                    row.get::<_, i32>(offset + 2)?, // rejected_count
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(targets)
    }

    pub fn get_targets_with_images(
        &self,
        project_id: crate::ids::ProjectId,
    ) -> Result<Vec<(Target, i32, i32, i32)>> {
        let query = if self.schema.has_target_guid {
            "SELECT t.Id, t.name, t.active, t.ra, t.dec, t.guid,
                    COUNT(ai.Id) as image_count,
                    SUM(CASE WHEN ai.gradingStatus = 1 THEN 1 ELSE 0 END) as accepted_count,
                    SUM(CASE WHEN ai.gradingStatus = 2 THEN 1 ELSE 0 END) as rejected_count
             FROM target t
             INNER JOIN acquiredimage ai ON t.Id = ai.targetId
             WHERE t.projectid = ?
             GROUP BY t.Id, t.name, t.active, t.ra, t.dec, t.guid
             HAVING COUNT(ai.Id) > 0
             ORDER BY t.name"
        } else {
            "SELECT t.Id, t.name, t.active, t.ra, t.dec,
                    COUNT(ai.Id) as image_count,
                    SUM(CASE WHEN ai.gradingStatus = 1 THEN 1 ELSE 0 END) as accepted_count,
                    SUM(CASE WHEN ai.gradingStatus = 2 THEN 1 ELSE 0 END) as rejected_count
             FROM target t
             INNER JOIN acquiredimage ai ON t.Id = ai.targetId
             WHERE t.projectid = ?
             GROUP BY t.Id, t.name, t.active, t.ra, t.dec
             HAVING COUNT(ai.Id) > 0
             ORDER BY t.name"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_target_guid;

        let targets = stmt
            .query_map([project_id], |row| {
                let (guid, offset) = if has_guid {
                    (row.get(5)?, 6)
                } else {
                    (None, 5)
                };
                Ok((
                    Target {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        active: row.get(2)?,
                        ra: row.get(3)?,
                        dec: row.get(4)?,
                        project_id,
                        guid,
                    },
                    row.get::<_, i32>(offset)?,     // image_count
                    row.get::<_, i32>(offset + 1)?, // accepted_count
                    row.get::<_, i32>(offset + 2)?, // rejected_count
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(targets)
    }

    // Image queries
    pub fn get_images_by_project_id(
        &self,
        project_id: crate::ids::ProjectId,
    ) -> Result<Vec<(AcquiredImage, String, String)>> {
        let query = if self.schema.has_acquiredimage_guid {
            "SELECT ai.Id, ai.projectId, ai.targetId, ai.acquireddate, ai.filtername,
                    ai.gradingStatus, ai.metadata, ai.rejectreason, ai.profileId, ai.guid,
                    p.name as project_name, t.name as target_name
             FROM acquiredimage ai
             JOIN project p ON ai.projectId = p.Id
             JOIN target t ON ai.targetId = t.Id
             WHERE ai.projectId = ?
             ORDER BY ai.acquireddate DESC"
        } else {
            "SELECT ai.Id, ai.projectId, ai.targetId, ai.acquireddate, ai.filtername,
                    ai.gradingStatus, ai.metadata, ai.rejectreason, ai.profileId,
                    p.name as project_name, t.name as target_name
             FROM acquiredimage ai
             JOIN project p ON ai.projectId = p.Id
             JOIN target t ON ai.targetId = t.Id
             WHERE ai.projectId = ?
             ORDER BY ai.acquireddate DESC"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_acquiredimage_guid;

        let rows = stmt.query_map([project_id], |row| {
            let (guid, offset) = if has_guid {
                (row.get(9)?, 10)
            } else {
                (None, 9)
            };
            let image = AcquiredImage {
                id: row.get(0)?,
                project_id: row.get(1)?,
                target_id: row.get(2)?,
                acquired_date: row.get(3)?,
                filter_name: row.get(4)?,
                grading_status: row.get(5)?,
                metadata: row.get(6)?,
                reject_reason: row.get(7)?,
                profile_id: row.get(8).unwrap_or_default(),
                guid,
            };
            let project_name: String = row.get(offset)?;
            let target_name: String = row.get(offset + 1)?;
            Ok((image, project_name, target_name))
        })?;

        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.into())
    }

    /// Query images by numeric project/target scope and apply pagination in
    /// SQLite. Server routes use numeric IDs, so this avoids loading and
    /// decoding every image in the scheduler database before filtering.
    pub fn query_images_scoped(
        &self,
        status_filter: Option<GradingStatus>,
        project_id: Option<crate::ids::ProjectId>,
        target_id: Option<crate::ids::TargetId>,
        limit: Option<usize>,
        offset: usize,
    ) -> Result<Vec<(AcquiredImage, String, String)>> {
        let has_guid = self.schema.has_acquiredimage_guid;
        let base_select = if has_guid {
            "SELECT ai.Id, ai.projectId, ai.targetId, ai.acquireddate, ai.filtername,
                    ai.gradingStatus, ai.metadata, ai.rejectreason, ai.profileId, ai.guid,
                    p.name as project_name, t.name as target_name
             FROM acquiredimage ai
             JOIN project p ON ai.projectId = p.Id
             JOIN target t ON ai.targetId = t.Id
             WHERE 1=1"
        } else {
            "SELECT ai.Id, ai.projectId, ai.targetId, ai.acquireddate, ai.filtername,
                    ai.gradingStatus, ai.metadata, ai.rejectreason, ai.profileId,
                    p.name as project_name, t.name as target_name
             FROM acquiredimage ai
             JOIN project p ON ai.projectId = p.Id
             JOIN target t ON ai.targetId = t.Id
             WHERE 1=1"
        };
        let mut query = String::from(base_select);
        let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        if let Some(status) = status_filter {
            query.push_str(" AND ai.gradingStatus = ?");
            params.push(Box::new(status as i32));
        }
        if let Some(project_id) = project_id {
            query.push_str(" AND ai.projectId = ?");
            params.push(Box::new(project_id));
        }
        if let Some(target_id) = target_id {
            query.push_str(" AND ai.targetId = ?");
            params.push(Box::new(target_id));
        }

        // The id breaks ties, so pages read one after another neither
        // repeat nor skip lights captured at the same time.
        query.push_str(" ORDER BY ai.acquireddate DESC, ai.Id DESC");
        if let Some(limit) = limit {
            query.push_str(" LIMIT ? OFFSET ?");
            params.push(Box::new(limit as i64));
            params.push(Box::new(offset as i64));
        }

        let mut stmt = self.conn.prepare(&query)?;
        let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let images = stmt
            .query_map(param_refs.as_slice(), |row| {
                let (guid, name_offset) = if has_guid {
                    (row.get(9)?, 10)
                } else {
                    (None, 9)
                };
                Ok((
                    AcquiredImage {
                        id: row.get(0)?,
                        project_id: row.get(1)?,
                        target_id: row.get(2)?,
                        acquired_date: row.get(3)?,
                        filter_name: row.get(4)?,
                        grading_status: row.get(5)?,
                        metadata: row.get(6)?,
                        reject_reason: row.get(7)?,
                        profile_id: row.get(8)?,
                        guid,
                    },
                    row.get::<_, String>(name_offset)?,
                    row.get::<_, String>(name_offset + 1)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(images)
    }

    /// Fetch the newest few images for every project in one query.
    ///
    /// The overview uses these small records for its thumbnail strip. Keeping
    /// this as one ranked query avoids a request and a SQLite round trip for
    /// each project.
    pub fn get_recent_images_by_project(
        &self,
        limit_per_project: usize,
    ) -> Result<Vec<RecentImageSummary>> {
        if limit_per_project == 0 {
            return Ok(Vec::new());
        }

        let mut stmt = self.conn.prepare(
            "SELECT Id, projectId, targetId, target_name, acquireddate,
                    filtername, gradingStatus
             FROM (
                 SELECT ai.Id, ai.projectId, ai.targetId, t.name AS target_name,
                        ai.acquireddate, ai.filtername, ai.gradingStatus,
                        ROW_NUMBER() OVER (
                            PARTITION BY ai.projectId
                            ORDER BY ai.acquireddate DESC, ai.Id DESC
                        ) AS recent_rank
                 FROM acquiredimage ai
                 JOIN target t ON ai.targetId = t.Id
             )
             WHERE recent_rank <= ?
             ORDER BY projectId, acquireddate DESC, Id DESC",
        )?;

        let rows = stmt.query_map([limit_per_project as i64], |row| {
            Ok(RecentImageSummary {
                id: row.get(0)?,
                project_id: row.get(1)?,
                target_id: row.get(2)?,
                target_name: row.get(3)?,
                acquired_date: row.get(4)?,
                filter_name: row.get(5)?,
                grading_status: row.get(6)?,
            })
        })?;

        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn query_images(
        &self,
        status_filter: Option<GradingStatus>,
        project_filter: Option<&str>,
        target_filter: Option<&str>,
        date_cutoff: Option<i64>,
    ) -> Result<Vec<(AcquiredImage, String, String)>> {
        let has_guid = self.schema.has_acquiredimage_guid;
        let base_select = if has_guid {
            "SELECT ai.Id, ai.projectId, ai.targetId, ai.acquireddate, ai.filtername,
                    ai.gradingStatus, ai.metadata, ai.rejectreason, ai.profileId, ai.guid,
                    p.name as project_name, t.name as target_name
             FROM acquiredimage ai
             JOIN project p ON ai.projectId = p.Id
             JOIN target t ON ai.targetId = t.Id
             WHERE 1=1"
        } else {
            "SELECT ai.Id, ai.projectId, ai.targetId, ai.acquireddate, ai.filtername,
                    ai.gradingStatus, ai.metadata, ai.rejectreason, ai.profileId,
                    p.name as project_name, t.name as target_name
             FROM acquiredimage ai
             JOIN project p ON ai.projectId = p.Id
             JOIN target t ON ai.targetId = t.Id
             WHERE 1=1"
        };
        let mut query = String::from(base_select);

        let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        if let Some(status) = status_filter {
            query.push_str(" AND ai.gradingStatus = ?");
            params.push(Box::new(status as i32));
        }

        if let Some(project) = project_filter {
            query.push_str(" AND p.name LIKE ?");
            params.push(Box::new(format!("%{}%", project)));
        }

        if let Some(target) = target_filter {
            query.push_str(" AND t.name LIKE ?");
            params.push(Box::new(format!("%{}%", target)));
        }

        if let Some(cutoff) = date_cutoff {
            query.push_str(" AND ai.acquireddate >= ?");
            params.push(Box::new(cutoff));
        }

        query.push_str(" ORDER BY ai.acquireddate DESC");

        let mut stmt = self.conn.prepare(&query)?;
        let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();

        let images = stmt
            .query_map(param_refs.as_slice(), |row| {
                let (guid, offset) = if has_guid {
                    (row.get(9)?, 10)
                } else {
                    (None, 9)
                };
                Ok((
                    AcquiredImage {
                        id: row.get(0)?,
                        project_id: row.get(1)?,
                        target_id: row.get(2)?,
                        acquired_date: row.get(3)?,
                        filter_name: row.get(4)?,
                        grading_status: row.get(5)?,
                        metadata: row.get(6)?,
                        reject_reason: row.get(7)?,
                        profile_id: row.get(8)?,
                        guid,
                    },
                    row.get::<_, String>(offset)?,     // project_name
                    row.get::<_, String>(offset + 1)?, // target_name
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(images)
    }

    pub fn get_images_by_ids(&self, ids: &[crate::ids::ImageId]) -> Result<Vec<AcquiredImage>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }

        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let has_guid = self.schema.has_acquiredimage_guid;
        let query = if has_guid {
            format!(
                "SELECT Id, projectId, targetId, acquireddate, filtername,
                        gradingStatus, metadata, rejectreason, profileId, guid
                 FROM acquiredimage
                 WHERE Id IN ({})",
                placeholders
            )
        } else {
            format!(
                "SELECT Id, projectId, targetId, acquireddate, filtername,
                        gradingStatus, metadata, rejectreason, profileId
                 FROM acquiredimage
                 WHERE Id IN ({})",
                placeholders
            )
        };

        let mut stmt = self.conn.prepare(&query)?;
        let params: Vec<&dyn rusqlite::ToSql> =
            ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();

        let images = stmt
            .query_map(params.as_slice(), |row| {
                Ok(AcquiredImage {
                    id: row.get(0)?,
                    project_id: row.get(1)?,
                    target_id: row.get(2)?,
                    acquired_date: row.get(3)?,
                    filter_name: row.get(4)?,
                    grading_status: row.get(5)?,
                    metadata: row.get(6)?,
                    reject_reason: row.get(7)?,
                    profile_id: row.get(8)?,
                    guid: if has_guid { row.get(9)? } else { None },
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(images)
    }

    pub fn get_targets_by_ids(&self, ids: &[crate::ids::TargetId]) -> Result<Vec<Target>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }

        let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
        let has_guid = self.schema.has_target_guid;
        let query = if has_guid {
            format!(
                "SELECT Id, projectId, name, active, ra, dec, guid
                 FROM target
                 WHERE Id IN ({})",
                placeholders
            )
        } else {
            format!(
                "SELECT Id, projectId, name, active, ra, dec
                 FROM target
                 WHERE Id IN ({})",
                placeholders
            )
        };

        let mut stmt = self.conn.prepare(&query)?;
        let params: Vec<&dyn rusqlite::ToSql> =
            ids.iter().map(|id| id as &dyn rusqlite::ToSql).collect();

        let targets = stmt
            .query_map(params.as_slice(), |row| {
                Ok(Target {
                    id: row.get(0)?,
                    project_id: row.get(1)?,
                    name: row.get(2)?,
                    active: row.get(3)?,
                    ra: row.get(4)?,
                    dec: row.get(5)?,
                    guid: if has_guid { row.get(6)? } else { None },
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(targets)
    }

    // Update queries
    pub fn update_grading_status(
        &self,
        image_id: crate::ids::ImageId,
        status: GradingStatus,
        reject_reason: Option<&str>,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE acquiredimage
             SET gradingStatus = ?, rejectreason = ?
             WHERE Id = ?",
            params![status as i32, reject_reason, image_id],
        )?;
        reconcile_accepted_counts(&tx)?;
        record_rejection_times(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn batch_update_grading_status(
        &self,
        updates: &[(crate::ids::ImageId, GradingStatus, Option<String>)],
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;

        for (id, status, reason) in updates {
            tx.execute(
                "UPDATE acquiredimage
                 SET gradingStatus = ?, rejectreason = ?
                 WHERE Id = ?",
                params![*status as i32, reason.as_deref(), id],
            )?;
        }

        reconcile_accepted_counts(&tx)?;
        record_rejection_times(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Replace an image's metadata JSON, but only while the row still holds
    /// the metadata the caller read. A concurrent writer (grading sync, a
    /// N.I.N.A. instance sharing the DB) wins and the fill is skipped.
    /// Returns true when the row was updated.
    pub fn update_image_metadata_if_unchanged(
        &self,
        image_id: crate::ids::ImageId,
        expected_metadata: &str,
        new_metadata: &str,
    ) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE acquiredimage SET metadata = ? WHERE Id = ? AND metadata = ?",
            params![new_metadata, image_id, expected_metadata],
        )?;
        Ok(changed > 0)
    }

    // ── Organize: correct imported project/target groupings ────────────────

    /// Rename a project. Returns false when no such project exists.
    pub fn rename_project(&self, project_id: crate::ids::ProjectId, name: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE project SET name = ? WHERE Id = ?",
            params![name, project_id],
        )?;
        Ok(changed > 0)
    }

    /// Rename a target. Returns false when no such target exists.
    pub fn rename_target(&self, target_id: crate::ids::TargetId, name: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE target SET name = ? WHERE Id = ?",
            params![name, target_id],
        )?;
        Ok(changed > 0)
    }

    /// Update Target Scheduler framing fields without changing the target's
    /// project or the image rows which refer to it.
    pub fn update_target_scheduler_fields(
        &self,
        target_id: crate::ids::TargetId,
        fields: &TargetSchedulerFields,
    ) -> Result<bool> {
        let TargetSchedulerFields {
            active,
            ra_hours,
            dec_degrees,
            epoch_code,
            rotation,
            roi,
        } = *fields;
        let changed = self.conn.execute(
            "UPDATE target SET active = COALESCE(?1, active), ra = COALESCE(?2, ra),
                dec = COALESCE(?3, dec), epochcode = COALESCE(?4, epochcode),
                rotation = COALESCE(?5, rotation), roi = COALESCE(?6, roi)
             WHERE Id = ?7",
            params![
                active.map(i32::from),
                ra_hours,
                dec_degrees,
                epoch_code,
                rotation,
                roi,
                target_id,
            ],
        )?;
        Ok(changed > 0)
    }

    fn project_profile(&self, project_id: crate::ids::ProjectId) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn
            .query_row(
                "SELECT profileId FROM project WHERE Id = ?",
                params![project_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Merge one project into another (same profile): every target and
    /// acquired image moves to `into_project_id`, then the emptied source
    /// project and its rule weights are deleted.
    ///
    /// Returns (targets moved, images moved).
    pub fn merge_projects(
        &self,
        source_project_id: crate::ids::ProjectId,
        into_project_id: crate::ids::ProjectId,
    ) -> Result<(usize, usize)> {
        if source_project_id == into_project_id {
            anyhow::bail!("cannot merge a project into itself");
        }
        let source_profile = self
            .project_profile(source_project_id)?
            .ok_or_else(|| anyhow::anyhow!("project {} not found", source_project_id))?;
        let dest_profile = self
            .project_profile(into_project_id)?
            .ok_or_else(|| anyhow::anyhow!("project {} not found", into_project_id))?;
        if source_profile != dest_profile {
            anyhow::bail!("cannot merge projects across profiles");
        }

        let tx = self.conn.unchecked_transaction()?;
        let targets = tx.execute(
            "UPDATE target SET projectid = ? WHERE projectid = ?",
            params![into_project_id, source_project_id],
        )?;
        let images = tx.execute(
            "UPDATE acquiredimage SET projectId = ? WHERE projectId = ?",
            params![into_project_id, source_project_id],
        )?;
        tx.execute(
            "DELETE FROM ruleweight WHERE projectid = ?",
            params![source_project_id],
        )?;
        tx.execute(
            "DELETE FROM project WHERE Id = ?",
            params![source_project_id],
        )?;
        tx.commit()?;
        Ok((targets, images))
    }

    pub fn reset_grading_status(
        &self,
        mode: &str,
        date_cutoff: i64,
        project_filter: Option<&str>,
        target_filter: Option<&str>,
    ) -> Result<usize> {
        let mut query = String::from(
            "UPDATE acquiredimage 
             SET gradingStatus = 0, rejectreason = NULL 
             WHERE acquireddate >= ?",
        );

        let mut params: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(date_cutoff)];

        if let Some(project) = project_filter {
            query.push_str(" AND projectId IN (SELECT Id FROM project WHERE name LIKE ?)");
            params.push(Box::new(format!("%{}%", project)));
        }

        if let Some(target) = target_filter {
            query.push_str(" AND targetId IN (SELECT Id FROM target WHERE name LIKE ?)");
            params.push(Box::new(format!("%{}%", target)));
        }

        // For automatic mode, only reset non-manual rejections
        if mode == "automatic" {
            query.push_str(" AND (gradingStatus != 2 OR rejectreason NOT LIKE '%Manual%')");
        }

        let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let count = self.conn.execute(&query, param_refs.as_slice())?;
        reconcile_accepted_counts(self.conn)?;
        record_rejection_times(self.conn)?;

        Ok(count)
    }

    pub fn count_images_to_reset(
        &self,
        mode: &str,
        date_cutoff: i64,
        project_filter: Option<&str>,
        target_filter: Option<&str>,
    ) -> Result<usize> {
        let mut query = String::from(
            "SELECT COUNT(*) 
             FROM acquiredimage 
             WHERE acquireddate >= ?",
        );

        let mut params: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(date_cutoff)];

        if let Some(project) = project_filter {
            query.push_str(" AND projectId IN (SELECT Id FROM project WHERE name LIKE ?)");
            params.push(Box::new(format!("%{}%", project)));
        }

        if let Some(target) = target_filter {
            query.push_str(" AND targetId IN (SELECT Id FROM target WHERE name LIKE ?)");
            params.push(Box::new(format!("%{}%", target)));
        }

        if mode == "automatic" {
            query.push_str(" AND (gradingStatus != 2 OR rejectreason NOT LIKE '%Manual%')");
        }

        query.push_str(" AND gradingStatus != 0");

        let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
        // rusqlite 0.40 dropped the `usize: FromSql` impl; read as i64 and cast.
        let count: i64 = self
            .conn
            .query_row(&query, param_refs.as_slice(), |row| row.get(0))?;

        Ok(count as usize)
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

    // Overview and statistics methods
    pub fn get_project_overview_stats(
        &self,
        project_id: crate::ids::ProjectId,
    ) -> Result<ProjectOverviewStats> {
        let mut stmt = self.conn.prepare(
            "SELECT 
                COUNT(*) as total_images,
                COALESCE(SUM(CASE WHEN gradingStatus = 1 THEN 1 ELSE 0 END), 0) as accepted,
                COALESCE(SUM(CASE WHEN gradingStatus = 2 THEN 1 ELSE 0 END), 0) as rejected,
                COALESCE(SUM(CASE WHEN gradingStatus = 0 THEN 1 ELSE 0 END), 0) as pending,
                MIN(acquireddate) as earliest_date,
                MAX(acquireddate) as latest_date
             FROM acquiredimage 
             WHERE projectId = ?",
        )?;

        let (total, accepted, rejected, pending, earliest, latest) =
            stmt.query_row([project_id], |row| {
                Ok((
                    row.get::<_, i32>(0)?,
                    row.get::<_, i32>(1)?,
                    row.get::<_, i32>(2)?,
                    row.get::<_, i32>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                ))
            })?;

        // Get unique filters for this project
        let mut filter_stmt = self.conn.prepare(
            "SELECT DISTINCT filtername FROM acquiredimage WHERE projectId = ? AND filtername IS NOT NULL ORDER BY filtername",
        )?;
        let filters: Vec<String> = filter_stmt
            .query_map([project_id], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(ProjectOverviewStats {
            total_images: total,
            accepted_images: accepted,
            rejected_images: rejected,
            pending_images: pending,
            filters_used: filters,
            earliest_date: earliest,
            latest_date: latest,
        })
    }

    pub fn get_target_count_for_project(&self, project_id: crate::ids::ProjectId) -> Result<i32> {
        let mut stmt = self
            .conn
            .prepare("SELECT COUNT(*) FROM target WHERE projectId = ?")?;
        let count = stmt.query_row([project_id], |row| row.get::<_, i32>(0))?;
        Ok(count)
    }

    pub fn get_overall_statistics(&self) -> Result<OverallStats> {
        // Get overall image statistics
        let mut stmt = self.conn.prepare(
            "SELECT 
                COUNT(*) as total_images,
                COALESCE(SUM(CASE WHEN gradingStatus = 1 THEN 1 ELSE 0 END), 0) as accepted,
                COALESCE(SUM(CASE WHEN gradingStatus = 2 THEN 1 ELSE 0 END), 0) as rejected,
                COALESCE(SUM(CASE WHEN gradingStatus = 0 THEN 1 ELSE 0 END), 0) as pending,
                MIN(acquireddate) as earliest_date,
                MAX(acquireddate) as latest_date
             FROM acquiredimage",
        )?;

        let (total_images, accepted, rejected, pending, earliest, latest) =
            stmt.query_row([], |row| {
                Ok((
                    row.get::<_, i32>(0)?,
                    row.get::<_, i32>(1)?,
                    row.get::<_, i32>(2)?,
                    row.get::<_, i32>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                ))
            })?;

        // Get project counts
        let total_projects = self
            .conn
            .prepare("SELECT COUNT(*) FROM project")?
            .query_row([], |row| row.get::<_, i32>(0))?;
        let active_projects = self
            .conn
            .prepare("SELECT COUNT(DISTINCT projectId) FROM acquiredimage")?
            .query_row([], |row| row.get::<_, i32>(0))?;

        // Get target counts
        let total_targets = self
            .conn
            .prepare("SELECT COUNT(*) FROM target")?
            .query_row([], |row| row.get::<_, i32>(0))?;
        let active_targets = self
            .conn
            .prepare("SELECT COUNT(DISTINCT targetId) FROM acquiredimage")?
            .query_row([], |row| row.get::<_, i32>(0))?;

        // Get unique filters
        let mut filter_stmt = self.conn.prepare("SELECT DISTINCT filtername FROM acquiredimage WHERE filtername IS NOT NULL ORDER BY filtername")?;
        let filters: Vec<String> = filter_stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(OverallStats {
            total_images,
            accepted_images: accepted,
            rejected_images: rejected,
            pending_images: pending,
            active_projects,
            total_projects,
            active_targets,
            total_targets,
            unique_filters: filters,
            earliest_date: earliest,
            latest_date: latest,
            files_found: 0,   // Will be set by caller if needed
            files_missing: 0, // Will be set by caller if needed
        })
    }

    pub fn get_all_targets_with_project_info(&self) -> Result<Vec<TargetWithStats>> {
        let query = if self.schema.has_target_guid {
            "SELECT t.Id, t.name, t.active, t.ra, t.dec, t.projectId, t.guid, p.name,
                    COUNT(ai.Id) as image_count,
                    SUM(CASE WHEN ai.gradingStatus = 1 THEN 1 ELSE 0 END) as accepted_count,
                    SUM(CASE WHEN ai.gradingStatus = 2 THEN 1 ELSE 0 END) as rejected_count,
                    SUM(CASE WHEN ai.gradingStatus = 0 THEN 1 ELSE 0 END) as pending_count
             FROM target t
             INNER JOIN project p ON t.projectId = p.Id
             LEFT JOIN acquiredimage ai ON t.Id = ai.targetId
             GROUP BY t.Id, t.name, t.active, t.ra, t.dec, t.projectId, t.guid, p.name
             HAVING COUNT(ai.Id) > 0
             ORDER BY p.name, t.name"
        } else {
            "SELECT t.Id, t.name, t.active, t.ra, t.dec, t.projectId, p.name,
                    COUNT(ai.Id) as image_count,
                    SUM(CASE WHEN ai.gradingStatus = 1 THEN 1 ELSE 0 END) as accepted_count,
                    SUM(CASE WHEN ai.gradingStatus = 2 THEN 1 ELSE 0 END) as rejected_count,
                    SUM(CASE WHEN ai.gradingStatus = 0 THEN 1 ELSE 0 END) as pending_count
             FROM target t
             INNER JOIN project p ON t.projectId = p.Id
             LEFT JOIN acquiredimage ai ON t.Id = ai.targetId
             GROUP BY t.Id, t.name, t.active, t.ra, t.dec, t.projectId, p.name
             HAVING COUNT(ai.Id) > 0
             ORDER BY p.name, t.name"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_target_guid;

        let targets = stmt
            .query_map([], |row| {
                let (guid, offset) = if has_guid {
                    (row.get(6)?, 7)
                } else {
                    (None, 6)
                };
                let target = Target {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    active: row.get(2)?,
                    ra: row.get(3)?,
                    dec: row.get(4)?,
                    project_id: row.get(5)?,
                    guid,
                };
                Ok(TargetWithStats {
                    target,
                    project_name: row.get::<_, String>(offset)?,
                    total_images: row.get::<_, i32>(offset + 1)?,
                    accepted_images: row.get::<_, i32>(offset + 2)?,
                    rejected_images: row.get::<_, i32>(offset + 3)?,
                    pending_images: row.get::<_, i32>(offset + 4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(targets)
    }

    // Desired values queries from exposureplan table
    pub fn get_project_desired_stats(
        &self,
        project_id: crate::ids::ProjectId,
    ) -> Result<ProjectDesiredStats> {
        let mut stmt = self.conn.prepare(
            "SELECT 
                SUM(ep.desired) as total_desired,
                SUM(ep.acquired) as total_acquired,
                SUM(ep.accepted) as total_accepted,
                COUNT(DISTINCT et.filtername) as unique_filters,
                GROUP_CONCAT(DISTINCT et.filtername) as filter_list
             FROM target t
             JOIN exposureplan ep ON t.Id = ep.targetid
             JOIN exposuretemplate et ON ep.exposureTemplateId = et.Id
             WHERE t.projectid = ?",
        )?;

        let result = stmt.query_row([project_id], |row| {
            let total_desired: i32 = row.get::<_, Option<i32>>(0)?.unwrap_or(0);
            let total_acquired: i32 = row.get::<_, Option<i32>>(1)?.unwrap_or(0);
            let total_accepted: i32 = row.get::<_, Option<i32>>(2)?.unwrap_or(0);
            let _unique_filters: i32 = row.get(3)?;
            let filter_list: Option<String> = row.get(4)?;

            let filters = filter_list
                .unwrap_or_default()
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect();

            Ok(ProjectDesiredStats {
                total_desired,
                total_acquired,
                total_accepted,
                rejected_count: 0, // Not available in this query
                filters_used: filters,
            })
        })?;

        Ok(result)
    }

    pub fn get_target_desired_stats(
        &self,
        target_id: crate::ids::TargetId,
    ) -> Result<Vec<(String, i32, i32, i32)>> {
        let mut stmt = self.conn.prepare(
            "SELECT 
                et.filtername,
                ep.desired as desired,
                ep.acquired as acquired,
                ep.accepted as accepted
             FROM exposureplan ep
             JOIN exposuretemplate et ON ep.exposureTemplateId = et.Id
             WHERE ep.targetid = ?
             ORDER BY et.filtername",
        )?;

        let rows = stmt
            .query_map([target_id], |row| {
                Ok((
                    row.get::<_, String>(0)?, // filtername
                    row.get::<_, i32>(1)?,    // desired
                    row.get::<_, i32>(2)?,    // acquired
                    row.get::<_, i32>(3)?,    // accepted
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(rows)
    }

    /// Earliest and latest acquisition for every target, in one pass.
    ///
    /// Target Scheduler ships no index on `acquiredimage`, so
    /// `WHERE targetId = ?` is a full table scan. Asking once per target
    /// therefore scanned the whole table once per target; on a catalog with
    /// nineteen targets and ten thousand images that was thirteen seconds of
    /// scanning per page load, with the shared connection held throughout.
    /// Grouping asks for the same answer in a single scan.
    pub fn get_acquisition_spans(&self) -> Result<HashMap<crate::ids::TargetId, AcquisitionSpan>> {
        let mut stmt = self.conn.prepare(
            "SELECT targetId, MIN(acquireddate), MAX(acquireddate)
             FROM acquiredimage
             GROUP BY targetId",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, crate::ids::TargetId>(0)?,
                (row.get(1)?, row.get(2)?),
            ))
        })?;
        rows.collect::<rusqlite::Result<HashMap<_, _>>>()
            .map_err(Into::into)
    }

    /// The filters each target was shot through, in one pass. See
    /// [`Self::get_acquisition_spans`] for why this is not asked per target.
    pub fn get_filters_by_target(&self) -> Result<HashMap<crate::ids::TargetId, Vec<String>>> {
        let mut stmt = self.conn.prepare(
            "SELECT targetId, filtername
             FROM acquiredimage
             WHERE filtername IS NOT NULL
             GROUP BY targetId, filtername
             ORDER BY targetId, filtername",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, crate::ids::TargetId>(0)?,
                row.get::<_, String>(1)?,
            ))
        })?;
        let mut by_target: HashMap<crate::ids::TargetId, Vec<String>> = HashMap::new();
        for row in rows {
            let (target_id, filter) = row?;
            by_target.entry(target_id).or_default().push(filter);
        }
        Ok(by_target)
    }

    pub fn get_all_targets_with_desired_stats(&self) -> Result<Vec<TargetWithDesiredStats>> {
        let query = if self.schema.has_target_guid {
            "SELECT t.Id, t.name, t.active, t.ra, t.dec, t.projectid, t.guid, p.name,
                    COUNT(DISTINCT ai.Id) as image_count,
                    SUM(CASE WHEN ai.gradingStatus = 1 THEN 1 ELSE 0 END) as accepted_count,
                    SUM(CASE WHEN ai.gradingStatus = 2 THEN 1 ELSE 0 END) as rejected_count,
                    SUM(CASE WHEN ai.gradingStatus = 0 THEN 1 ELSE 0 END) as pending_count,
                    COALESCE((SELECT SUM(ep2.desired) FROM exposureplan ep2 WHERE ep2.targetid = t.Id), 0) as total_desired
             FROM target t
             INNER JOIN project p ON t.projectId = p.Id
             LEFT JOIN acquiredimage ai ON t.Id = ai.targetId
             GROUP BY t.Id, t.name, t.active, t.ra, t.dec, t.projectId, t.guid, p.name
             HAVING COUNT(DISTINCT ai.Id) > 0 OR (SELECT SUM(ep2.desired) FROM exposureplan ep2 WHERE ep2.targetid = t.Id) > 0
             ORDER BY p.name, t.name"
        } else {
            "SELECT t.Id, t.name, t.active, t.ra, t.dec, t.projectid, p.name,
                    COUNT(DISTINCT ai.Id) as image_count,
                    SUM(CASE WHEN ai.gradingStatus = 1 THEN 1 ELSE 0 END) as accepted_count,
                    SUM(CASE WHEN ai.gradingStatus = 2 THEN 1 ELSE 0 END) as rejected_count,
                    SUM(CASE WHEN ai.gradingStatus = 0 THEN 1 ELSE 0 END) as pending_count,
                    COALESCE((SELECT SUM(ep2.desired) FROM exposureplan ep2 WHERE ep2.targetid = t.Id), 0) as total_desired
             FROM target t
             INNER JOIN project p ON t.projectId = p.Id
             LEFT JOIN acquiredimage ai ON t.Id = ai.targetId
             GROUP BY t.Id, t.name, t.active, t.ra, t.dec, t.projectId, p.name
             HAVING COUNT(DISTINCT ai.Id) > 0 OR (SELECT SUM(ep2.desired) FROM exposureplan ep2 WHERE ep2.targetid = t.Id) > 0
             ORDER BY p.name, t.name"
        };
        let mut stmt = self.conn.prepare(query)?;
        let has_guid = self.schema.has_target_guid;

        let targets = stmt
            .query_map([], |row| {
                let (guid, offset) = if has_guid {
                    (row.get(6)?, 7)
                } else {
                    (None, 6)
                };
                let target = Target {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    active: row.get(2)?,
                    ra: row.get(3)?,
                    dec: row.get(4)?,
                    project_id: row.get(5)?,
                    guid,
                };
                Ok(TargetWithDesiredStats {
                    target,
                    project_name: row.get::<_, String>(offset)?,
                    total_images: row.get::<_, i32>(offset + 1)?,
                    accepted_images: row.get::<_, i32>(offset + 2)?,
                    rejected_images: row.get::<_, i32>(offset + 3)?,
                    pending_images: row.get::<_, i32>(offset + 4)?,
                    total_desired: row.get::<_, i32>(offset + 5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(targets)
    }

    pub fn get_overall_desired_statistics(&self) -> Result<OverallDesiredStats> {
        let mut stmt = self.conn.prepare(
            "SELECT 
                COALESCE(SUM(ep.desired), 0) as total_desired,
                COALESCE(SUM(ep.acquired), 0) as total_acquired,
                COALESCE(SUM(ep.accepted), 0) as total_accepted
             FROM exposureplan ep",
        )?;

        let result = stmt.query_row([], |row| {
            Ok(OverallDesiredStats {
                total_desired: row.get::<_, i32>(0)?,
                total_acquired: row.get::<_, i32>(1)?,
                total_accepted: row.get::<_, i32>(2)?,
            })
        })?;

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        db.batch_update_grading_status(&[(
            crate::ids::ImageId(1),
            GradingStatus::Rejected,
            Some("Clouds".into()),
        )])
        .unwrap();
        let dated = rejection_dates(&conn);
        assert_eq!(dated.len(), 1);
        assert_eq!(dated[0].0, "g1");
        db.update_grading_status(crate::ids::ImageId(1), GradingStatus::Accepted, None)
            .unwrap();
        assert!(rejection_dates(&conn).is_empty());
    }

    #[test]
    fn empty_catalog_statistics_are_zero() {
        let conn = Connection::open_in_memory().unwrap();
        crate::ts_schema::apply_schema(&conn).unwrap();
        let db = Database::new(&conn);

        let stats = db.get_overall_statistics().unwrap();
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

        for project_id in [2, 999].map(crate::ids::ProjectId) {
            let stats = db.get_project_overview_stats(project_id).unwrap();
            assert_eq!(stats.total_images, 0);
            assert_eq!(stats.accepted_images, 0);
            assert_eq!(stats.rejected_images, 0);
            assert_eq!(stats.pending_images, 0);
            assert!(stats.filters_used.is_empty());
            assert_eq!(stats.earliest_date, None);
            assert_eq!(stats.latest_date, None);
        }

        let project = db
            .get_project_overview_stats(crate::ids::ProjectId(1))
            .unwrap();
        let overall = db.get_overall_statistics().unwrap();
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
        let target_rows = db
            .query_images_scoped(None, None, Some(crate::ids::TargetId(10)), None, 0)
            .unwrap();
        assert_eq!(
            target_rows
                .iter()
                .map(|(image, _, _)| image.id)
                .collect::<Vec<_>>(),
            [2, 1].map(crate::ids::ImageId)
        );

        let accepted = db
            .query_images_scoped(
                Some(GradingStatus::Accepted),
                Some(crate::ids::ProjectId(1)),
                None,
                Some(1),
                0,
            )
            .unwrap();
        assert_eq!(accepted.len(), 1);
        assert_eq!(accepted[0].0.id, crate::ids::ImageId(2));

        let second_project_row = db
            .query_images_scoped(None, Some(crate::ids::ProjectId(1)), None, Some(1), 1)
            .unwrap();
        assert_eq!(second_project_row[0].0.id, crate::ids::ImageId(2));

        // Lights captured at the same time come newest id first, so a page
        // at a time reads each once.
        conn.execute_batch(
            "INSERT INTO acquiredimage VALUES
                (4, 1, 10, 200, 'R', 0, '{}', NULL, 'profile'),
                (5, 1, 10, 200, 'B', 0, '{}', NULL, 'profile');",
        )
        .unwrap();
        let paged: Vec<crate::ids::ImageId> = (0..5)
            .flat_map(|offset| {
                db.query_images_scoped(None, None, Some(crate::ids::TargetId(10)), Some(1), offset)
                    .unwrap()
            })
            .map(|(image, _, _)| image.id)
            .collect();
        assert_eq!(paged, [5, 4, 2, 1].map(crate::ids::ImageId));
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
        let before = db
            .get_images_by_ids(&[
                crate::ids::ImageId(1),
                crate::ids::ImageId(2),
                crate::ids::ImageId(3),
            ])
            .unwrap();
        assert_eq!(before.len(), 3);

        // Mixed statuses in one call — the shape an undo restore sends.
        db.batch_update_grading_status(&[
            (
                crate::ids::ImageId(1),
                GradingStatus::Rejected,
                Some("Poor stars".to_string()),
            ),
            (
                crate::ids::ImageId(2),
                GradingStatus::Rejected,
                Some("Poor stars".to_string()),
            ),
            (crate::ids::ImageId(3), GradingStatus::Accepted, None),
        ])
        .unwrap();

        let after = db
            .get_images_by_ids(&[
                crate::ids::ImageId(1),
                crate::ids::ImageId(2),
                crate::ids::ImageId(3),
            ])
            .unwrap();
        let by_id: std::collections::HashMap<crate::ids::ImageId, _> =
            after.into_iter().map(|image| (image.id, image)).collect();
        assert_eq!(by_id[&crate::ids::ImageId(1)].grading_status, 2);
        assert_eq!(
            by_id[&crate::ids::ImageId(1)].reject_reason.as_deref(),
            Some("Poor stars")
        );
        assert_eq!(by_id[&crate::ids::ImageId(2)].grading_status, 2);
        assert_eq!(by_id[&crate::ids::ImageId(3)].grading_status, 1);
        assert_eq!(by_id[&crate::ids::ImageId(3)].reject_reason, None);

        // Target Scheduler plans against exposureplan.accepted, so grading
        // must reconcile it: exactly one image (id 3) is now accepted.
        let accepted: i64 = conn
            .query_row("SELECT accepted FROM exposureplan WHERE Id = 7", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(accepted, 1);

        // Single-image grading reconciles too.
        db.update_grading_status(crate::ids::ImageId(2), GradingStatus::Accepted, None)
            .unwrap();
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

        let spans = db.get_acquisition_spans().unwrap();
        assert_eq!(
            spans.get(&crate::ids::TargetId(10)),
            Some(&(Some(100), Some(300)))
        );
        assert_eq!(
            spans.get(&crate::ids::TargetId(20)),
            Some(&(Some(150), Some(250)))
        );
        // A target whose only image carries no date still appears, with no span.
        assert_eq!(spans.get(&crate::ids::TargetId(30)), Some(&(None, None)));
        assert_eq!(spans.len(), 3);

        let filters = db.get_filters_by_target().unwrap();
        // Sorted and de-duplicated per target, as the per-target query was.
        assert_eq!(
            filters.get(&crate::ids::TargetId(10)).unwrap(),
            &vec!["Ha".to_string(), "R".to_string()]
        );
        // A NULL filter is left out rather than becoming an empty name.
        assert_eq!(
            filters.get(&crate::ids::TargetId(20)).unwrap(),
            &vec!["OIII".to_string()]
        );
        assert_eq!(
            filters.get(&crate::ids::TargetId(30)).unwrap(),
            &vec!["B".to_string()]
        );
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
        let rows = db.get_recent_images_by_project(2).unwrap();
        assert_eq!(
            rows.iter().map(|image| image.id).collect::<Vec<_>>(),
            vec![3, 2, 5, 4]
        );
        assert_eq!(rows[0].target_name, "Alpha");
        assert_eq!(rows[2].filter_name, "OIII");
        assert!(db.get_recent_images_by_project(0).unwrap().is_empty());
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
        let metadata = db.get_project_navigation_metadata().unwrap();
        assert_eq!(metadata[&crate::ids::ProjectId(1)].state, 1);
        assert_eq!(
            metadata[&crate::ids::ProjectId(1)].latest_image_date,
            Some(300)
        );
        assert_eq!(metadata[&crate::ids::ProjectId(2)].state, 3);
        assert_eq!(
            metadata[&crate::ids::ProjectId(2)].latest_image_date,
            Some(200)
        );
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
        let metadata = db.get_project_navigation_metadata().unwrap();
        assert_eq!(metadata[&crate::ids::ProjectId(1)].state, 1);
        assert_eq!(
            metadata[&crate::ids::ProjectId(1)].latest_image_date,
            Some(100)
        );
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

        let projects = Database::new(&conn).get_projects_for_navigation().unwrap();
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
        let targets = db.get_target_navigation().unwrap();
        assert_eq!(
            targets,
            vec![
                TargetNavigation {
                    id: crate::ids::TargetId(10),
                    project_id: crate::ids::ProjectId(1),
                    name: "Alpha Field".into(),
                    active: true,
                },
                TargetNavigation {
                    id: crate::ids::TargetId(20),
                    project_id: crate::ids::ProjectId(2),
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
        assert!(db.schema_capabilities().has_acquiredimage_guid);

        // Test basic queries work
        let projects = db.get_all_projects().expect("Failed to get projects");
        assert!(!projects.is_empty(), "Should have projects");

        let stats = db.get_overall_statistics().expect("Failed to get stats");
        assert!(stats.total_images > 0, "Should have images");

        // Test image queries include guid
        let targets = db
            .get_all_targets_with_project_info()
            .expect("Failed to get targets");
        assert!(!targets.is_empty(), "Should have targets with images");
    }
}
