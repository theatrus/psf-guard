//! The catalog's record of each master file: writing it, listing the files,
//! and following a folder that moved.

use super::master_build::MasterInputs;
use super::rigs::stable_uuid;
use super::schema::recorded_schema_version;
use super::{CalibrationFrame, CalibrationKind, CALIBRATION_SCHEMA_VERSION, MASTER_CACHE_VERSION};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What a master row records about the build beyond its inputs.
pub(super) struct RecordedMaster {
    pub(super) exposure_seconds: Option<f64>,
    pub(super) statistics: serde_json::Value,
}

pub(super) fn record_master(
    conn: &Connection,
    kind: CalibrationKind,
    frames: &[CalibrationFrame],
    source_hash: &str,
    path: &Path,
    master: RecordedMaster,
    inputs: MasterInputs<'_>,
) -> Result<()> {
    // The check below and the write are one transaction, so a duplicate
    // repair, which holds the write lock while it merges, either finishes
    // before the check sees its rows or starts after the master is
    // recorded and removes it with the others.
    let own_transaction = conn.is_autocommit();
    if own_transaction {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    }
    let recorded =
        record_master_unless_changed(conn, kind, frames, source_hash, path, master, inputs);
    if own_transaction {
        // A COMMIT that fails (SQLITE_BUSY while a reader outlasts the busy
        // timeout, in rollback-journal mode) leaves the transaction open.
        // Roll it back either way, or this connection keeps the write lock
        // and every later write on it is lost with the transaction.
        let committed = recorded.and_then(|()| Ok(conn.execute_batch("COMMIT")?));
        if committed.is_err() && !conn.is_autocommit() {
            let _ = conn.execute_batch("ROLLBACK");
        }
        return committed;
    }
    recorded
}

fn record_master_unless_changed(
    conn: &Connection,
    kind: CalibrationKind,
    frames: &[CalibrationFrame],
    source_hash: &str,
    path: &Path,
    master: RecordedMaster,
    inputs: MasterInputs<'_>,
) -> Result<()> {
    // A repair or a forget may have removed a source row, moved a kept row
    // to a twin's file, or removed a master this one is built on, while it
    // was being built — from another process, the command line, too. A
    // record citing a row that is gone, or that now names another file,
    // would never be found again, and would keep the rows' masters from
    // being rebuilt whole, so the master is left unrecorded and is built
    // afresh.
    let gone = frames
        .iter()
        .filter(|frame| {
            conn.query_row(
                "SELECT source_fingerprint FROM psf_guard_calibration_frame WHERE frame_uuid = ?1",
                [&frame.frame_uuid],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .is_none_or(|fingerprint| fingerprint != frame.source_fingerprint)
        })
        .collect::<Vec<_>>();
    let dependency_gone = [inputs.bias_dependency, inputs.dark_dependency]
        .into_iter()
        .flatten()
        .any(|dependency| {
            !conn
                .query_row(
                    "SELECT 1 FROM psf_guard_calibration_master WHERE master_uuid = ?1",
                    [&dependency.master_uuid],
                    |_| Ok(()),
                )
                .optional()
                .ok()
                .flatten()
                .is_some()
        });
    if !gone.is_empty() || dependency_gone {
        tracing::warn!(
            "not recording the {} master at {}: its inputs changed while it was built ({} frame row(s) gone or moved{})",
            kind.as_str(),
            path.display(),
            gone.len(),
            if dependency_gone { ", a master it used gone" } else { "" }
        );
        return Ok(());
    }
    let master_kind = kind.as_str();
    let master_uuid = stable_uuid(&format!("{}:{source_hash}", kind.as_str()));
    let frame_uuids = serde_json::to_string(
        &frames
            .iter()
            .map(|frame| &frame.frame_uuid)
            .collect::<Vec<_>>(),
    )?;
    let stats = master.statistics;
    conn.execute(
        r#"
        INSERT INTO psf_guard_calibration_master (
            master_uuid, rig_uuid, kind, cache_path, source_set_hash,
            source_count, source_frame_uuids, created_at, seiza_version,
            cache_version, exposure_s, filter_name, camera_temp,
            bias_master_uuid, dark_master_uuid, statistics_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
        ON CONFLICT(master_uuid) DO UPDATE SET
            cache_path=excluded.cache_path,
            source_count=excluded.source_count,
            source_frame_uuids=excluded.source_frame_uuids,
            created_at=excluded.created_at,
            seiza_version=excluded.seiza_version,
            cache_version=excluded.cache_version,
            bias_master_uuid=excluded.bias_master_uuid,
            dark_master_uuid=excluded.dark_master_uuid,
            statistics_json=excluded.statistics_json
        ON CONFLICT(cache_path) DO UPDATE SET
            master_uuid=excluded.master_uuid,
            source_count=excluded.source_count,
            source_frame_uuids=excluded.source_frame_uuids,
            created_at=excluded.created_at,
            seiza_version=excluded.seiza_version,
            cache_version=excluded.cache_version,
            bias_master_uuid=excluded.bias_master_uuid,
            dark_master_uuid=excluded.dark_master_uuid,
            statistics_json=excluded.statistics_json
        "#,
        params![
            master_uuid,
            frames[0].rig_uuid,
            master_kind,
            path.to_string_lossy(),
            source_hash,
            frames.len() as i64,
            frame_uuids,
            chrono::Utc::now().timestamp(),
            crate::hosted::SEIZA_STACKING_OUTPUT_VERSION,
            MASTER_CACHE_VERSION,
            master.exposure_seconds,
            frames[0].filter,
            frames[0].camera_temp,
            inputs
                .bias_dependency
                .map(|value| value.master_uuid.as_str()),
            inputs
                .dark_dependency
                .map(|value| value.master_uuid.as_str()),
            stats.to_string(),
        ],
    )?;
    Ok(())
}

/// Mark a master as just used, so the disk limit takes it last. Its access
/// time records the use, as a served preview's does: many mounts do not
/// update it on read.
pub fn note_master_used(path: &Path) {
    crate::hosted::note_served(path);
}

/// One recorded master, as the cleanup needs it.
#[derive(Debug, Clone)]
pub struct RecordedMasterFile {
    pub cache_path: PathBuf,
    /// Its kind and its exact set of source frames. A newer master with the
    /// same key was built from the same frames (after a version change, a
    /// new dependency or another masking mode), so it replaces this one for
    /// good: no lights can need the older file again.
    pub sources: String,
    pub created_at: i64,
    /// Every source frame is still on disk, so a removed master can be built
    /// again. A master whose frames are gone is the only copy left.
    pub rebuildable: bool,
}

/// What the cleanup may do to a catalog's masters, if anything: nothing on
/// a read-only catalog or one a newer build wrote, since there a missing
/// master cannot be recorded again and would not be rebuilt.
pub fn master_catalog_rebuilds(conn: &Connection) -> bool {
    !conn.is_readonly(rusqlite::MAIN_DB).unwrap_or(true)
        && recorded_schema_version(conn).is_ok_and(|version| version <= CALIBRATION_SCHEMA_VERSION)
}

/// Every master the catalog records, with its source key and whether its
/// source frames are still on disk. A catalog without the master table
/// records none.
pub fn recorded_master_files(conn: &Connection) -> rusqlite::Result<Vec<RecordedMasterFile>> {
    let mut statement = match conn.prepare(
        "SELECT cache_path, kind, created_at, source_frame_uuids
         FROM psf_guard_calibration_master",
    ) {
        Ok(statement) => statement,
        Err(rusqlite::Error::SqliteFailure(_, Some(message)))
            if message.contains("no such table") =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let rows: Vec<(String, String, i64, String)> = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut frame_path =
        conn.prepare("SELECT source_path FROM psf_guard_calibration_frame WHERE frame_uuid = ?1")?;
    // Masters share frames across versions: look each one up once.
    let mut on_disk: HashMap<String, bool> = HashMap::new();
    let mut records = Vec::with_capacity(rows.len());
    for (cache_path, kind, created_at, sources) in rows {
        let mut uuids: Vec<String> = serde_json::from_str(&sources).unwrap_or_default();
        uuids.sort();
        let mut rebuildable = !uuids.is_empty();
        for uuid in &uuids {
            let present = match on_disk.get(uuid) {
                Some(present) => *present,
                None => {
                    let path: Option<String> =
                        frame_path.query_row([uuid], |row| row.get(0)).optional()?;
                    let present = path.is_some_and(|path| Path::new(&path).is_file());
                    on_disk.insert(uuid.clone(), present);
                    present
                }
            };
            if !present {
                rebuildable = false;
                break;
            }
        }
        records.push(RecordedMasterFile {
            cache_path: PathBuf::from(cache_path),
            sources: format!("{kind}|{}", uuids.join(",")),
            created_at,
            rebuildable,
        });
    }
    Ok(records)
}

/// Point master rows recorded below `from` at the same files below `to`,
/// after their folder moved. Rows store absolute paths, so without this a
/// moved master would look unrecorded and be built again. A row whose new
/// path another row already records names the same master, so it goes. One
/// transaction: the rows move together or not at all. A catalog without the
/// master table has nothing to rewrite.
pub fn rewrite_master_paths(
    conn: &mut rusqlite::Connection,
    from: &Path,
    to: &Path,
) -> rusqlite::Result<usize> {
    use crate::hosted::normalized;
    let from = normalized(from);
    let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let rows: Vec<(String, String)> = {
        let mut statement = match transaction
            .prepare("SELECT master_uuid, cache_path FROM psf_guard_calibration_master")
        {
            Ok(statement) => statement,
            Err(rusqlite::Error::SqliteFailure(_, Some(message)))
                if message.contains("no such table") =>
            {
                return Ok(0);
            }
            Err(error) => return Err(error),
        };
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut rewritten = 0;
    for (uuid, cache_path) in rows {
        let Ok(relative) = normalized(Path::new(&cache_path))
            .strip_prefix(&from)
            .map(Path::to_path_buf)
        else {
            continue;
        };
        let moved = to.join(relative).to_string_lossy().into_owned();
        let taken: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM psf_guard_calibration_master
                           WHERE cache_path = ?1 AND master_uuid <> ?2)",
            rusqlite::params![moved, uuid],
            |row| row.get(0),
        )?;
        rewritten += if taken {
            transaction.execute(
                "DELETE FROM psf_guard_calibration_master WHERE master_uuid = ?1",
                [&uuid],
            )?
        } else {
            transaction.execute(
                "UPDATE psf_guard_calibration_master SET cache_path = ?1 WHERE master_uuid = ?2",
                rusqlite::params![moved, uuid],
            )?
        };
    }
    transaction.commit()?;
    Ok(rewritten)
}

#[cfg(test)]
mod tests;
