//! Projects: listing them for the Library and navigation, finding one by name, renaming and merging.

use crate::ids::ProjectId;
use crate::models::{Project, ProjectNavigationMetadata, ProjectWithProfile};
use anyhow::{Context, Result};
use rusqlite::params;
use std::collections::HashMap;

use super::*;

// Project queries
pub fn all(db: &Database<'_>) -> Result<Vec<Project>> {
    let query = if db.schema.has_project_guid {
        "SELECT Id, profileId, name, description, guid FROM project ORDER BY name"
    } else {
        "SELECT Id, profileId, name, description FROM project ORDER BY name"
    };
    let mut stmt = db.conn.prepare(query)?;
    let has_guid = db.schema.has_project_guid;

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

pub fn with_images(db: &Database<'_>) -> Result<Vec<Project>> {
    let query = if db.schema.has_project_guid {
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
    let mut stmt = db.conn.prepare(query)?;
    let has_guid = db.schema.has_project_guid;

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

pub fn with_profile(db: &Database<'_>) -> Result<Vec<ProjectWithProfile>> {
    let query = if db.schema.has_project_guid {
        "SELECT Id, profileId, name, description, guid FROM project ORDER BY profileId, name"
    } else {
        "SELECT Id, profileId, name, description FROM project ORDER BY profileId, name"
    };
    let mut stmt = db.conn.prepare(query)?;
    let has_guid = db.schema.has_project_guid;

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
pub fn ambiguous_names(db: &Database<'_>) -> Result<std::collections::HashSet<String>> {
    let mut stmt = db
        .conn
        .prepare("SELECT name FROM project GROUP BY name HAVING COUNT(DISTINCT profileid) > 1")?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    Ok(names)
}

pub fn for_navigation(db: &Database<'_>) -> Result<Vec<(ProjectWithProfile, i32)>> {
    let guid = if db.schema.has_project_guid {
        ", guid"
    } else {
        ""
    };
    let state = if db.schema.has_project_state {
        "COALESCE(state, 1)"
    } else {
        "1"
    };
    let query = format!(
        "SELECT Id, profileId, name, description{guid}, {state}
         FROM project
         ORDER BY profileId, name"
    );
    let mut stmt = db.conn.prepare(&query)?;
    let has_guid = db.schema.has_project_guid;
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

pub fn with_images_and_profile(db: &Database<'_>) -> Result<Vec<ProjectWithProfile>> {
    let query = if db.schema.has_project_guid {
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
    let mut stmt = db.conn.prepare(query)?;
    let has_guid = db.schema.has_project_guid;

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
pub fn navigation_metadata(
    db: &Database<'_>,
) -> Result<HashMap<ProjectId, ProjectNavigationMetadata>> {
    let state = if db.schema.has_project_state {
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
    let mut stmt = db.conn.prepare(&query)?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, ProjectId>(0)?,
            ProjectNavigationMetadata {
                state: row.get(1)?,
                latest_image_date: row.get(2)?,
            },
        ))
    })?;

    Ok(rows.collect::<Result<HashMap<_, _>, _>>()?)
}

pub fn id_by_name(db: &Database<'_>, name: &str) -> Result<ProjectId> {
    let mut stmt = db.conn.prepare("SELECT Id FROM project WHERE name = ?")?;
    stmt.query_row([name], |row| row.get(0))
        .with_context(|| format!("Project '{}' not found", name))
}

/// Rename a project. Returns false when no such project exists.
pub fn rename(db: &Database<'_>, project_id: ProjectId, name: &str) -> Result<bool> {
    let changed = db.conn.execute(
        "UPDATE project SET name = ? WHERE Id = ?",
        params![name, project_id],
    )?;
    Ok(changed > 0)
}

/// Merge one project into another (same profile): every target and
/// acquired image moves to `into_project_id`, then the emptied source
/// project and its rule weights are deleted.
///
/// Returns (targets moved, images moved).
pub fn merge(
    db: &Database<'_>,
    source_project_id: ProjectId,
    into_project_id: ProjectId,
) -> Result<(usize, usize)> {
    if source_project_id == into_project_id {
        anyhow::bail!("cannot merge a project into itself");
    }
    let source_profile = profile_of(db, source_project_id)?
        .ok_or_else(|| anyhow::anyhow!("project {} not found", source_project_id))?;
    let dest_profile = profile_of(db, into_project_id)?
        .ok_or_else(|| anyhow::anyhow!("project {} not found", into_project_id))?;
    if source_profile != dest_profile {
        anyhow::bail!("cannot merge projects across profiles");
    }

    let tx = db.conn.unchecked_transaction()?;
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

/// The N.I.N.A. profile that project `project_id` belongs to.
fn profile_of(db: &Database<'_>, project_id: ProjectId) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    Ok(db
        .conn
        .query_row(
            "SELECT profileId FROM project WHERE Id = ?",
            params![project_id],
            |row| row.get(0),
        )
        .optional()?)
}
