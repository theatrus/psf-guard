//! Targets: listing them with their frames and statistics, renaming them, and the Target Scheduler fields PSF Guard edits.

use crate::ids::{ProjectId, TargetId};
use crate::models::{Target, TargetNavigation, TargetWithStats};
use anyhow::Result;
use rusqlite::params;
use std::collections::HashMap;

use super::*;

// Target queries
/// Load the small target fields needed by the cross-project picker.
///
/// This query must stay independent of `acquiredimage`: the header polls
/// it for every configured database, including databases on slow storage.
pub fn navigation(db: &Database<'_>) -> Result<Vec<TargetNavigation>> {
    let mut stmt = db.conn.prepare(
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

pub fn with_stats(
    db: &Database<'_>,
    project_id: ProjectId,
) -> Result<Vec<(Target, i32, i32, i32)>> {
    let query = if db.schema.has_target_guid {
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
    let mut stmt = db.conn.prepare(query)?;
    let has_guid = db.schema.has_target_guid;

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

pub fn with_images(
    db: &Database<'_>,
    project_id: ProjectId,
) -> Result<Vec<(Target, i32, i32, i32)>> {
    let query = if db.schema.has_target_guid {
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
    let mut stmt = db.conn.prepare(query)?;
    let has_guid = db.schema.has_target_guid;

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

pub fn by_ids(db: &Database<'_>, ids: &[TargetId]) -> Result<Vec<Target>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }

    let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let has_guid = db.schema.has_target_guid;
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

    let mut stmt = db.conn.prepare(&query)?;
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

/// Rename a target. Returns false when no such target exists.
pub fn rename(db: &Database<'_>, target_id: TargetId, name: &str) -> Result<bool> {
    let changed = db.conn.execute(
        "UPDATE target SET name = ? WHERE Id = ?",
        params![name, target_id],
    )?;
    Ok(changed > 0)
}

/// Update Target Scheduler framing fields without changing the target's
/// project or the image rows which refer to it.
pub fn update_scheduler_fields(
    db: &Database<'_>,
    target_id: TargetId,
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
    let changed = db.conn.execute(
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

pub fn with_project_info(db: &Database<'_>) -> Result<Vec<TargetWithStats>> {
    let query = if db.schema.has_target_guid {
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
    let mut stmt = db.conn.prepare(query)?;
    let has_guid = db.schema.has_target_guid;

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

/// Earliest and latest acquisition for every target, in one pass.
///
/// Target Scheduler ships no index on `acquiredimage`, so
/// `WHERE targetId = ?` is a full table scan. Asking once per target
/// therefore scanned the whole table once per target; on a catalog with
/// nineteen targets and ten thousand images that was thirteen seconds of
/// scanning per page load, with the shared connection held throughout.
/// Grouping asks for the same answer in a single scan.
pub fn acquisition_spans(db: &Database<'_>) -> Result<HashMap<TargetId, AcquisitionSpan>> {
    let mut stmt = db.conn.prepare(
        "SELECT targetId, MIN(acquireddate), MAX(acquireddate)
         FROM acquiredimage
         GROUP BY targetId",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, TargetId>(0)?, (row.get(1)?, row.get(2)?)))
    })?;
    rows.collect::<rusqlite::Result<HashMap<_, _>>>()
        .map_err(Into::into)
}

/// The filters each target was shot through, in one pass. See
/// [`Self::get_acquisition_spans`] for why this is not asked per target.
pub fn filters(db: &Database<'_>) -> Result<HashMap<TargetId, Vec<String>>> {
    let mut stmt = db.conn.prepare(
        "SELECT targetId, filtername
         FROM acquiredimage
         WHERE filtername IS NOT NULL
         GROUP BY targetId, filtername
         ORDER BY targetId, filtername",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, TargetId>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut by_target: HashMap<TargetId, Vec<String>> = HashMap::new();
    for row in rows {
        let (target_id, filter) = row?;
        by_target.entry(target_id).or_default().push(filter);
    }
    Ok(by_target)
}
