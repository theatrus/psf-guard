//! Counts for the Overview: per project, per target and for the whole catalog, captured and desired.

use crate::ids::ProjectId;
use crate::models::{
    OverallDesiredStats, OverallStats, ProjectDesiredStats, ProjectOverviewStats, Target,
    TargetWithDesiredStats,
};
use anyhow::Result;

use super::*;

// Overview and statistics methods
pub fn project_overview(db: &Database<'_>, project_id: ProjectId) -> Result<ProjectOverviewStats> {
    let mut stmt = db.conn.prepare(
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
    let mut filter_stmt = db.conn.prepare(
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

pub fn target_count(db: &Database<'_>, project_id: ProjectId) -> Result<i32> {
    let mut stmt = db
        .conn
        .prepare("SELECT COUNT(*) FROM target WHERE projectId = ?")?;
    let count = stmt.query_row([project_id], |row| row.get::<_, i32>(0))?;
    Ok(count)
}

pub fn overall(db: &Database<'_>) -> Result<OverallStats> {
    // Get overall image statistics
    let mut stmt = db.conn.prepare(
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
    let total_projects = db
        .conn
        .prepare("SELECT COUNT(*) FROM project")?
        .query_row([], |row| row.get::<_, i32>(0))?;
    let active_projects = db
        .conn
        .prepare("SELECT COUNT(DISTINCT projectId) FROM acquiredimage")?
        .query_row([], |row| row.get::<_, i32>(0))?;

    // Get target counts
    let total_targets = db
        .conn
        .prepare("SELECT COUNT(*) FROM target")?
        .query_row([], |row| row.get::<_, i32>(0))?;
    let active_targets = db
        .conn
        .prepare("SELECT COUNT(DISTINCT targetId) FROM acquiredimage")?
        .query_row([], |row| row.get::<_, i32>(0))?;

    // Get unique filters
    let mut filter_stmt = db.conn.prepare("SELECT DISTINCT filtername FROM acquiredimage WHERE filtername IS NOT NULL ORDER BY filtername")?;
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

// Desired values queries from exposureplan table
pub fn project_desired(db: &Database<'_>, project_id: ProjectId) -> Result<ProjectDesiredStats> {
    let mut stmt = db.conn.prepare(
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

pub fn targets_desired(db: &Database<'_>) -> Result<Vec<TargetWithDesiredStats>> {
    let query = if db.schema.has_target_guid {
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

pub fn overall_desired(db: &Database<'_>) -> Result<OverallDesiredStats> {
    let mut stmt = db.conn.prepare(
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
