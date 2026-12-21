//! Frames: finding them by project, by id or by a query, and changing their metadata.

use crate::ids::{ImageId, ProjectId, TargetId};
use crate::models::{AcquiredImage, GradingStatus, RecentImageSummary};
use anyhow::Result;
use rusqlite::params;

use super::*;

// Image queries
pub fn by_project(
    db: &Database<'_>,
    project_id: ProjectId,
) -> Result<Vec<(AcquiredImage, String, String)>> {
    let query = if db.schema.has_acquiredimage_guid {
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
    let mut stmt = db.conn.prepare(query)?;
    let has_guid = db.schema.has_acquiredimage_guid;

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
pub fn query_scoped(
    db: &Database<'_>,
    status_filter: Option<GradingStatus>,
    project_id: Option<ProjectId>,
    target_id: Option<TargetId>,
    limit: Option<usize>,
    offset: usize,
) -> Result<Vec<(AcquiredImage, String, String)>> {
    let has_guid = db.schema.has_acquiredimage_guid;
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

    let mut stmt = db.conn.prepare(&query)?;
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
pub fn recent_by_project(
    db: &Database<'_>,
    limit_per_project: usize,
) -> Result<Vec<RecentImageSummary>> {
    if limit_per_project == 0 {
        return Ok(Vec::new());
    }

    let mut stmt = db.conn.prepare(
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

pub fn query(
    db: &Database<'_>,
    status_filter: Option<GradingStatus>,
    project_filter: Option<&str>,
    target_filter: Option<&str>,
    date_cutoff: Option<i64>,
) -> Result<Vec<(AcquiredImage, String, String)>> {
    let has_guid = db.schema.has_acquiredimage_guid;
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

    let mut stmt = db.conn.prepare(&query)?;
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

pub fn by_ids(db: &Database<'_>, ids: &[ImageId]) -> Result<Vec<AcquiredImage>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }

    let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let has_guid = db.schema.has_acquiredimage_guid;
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

    let mut stmt = db.conn.prepare(&query)?;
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

/// Replace an image's metadata JSON, but only while the row still holds
/// the metadata the caller read. A concurrent writer (grading sync, a
/// N.I.N.A. instance sharing the DB) wins and the fill is skipped.
/// Returns true when the row was updated.
pub fn update_metadata_if_unchanged(
    db: &Database<'_>,
    image_id: ImageId,
    expected_metadata: &str,
    new_metadata: &str,
) -> Result<bool> {
    let changed = db.conn.execute(
        "UPDATE acquiredimage SET metadata = ? WHERE Id = ? AND metadata = ?",
        params![new_metadata, image_id, expected_metadata],
    )?;
    Ok(changed > 0)
}
