//! Grades: setting and resetting `gradingStatus` and its reject reason.

use crate::ids::ImageId;
use crate::models::GradingStatus;
use anyhow::Result;
use rusqlite::params;

use super::*;

pub fn set(
    db: &Database<'_>,
    image_id: ImageId,
    status: GradingStatus,
    reject_reason: Option<&str>,
) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;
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

pub fn set_many(
    db: &Database<'_>,
    updates: &[(ImageId, GradingStatus, Option<String>)],
) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;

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

pub fn reset(
    db: &Database<'_>,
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
    let count = db.conn.execute(&query, param_refs.as_slice())?;
    reconcile_accepted_counts(db.conn)?;
    record_rejection_times(db.conn)?;

    Ok(count)
}

pub fn count_to_reset(
    db: &Database<'_>,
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
    let count: i64 = db
        .conn
        .query_row(&query, param_refs.as_slice(), |row| row.get(0))?;

    Ok(count as usize)
}
