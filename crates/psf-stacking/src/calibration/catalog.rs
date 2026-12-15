//! Calibration frames in the catalog: importing them, the library's summaries
//! and frame lists, validity marks, forgetting frames, and copying a library
//! from one catalog to another.

use super::fingerprint::{canonical_text, file_fingerprint};
use super::report::catalog_night_boundary;
use super::rigs::{ensure_rig, rig_signature};
use super::schema::{ensure_schema, schema_exists, schema_supports_current_reads};
use super::{
    flat_groups, kind_from_meta, night, quality, twins, CalibrationFrame, CalibrationFrameSummary,
    CalibrationImportOutcome, CalibrationKind, CalibrationLibraryDetails,
    CalibrationLibrarySummary, CalibrationMutationOutcome, CalibrationRigSummary,
    CalibrationSyncCounts, CalibrationSyncOutcome, FrameGrade, QualityOverride, ValidDirection,
    CALIBRATION_SCHEMA_VERSION,
};
use crate::frame_headers::FrameMeta;
use anyhow::{Context, Result};
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub fn import_calibration_frames(
    tx: &Transaction<'_>,
    frames: &[FrameMeta],
    profile_id: Option<&str>,
) -> Result<CalibrationImportOutcome> {
    if frames.is_empty() {
        return Ok(CalibrationImportOutcome::default());
    }
    ensure_schema(tx)?;
    let now = chrono::Utc::now().timestamp();
    let mut outcome = CalibrationImportOutcome::default();
    let files = twins::FileAccess::disk();
    twins::prune_twins(tx)?;

    for frame in frames {
        let Some(kind) = kind_from_meta(frame) else {
            continue;
        };
        let source_path = canonical_text(&frame.path);
        let (fingerprint, file_size, file_mtime_ns) = file_fingerprint(&frame.path);
        let signature = rig_signature(profile_id, frame);
        let rig_uuid = ensure_rig(tx, &signature, profile_id, frame, now)?;
        let existing: Option<(String, String)> = tx
            .query_row(
                "SELECT frame_uuid, source_fingerprint
                 FROM psf_guard_calibration_frame WHERE source_path = ?1",
                [&source_path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if existing
            .as_ref()
            .is_some_and(|(_, previous)| previous == &fingerprint)
        {
            // Unchanged, but read before the catalog kept each frame's site.
            if frame_site_unread(tx, &source_path) {
                night::record_frame_site(tx, &source_path, frame)?;
            }
            outcome.skipped_existing += 1;
            count_kind(&mut outcome, kind);
            continue;
        }
        let mut moved = false;
        // A frame at a new path may be a frame the catalog already knows:
        // the filer copies calibration frames out of the drop zone nightly
        // and deletes the originals a day later, and a person may keep a
        // second copy in another scanned folder. While the recorded file is
        // still there, the new file is remembered as its twin and nothing
        // else changes. Once it is gone, the row learns the new path and
        // keeps its identity — its uuid, its grade, its validity mark, the
        // masters built from it — rather than gaining a twin of its own.
        if existing.is_none() {
            if let Some(twin) = twins::recorded_twin(tx, &source_path)? {
                if twin.source_fingerprint == fingerprint && files.exists(Path::new(&twin.row_path))
                {
                    outcome.skipped_existing += 1;
                    outcome.twins += 1;
                    count_kind(&mut outcome, kind);
                    continue;
                }
                twins::forget_twin(tx, &source_path)?;
            }
            let settings = twins::HeaderSettings::of_frame(frame);
            let recorded =
                match twins::ExposureKey::new(kind, frame.timestamp, &frame.path, &rig_uuid) {
                    Some(key) => twins::recorded_copy(tx, &key, &settings, &frame.path, &files)?,
                    None => None,
                };
            match recorded {
                Some(twins::RecordedCopy::Live { frame_uuid }) => {
                    twins::record_twin(tx, &source_path, &frame_uuid, &fingerprint, now)?;
                    outcome.skipped_existing += 1;
                    outcome.twins += 1;
                    count_kind(&mut outcome, kind);
                    continue;
                }
                Some(twins::RecordedCopy::Moved { id }) => {
                    // The row takes the path; the write below gives it this
                    // file's header and fingerprint.
                    tx.execute(
                        "UPDATE psf_guard_calibration_frame SET source_path = ?1 WHERE id = ?2",
                        params![source_path, id],
                    )?;
                    moved = true;
                }
                None => {}
            }
        }
        let frame_uuid = existing
            .as_ref()
            .map(|(uuid, _)| uuid.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        tx.execute(
            r#"
            INSERT INTO psf_guard_calibration_frame (
                frame_uuid, rig_uuid, kind, source_path, source_fingerprint,
                captured_at, image_type_raw, telescope, camera, width, height,
                channels, binning_x, binning_y, gain, offset, readout_mode,
                bayer_pattern, bayer_x_offset, bayer_y_offset, exposure_s,
                camera_temp, filter_name, focal_length_mm, file_size,
                file_mtime_ns, added_at, updated_at, rotation, readout_mode_name,
                is_master
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24,
                ?25, ?26, ?27, ?27, ?28, ?29, ?30
            )
            ON CONFLICT(source_path) DO UPDATE SET
                rig_uuid=excluded.rig_uuid, kind=excluded.kind,
                source_fingerprint=excluded.source_fingerprint,
                captured_at=excluded.captured_at, image_type_raw=excluded.image_type_raw,
                telescope=excluded.telescope, camera=excluded.camera,
                width=excluded.width, height=excluded.height, channels=excluded.channels,
                binning_x=excluded.binning_x, binning_y=excluded.binning_y,
                gain=excluded.gain, offset=excluded.offset,
                readout_mode=excluded.readout_mode, bayer_pattern=excluded.bayer_pattern,
                bayer_x_offset=excluded.bayer_x_offset,
                bayer_y_offset=excluded.bayer_y_offset,
                exposure_s=excluded.exposure_s, camera_temp=excluded.camera_temp,
                filter_name=excluded.filter_name, focal_length_mm=excluded.focal_length_mm,
                file_size=excluded.file_size, file_mtime_ns=excluded.file_mtime_ns,
                updated_at=excluded.updated_at, rotation=excluded.rotation,
                readout_mode_name=excluded.readout_mode_name, is_master=excluded.is_master
            "#,
            params![
                frame_uuid,
                rig_uuid,
                kind.as_str(),
                source_path,
                fingerprint,
                frame.timestamp,
                frame.image_type,
                frame.telescope,
                frame.camera,
                frame.width,
                frame.height,
                frame.channels,
                frame.binning_x,
                frame.binning_y,
                frame.gain,
                frame.offset,
                frame.readout_mode,
                frame.bayer_pattern,
                frame.bayer_x_offset,
                frame.bayer_y_offset,
                frame.exposure_s,
                frame.camera_temp,
                frame.filter,
                frame.focal_length_mm,
                file_size,
                file_mtime_ns,
                now,
                frame.rotator_position,
                // Empty means "the header was read and names no mode", so the
                // background name pass never opens this file. NULL is left
                // for frames whose header could not be read.
                frame
                    .readout_mode_name
                    .clone()
                    .or_else(|| frame.readable.then(String::new)),
                // Integration masters and other processing outputs are what
                // `processed` marks; among calibration kinds that is a master.
                frame.processed,
            ],
        )?;
        night::record_frame_site(tx, &source_path, frame)?;
        if existing.is_some() || moved {
            outcome.updated += 1;
        } else {
            outcome.imported += 1;
        }
        count_kind(&mut outcome, kind);
    }
    Ok(outcome)
}

/// Whether a frame's own site has yet to be read, or was read while its
/// file was away.
fn frame_site_unread(conn: &Connection, source_path: &str) -> bool {
    conn.query_row(
        "SELECT site_read_at IS NULL OR site_read_at < 0
         FROM psf_guard_calibration_frame WHERE source_path = ?1",
        [source_path],
        |row| row.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

pub fn library_summary(conn: &Connection) -> Result<CalibrationLibrarySummary> {
    if !schema_exists(conn) {
        return Ok(CalibrationLibrarySummary {
            schema_version: CALIBRATION_SCHEMA_VERSION,
            frame_count: 0,
            master_count: 0,
            rigs: Vec::new(),
        });
    }
    let schema_version = conn
        .query_row(
            "SELECT version FROM psf_guard_calibration_schema WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .unwrap_or(CALIBRATION_SCHEMA_VERSION);
    let master_count = conn
        .query_row(
            "SELECT COUNT(*) FROM psf_guard_calibration_master",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0) as usize;
    let mut statement = conn.prepare(
        r#"
        SELECT r.rig_uuid, r.name, r.profile_id, r.telescope, r.camera,
               COUNT(f.id),
               SUM(CASE WHEN f.kind = 'bias' THEN 1 ELSE 0 END),
               SUM(CASE WHEN f.kind = 'dark' THEN 1 ELSE 0 END),
               SUM(CASE WHEN f.kind = 'dark_flat' THEN 1 ELSE 0 END),
               SUM(CASE WHEN f.kind = 'flat' THEN 1 ELSE 0 END),
               MIN(f.captured_at), MAX(f.captured_at)
        FROM psf_guard_rig r
        LEFT JOIN psf_guard_calibration_frame f ON f.rig_uuid = r.rig_uuid
        GROUP BY r.rig_uuid
        ORDER BY r.name COLLATE NOCASE, r.rig_uuid
        "#,
    )?;
    let mut bound: HashMap<String, Vec<String>> = HashMap::new();
    let mut bindings = conn.prepare(
        "SELECT rig_uuid, profile_id FROM psf_guard_rig_binding ORDER BY rig_uuid, profile_id",
    )?;
    for row in bindings.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))? {
        let (rig, profile) = row?;
        bound.entry(rig).or_default().push(profile);
    }
    let rigs = statement
        .query_map([], |row| {
            let rig_uuid: String = row.get(0)?;
            let profile_id: Option<String> = row.get(2)?;
            let mut profile_ids = bound.remove(&rig_uuid).unwrap_or_default();
            if let Some(profile) = profile_id.as_ref().filter(|profile| !profile.is_empty())
                && !profile_ids.contains(profile)
            {
                profile_ids.push(profile.clone());
            }
            Ok(CalibrationRigSummary {
                rig_uuid,
                name: row.get(1)?,
                profile_id,
                profile_ids,
                telescope: row.get(3)?,
                camera: row.get(4)?,
                frame_count: row.get::<_, i64>(5)? as usize,
                bias: row.get::<_, i64>(6)? as usize,
                dark: row.get::<_, i64>(7)? as usize,
                dark_flat: row.get::<_, i64>(8)? as usize,
                flat: row.get::<_, i64>(9)? as usize,
                oldest_at: row.get(10)?,
                newest_at: row.get(11)?,
                clock: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rigs = rigs;
    for rig in &mut rigs {
        rig.clock = night::clock_runs(conn, &rig.rig_uuid);
    }
    Ok(CalibrationLibrarySummary {
        schema_version,
        frame_count: rigs.iter().map(|rig| rig.frame_count).sum(),
        master_count,
        rigs,
    })
}

pub fn library_details(conn: &Connection) -> Result<CalibrationLibraryDetails> {
    Ok(CalibrationLibraryDetails {
        summary: library_summary(conn)?,
        frames: frame_summaries(conn, "", &[])?,
        night_boundary_seconds: catalog_night_boundary(conn),
    })
}

/// The library listing's rows, all of them or those a `WHERE` clause
/// against the alias `f` keeps (`condition` starts with `WHERE`), newest
/// first within each kind.
pub fn frame_summaries(
    conn: &Connection,
    condition: &str,
    params: &[&dyn rusqlite::ToSql],
) -> Result<Vec<CalibrationFrameSummary>> {
    if !schema_exists(conn) {
        return Ok(Vec::new());
    }
    // The listing tolerates a catalog that could not be upgraded: an absent
    // column reads as NULL rather than failing the whole listing.
    let columns = table_column_names(conn, "psf_guard_calibration_frame")?;
    let has = |wanted: &str| columns.iter().any(|name| name.eq_ignore_ascii_case(wanted));
    let rotation_column = if has("rotation") {
        "f.rotation"
    } else {
        "NULL AS rotation"
    };
    let validity_column = if has("valid_direction") {
        "valid_direction"
    } else {
        "NULL AS valid_direction"
    };
    let readout_name_column = if has("readout_mode_name") {
        "readout_mode_name"
    } else {
        "NULL AS readout_mode_name"
    };
    let is_master_column = if has("is_master") {
        "is_master"
    } else {
        "0 AS is_master"
    };
    let (stray_light_column, dark_level_columns) =
        if has("stray_light") && has("dark_level") && has("dark_level_sigma") {
            ("f.stray_light", "f.dark_level, f.dark_level_sigma")
        } else {
            (
                "NULL AS stray_light",
                "NULL AS dark_level, NULL AS dark_level_sigma",
            )
        };
    let (grade_columns, grade_join) = if quality::table_exists(conn) {
        (
            "q.grade, q.reason, q.override_choice, q.grade_code",
            "LEFT JOIN psf_guard_calibration_frame_quality q ON q.frame_uuid = f.frame_uuid",
        )
    } else {
        ("NULL, NULL, NULL, NULL", "")
    };
    let mut statement = conn.prepare(&format!(
        r#"
        SELECT f.id, f.frame_uuid, f.rig_uuid, f.kind, f.source_path, f.source_fingerprint,
               f.captured_at, f.telescope, f.camera, f.width, f.height, f.channels,
               f.binning_x, f.binning_y, f.gain, f.offset, f.readout_mode, f.bayer_pattern,
               f.exposure_s, f.camera_temp, f.filter_name, f.focal_length_mm,
               {rotation_column}, {validity_column}, {readout_name_column}, {is_master_column},
               {stray_light_column}, {grade_columns}, {dark_level_columns}
        FROM psf_guard_calibration_frame f {grade_join}
        {condition}
        ORDER BY f.kind, f.captured_at DESC, f.source_path COLLATE NOCASE
        "#
    ))?;
    let frames = statement
        .query_map(params, |row| {
            let quality = FrameGrade {
                grade: row.get(27)?,
                grade_code: row.get(30)?,
                grade_reason: row.get(28)?,
                quality_override: row
                    .get::<_, Option<String>>(29)?
                    .as_deref()
                    .and_then(|text| text.parse::<QualityOverride>().ok()),
            };
            Ok((
                row_to_frame(row)?,
                row.get::<_, Option<String>>(26)?,
                quality,
                (
                    row.get::<_, Option<f64>>(31)?,
                    row.get::<_, Option<f64>>(32)?,
                ),
            ))
        })?
        .map(|row| {
            row.map(
                |(frame, stray_light, quality, (level, sigma))| CalibrationFrameSummary {
                    frame_uuid: frame.frame_uuid,
                    rig_uuid: frame.rig_uuid,
                    kind: frame.kind,
                    // The server checks paths after releasing the shared database
                    // connection so slow storage cannot block unrelated queries.
                    source_exists: false,
                    source_path: frame.source_path.to_string_lossy().into_owned(),
                    captured_at: frame.captured_at,
                    camera: frame.camera,
                    width: frame.width,
                    height: frame.height,
                    binning_x: frame.binning_x,
                    binning_y: frame.binning_y,
                    gain: frame.gain,
                    offset: frame.offset,
                    readout_mode: frame.readout_mode,
                    readout_mode_name: frame.readout_mode_name,
                    is_master: frame.is_master,
                    bayer_pattern: frame.bayer_pattern,
                    exposure_s: frame.exposure_s,
                    camera_temp: frame.camera_temp,
                    filter: frame.filter,
                    focal_length_mm: frame.focal_length_mm,
                    rotation: frame.rotation,
                    valid_direction: frame.valid_direction,
                    dark_level: level,
                    dark_level_sigma: sigma,
                    stray_light,
                    quality,
                    kept_out: frame.kept_out,
                },
            )
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(frames)
}

/// Mark frames with a validity boundary (or clear one with `None`). Returns
/// how many rows changed. A catalog that could not be upgraded to carry the
/// column reports zero rather than failing.
pub fn set_frames_validity(
    conn: &Connection,
    frame_uuids: &[String],
    direction: Option<ValidDirection>,
) -> Result<usize> {
    if frame_uuids.is_empty() || !schema_exists(conn) {
        return Ok(0);
    }
    let has_validity = table_column_names(conn, "psf_guard_calibration_frame")?
        .iter()
        .any(|name| name.eq_ignore_ascii_case("valid_direction"));
    if !has_validity {
        anyhow::bail!(
            "this catalog has not been upgraded to record calibration validity; \
             open it with write access once and retry"
        );
    }
    let mut changed = 0usize;
    let mut statement = conn.prepare(
        "UPDATE psf_guard_calibration_frame
         SET valid_direction = ?1, updated_at = ?2
         WHERE frame_uuid = ?3",
    )?;
    let now = chrono::Utc::now().timestamp();
    for frame_uuid in frame_uuids {
        changed += statement.execute(rusqlite::params![
            direction.map(ValidDirection::as_str),
            now,
            frame_uuid
        ])?;
    }
    Ok(changed)
}

pub fn forget_frame(conn: &mut Connection, frame_uuid: &str) -> Result<CalibrationMutationOutcome> {
    forget_frames(conn, std::slice::from_ref(&frame_uuid.to_string()))
}

/// Remove several catalog records in one transaction — a whole night of a
/// kind at once — with the same transitive master invalidation a single
/// forget performs. The FITS files are never touched.
pub fn forget_frames(
    conn: &mut Connection,
    frame_uuids: &[String],
) -> Result<CalibrationMutationOutcome> {
    if frame_uuids.is_empty() || !schema_exists(conn) {
        return Ok(CalibrationMutationOutcome::default());
    }
    let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let uuid_set = frame_uuids
        .iter()
        .map(String::as_str)
        .collect::<std::collections::HashSet<_>>();
    let any_exists = {
        let mut statement = transaction
            .prepare("SELECT 1 FROM psf_guard_calibration_frame WHERE frame_uuid = ?1")?;
        frame_uuids
            .iter()
            .any(|uuid| statement.exists([uuid]).unwrap_or(false))
    };
    if !any_exists {
        return Ok(CalibrationMutationOutcome::default());
    }

    let invalid = twins::masters_citing(&transaction, &uuid_set)?;
    for master_uuid in &invalid {
        transaction.execute(
            "DELETE FROM psf_guard_calibration_master WHERE master_uuid = ?1",
            [master_uuid],
        )?;
    }
    let mut frames_removed = 0usize;
    {
        let mut statement =
            transaction.prepare("DELETE FROM psf_guard_calibration_frame WHERE frame_uuid = ?1")?;
        for frame_uuid in frame_uuids {
            frames_removed += statement.execute([frame_uuid])?;
        }
    }
    quality::forget(&transaction, frame_uuids)?;
    twins::forget_twins_of(&transaction, frame_uuids)?;
    twins::forget_merges_of(&transaction, frame_uuids)?;
    flat_groups::store::forget_frames(&transaction, frame_uuids)?;
    transaction.commit()?;
    Ok(CalibrationMutationOutcome {
        frames_removed,
        masters_removed: invalid.len(),
    })
}

pub fn clear_generated_masters(conn: &Connection) -> Result<CalibrationMutationOutcome> {
    if !schema_exists(conn) {
        return Ok(CalibrationMutationOutcome::default());
    }
    let masters_removed = conn.execute("DELETE FROM psf_guard_calibration_master", [])?;
    Ok(CalibrationMutationOutcome {
        frames_removed: 0,
        masters_removed,
    })
}

/// Merge PSF Guard calibration metadata into another scheduler database.
/// Generated master rows stay local because their cache paths belong to the
/// source host; the destination rebuilds them from the synced raw-frame set.
/// Grades travel with their frames, and so does a person's choice to keep a
/// frame out or use it anyway.
pub fn sync_library(
    source: &Connection,
    destination: &Transaction<'_>,
) -> Result<CalibrationSyncOutcome> {
    if !schema_exists(source) {
        return Ok(CalibrationSyncOutcome::default());
    }
    ensure_schema(destination)?;
    let rigs = sync_table_by_key(source, destination, "psf_guard_rig", "rig_uuid", None)?;
    let rig_bindings = sync_table_by_key(
        source,
        destination,
        "psf_guard_rig_binding",
        "binding_uuid",
        None,
    )?;
    // A repair on either side merged rows away. Its records travel, so a
    // merged row is never inserted again, the row it went into keeps the
    // file the repair chose, and a merged row this side still holds is
    // merged here as well.
    twins::sync_merges(source, destination)?;
    let merged = twins::merge_map(destination)?;
    let rules = FrameSyncRules {
        keepers: merged.values().cloned().collect(),
        merged: merged.clone(),
    };
    let frames = sync_table_by_key(
        source,
        destination,
        "psf_guard_calibration_frame",
        "frame_uuid",
        Some(&rules),
    )?;
    let folded = twins::fold_merged(destination, &merged)?;
    let (quality, mut choices) = quality::sync_quality(source, destination, &merged)?;
    // A person's splits, joins and choices for lights, by their flats and
    // lights, the newer winning.
    let flat_choices = flat_groups::override_store::sync(source, destination, &merged)?;
    choices.flat_groups = flat_choices.groups;
    choices.flat_lights = flat_choices.lights;
    Ok(CalibrationSyncOutcome {
        rigs,
        rig_bindings,
        frames,
        quality,
        choices,
        merged_rows: folded.rows,
        merged_masters: folded.masters,
    })
}

/// How a sync treats calibration frames a repair merged.
struct FrameSyncRules {
    /// Merged uuids and the row each went into: never inserted again.
    merged: HashMap<String, String>,
    /// Rows merges went into: they keep the file the repair chose.
    keepers: HashSet<String>,
}

/// The columns that say where a frame's file is, and which file.
const LOCATION_COLUMNS: &[&str] = &[
    "source_path",
    "source_fingerprint",
    "file_size",
    "file_mtime_ns",
];

fn sync_table_by_key(
    source: &Connection,
    destination: &Transaction<'_>,
    table: &str,
    key: &str,
    frames: Option<&FrameSyncRules>,
) -> Result<CalibrationSyncCounts> {
    let columns = table_column_names(source, table)?;
    let destination_columns = table_column_names(destination, table)?;
    let destination_set = destination_columns
        .iter()
        .map(|column| column.to_ascii_lowercase())
        .collect::<std::collections::HashSet<_>>();
    let columns = columns
        .into_iter()
        .filter(|column| destination_set.contains(&column.to_ascii_lowercase()))
        .filter(|column| !column.eq_ignore_ascii_case("id"))
        .collect::<Vec<_>>();
    let key_position = columns
        .iter()
        .position(|column| column.eq_ignore_ascii_case(key))
        .with_context(|| format!("{table} has no {key} column"))?;
    let quoted = columns
        .iter()
        .map(|column| format!("\"{column}\""))
        .collect::<Vec<_>>()
        .join(",");
    let mut source_statement = source.prepare(&format!("SELECT {quoted} FROM {table}"))?;
    let mut source_rows = source_statement.query([])?;
    let mut counts = CalibrationSyncCounts::default();
    while let Some(row) = source_rows.next()? {
        let mut values = (0..columns.len())
            .map(|index| row.get::<_, Value>(index))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let Value::Text(key_value) = values[key_position].clone() else {
            continue;
        };
        let key_value = &key_value;
        if frames.is_some_and(|rules| rules.merged.contains_key(key_value)) {
            counts.skipped += 1;
            continue;
        }
        let existing = destination
            .query_row(
                &format!("SELECT {quoted} FROM {table} WHERE \"{key}\" = ?1"),
                [key_value],
                |row| {
                    (0..columns.len())
                        .map(|index| row.get::<_, Value>(index))
                        .collect::<rusqlite::Result<Vec<_>>>()
                },
            )
            .optional()?;
        if let (Some(rules), Some(current)) = (frames, existing.as_ref())
            && rules.keepers.contains(key_value)
        {
            for (index, column) in columns.iter().enumerate() {
                if LOCATION_COLUMNS
                    .iter()
                    .any(|location| column.eq_ignore_ascii_case(location))
                {
                    values[index] = current[index].clone();
                }
            }
        }
        if existing.as_ref().is_some_and(|current| current == &values) {
            counts.unchanged += 1;
            continue;
        }
        if table == "psf_guard_calibration_frame"
            && let Some(path_position) = columns
                .iter()
                .position(|column| column.eq_ignore_ascii_case("source_path"))
        {
            // The frame at this path keeps a person's choice under its new
            // UUID; the grades follow from the next grading.
            quality::carry_choice(destination, &values[path_position], key_value)?;
            destination.execute(
                "DELETE FROM psf_guard_calibration_frame
                 WHERE source_path = ?1 AND frame_uuid <> ?2",
                params![values[path_position], key_value],
            )?;
        }
        if existing.is_some() {
            let update_columns = columns
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != key_position)
                .map(|(_, column)| column)
                .collect::<Vec<_>>();
            let assignments = update_columns
                .iter()
                .enumerate()
                .map(|(index, column)| format!("\"{column}\" = ?{}", index + 1))
                .collect::<Vec<_>>()
                .join(",");
            let update_values = values
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != key_position)
                .map(|(_, value)| value as &dyn rusqlite::ToSql);
            destination.execute(
                &format!(
                    "UPDATE {table} SET {assignments} WHERE \"{key}\" = ?{}",
                    update_columns.len() + 1
                ),
                rusqlite::params_from_iter(
                    update_values.chain(std::iter::once(key_value as &dyn rusqlite::ToSql)),
                ),
            )?;
            counts.updated += 1;
        } else {
            let placeholders = (1..=values.len())
                .map(|index| format!("?{index}"))
                .collect::<Vec<_>>()
                .join(",");
            destination.execute(
                &format!("INSERT INTO {table} ({quoted}) VALUES ({placeholders})"),
                rusqlite::params_from_iter(
                    values.iter().map(|value| value as &dyn rusqlite::ToSql),
                ),
            )?;
            counts.inserted += 1;
        }
    }
    Ok(counts)
}

pub(super) fn table_column_names(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut statement = conn.prepare(&format!("PRAGMA table_info('{table}')"))?;
    Ok(statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

fn count_kind(outcome: &mut CalibrationImportOutcome, kind: CalibrationKind) {
    match kind {
        CalibrationKind::Bias => outcome.bias += 1,
        CalibrationKind::Dark => outcome.dark += 1,
        CalibrationKind::DarkFlat => outcome.dark_flat += 1,
        CalibrationKind::Flat => outcome.flat += 1,
    }
}

pub(super) fn query_kind(
    conn: &Connection,
    kind: CalibrationKind,
) -> Result<Vec<CalibrationFrame>> {
    // See `select_for_light`: an un-upgraded catalog has no rotation column.
    if !schema_supports_current_reads(conn) {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(&format!(
        "{} WHERE f.kind = ?1 ORDER BY f.captured_at DESC, f.id DESC",
        frame_select(conn, &[])
    ))?;
    Ok(statement
        .query_map([kind.as_str()], row_to_frame)?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(super) fn row_to_frame(row: &rusqlite::Row<'_>) -> rusqlite::Result<CalibrationFrame> {
    let raw_kind: String = row.get(3)?;
    let kind = raw_kind.parse::<CalibrationKind>().ok().ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            format!("unknown calibration kind {raw_kind}").into(),
        )
    })?;
    let is_master = row.get::<_, Option<i64>>(25)?.unwrap_or(0) != 0;
    Ok(CalibrationFrame {
        id: row.get(0)?,
        frame_uuid: row.get(1)?,
        rig_uuid: row.get(2)?,
        kind,
        source_path: PathBuf::from(row.get::<_, String>(4)?),
        source_fingerprint: row.get(5)?,
        captured_at: row.get(6)?,
        telescope: row.get(7)?,
        camera: row.get(8)?,
        width: row.get(9)?,
        height: row.get(10)?,
        channels: row.get(11)?,
        binning_x: row.get(12)?,
        binning_y: row.get(13)?,
        gain: row.get(14)?,
        offset: row.get(15)?,
        readout_mode: row.get(16)?,
        bayer_pattern: row.get(17)?,
        exposure_s: row.get(18)?,
        camera_temp: row.get(19)?,
        filter: row.get(20)?,
        focal_length_mm: row.get(21)?,
        rotation: row.get(22)?,
        valid_direction: row
            .get::<_, Option<String>>(23)?
            .as_deref()
            .and_then(|text| text.parse::<ValidDirection>().ok()),
        // An empty string is the background pass's "read it, names none";
        // to matching that is the same as never recorded.
        readout_mode_name: row
            .get::<_, Option<String>>(24)?
            .filter(|name| !name.trim().is_empty()),
        is_master,
        // Adoption marks every external flat master `BIASSUB` and `DARKSUB`
        // ([`adopt_external_master`]): PSF Guard calibrates with one as a
        // dark-subtracted flat, so matching treats it as one too.
        dark_subtracted: is_master && kind == CalibrationKind::Flat,
        kept_out: quality::KeptOut {
            stray_light: row.get::<_, Option<String>>(26)?.as_deref(),
            grade: row
                .get::<_, Option<String>>(27)?
                .and_then(|text| text.parse().ok()),
            grade_reason: row.get::<_, Option<String>>(28)?.as_deref(),
            choice: row
                .get::<_, Option<String>>(29)?
                .and_then(|text| text.parse().ok()),
        }
        .reason(),
        source_verified: false,
    })
}

/// `SELECT … FROM` for the columns [`row_to_frame`] reads, in its order:
/// the frame's own, then its grade, the main finding and a person's choice,
/// which decide whether it is kept out. `extra` columns follow from index 30.
/// A catalog without the grade table (one this build could not upgrade)
/// reads those as NULL, so its stray-light marks still count. Callers add
/// `WHERE` and `ORDER BY` against the aliases `f` and `q`.
pub(super) fn frame_select(conn: &Connection, extra: &[&str]) -> String {
    let (grade, join) = if quality::table_exists(conn) {
        (
            "q.grade, q.reason, q.override_choice",
            "LEFT JOIN psf_guard_calibration_frame_quality q ON q.frame_uuid = f.frame_uuid",
        )
    } else {
        ("NULL, NULL, NULL", "")
    };
    let extra = extra
        .iter()
        .map(|column| format!(", {column}"))
        .collect::<String>();
    format!(
        "SELECT f.id, f.frame_uuid, f.rig_uuid, f.kind, f.source_path, f.source_fingerprint,
                f.captured_at, f.telescope, f.camera, f.width, f.height, f.channels,
                f.binning_x, f.binning_y, f.gain, f.offset, f.readout_mode, f.bayer_pattern,
                f.exposure_s, f.camera_temp, f.filter_name, f.focal_length_mm, f.rotation,
                f.valid_direction, f.readout_mode_name, f.is_master, f.stray_light,
                {grade}{extra}
         FROM psf_guard_calibration_frame f {join}"
    )
}

#[cfg(test)]
mod tests;
