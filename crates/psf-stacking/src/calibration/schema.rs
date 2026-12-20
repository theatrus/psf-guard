//! The calibration tables inside a catalog: their version, the steps that
//! upgrade an older catalog in place, and the backup taken before an upgrade.

use super::catalog::table_column_names;
use super::{flat_groups, night, quality, twins, CalibrationKind, CALIBRATION_SCHEMA_VERSION};
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension};
use std::path::{Path, PathBuf};

/// One rung of the upgrade ladder: the version it produces, and the step that
/// gets there from the version below it.
///
/// Two rules bind every step.
///
/// It must be safe to run twice. A catalog can arrive here half upgraded — an
/// older build added the `rotation` column from its write path without
/// recording a version — and the version row is written after the step, so a
/// crash in between leaves the step to run again.
///
/// It must never read a frame file. A library holds thousands of frames on
/// slow storage, and a rung runs on the open path before the server has bound
/// its port or logged a line. Anything that needs the files runs after
/// startup, in the background, resumably — see [`backfill_readout_mode_names`].
///
/// It must only add. Someone runs PSF Guard on two machines and one upgrades
/// first; the older build still has to read that catalog. Adding a column
/// leaves every older query working, which is why
/// [`schema_supports_current_reads`] checks physical columns instead of
/// rejecting a newer version number. Renaming or dropping one would not, and
/// would need a different mechanism than this ladder.
struct Migration {
    to_version: i64,
    apply: fn(&Connection) -> Result<bool>,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        to_version: 2,
        apply: add_rotation_column,
    },
    Migration {
        to_version: 3,
        apply: backfill_flat_rotation,
    },
    Migration {
        to_version: 4,
        apply: add_valid_direction_column,
    },
    Migration {
        to_version: 5,
        apply: add_readout_mode_name_column,
    },
    Migration {
        to_version: 6,
        apply: defer_readout_mode_name_backfill,
    },
    Migration {
        to_version: 7,
        apply: add_is_master_column,
    },
    Migration {
        to_version: 8,
        apply: backfill_is_master,
    },
    Migration {
        to_version: 9,
        apply: add_dark_level_columns_and_grades,
    },
];

/// Columns selected by the calibration matching and master-building paths.
///
/// The version row says which migrations should have run, but it is not proof
/// that their physical changes are present. Older write paths and interrupted
/// upgrades can leave the two out of step, so readers verify the shape they
/// actually need before issuing a query that names these columns.
const READABLE_FRAME_COLUMNS: &[&str] = &[
    "id",
    "frame_uuid",
    "rig_uuid",
    "kind",
    "source_path",
    "source_fingerprint",
    "captured_at",
    "telescope",
    "camera",
    "width",
    "height",
    "channels",
    "binning_x",
    "binning_y",
    "gain",
    "offset",
    "readout_mode",
    "bayer_pattern",
    "exposure_s",
    "camera_temp",
    "filter_name",
    "focal_length_mm",
    "rotation",
    "valid_direction",
    "readout_mode_name",
    "is_master",
    "dark_level",
    "dark_level_sigma",
    "stray_light",
];

/// Rung 9: the dark-level columns, then the grade table that came later
/// without a bump (see [`CALIBRATION_SCHEMA_VERSION`]).
fn add_dark_level_columns_and_grades(conn: &Connection) -> Result<bool> {
    let columns = add_dark_level_columns(conn)?;
    let grades = quality::add_quality_table(conn)?;
    // Flat grouping's tables came later still, the same way, and each
    // rig's site after them.
    let flat_groups = flat_groups::store::add_tables(conn)?;
    Ok(night::add_site_table(conn)? | flat_groups | grades | columns)
}

fn add_dark_level_columns(conn: &Connection) -> Result<bool> {
    // NULL is "not measured yet" and "no finding": every frame keeps matching
    // until the background pass measures and grades it.
    let mut changed = false;
    for (column, definition) in [
        ("dark_level", "REAL"),
        ("dark_level_sigma", "REAL"),
        ("stray_light", "TEXT"),
    ] {
        changed |= add_column_if_missing(conn, "psf_guard_calibration_frame", column, definition)?;
    }
    Ok(changed)
}

fn add_valid_direction_column(conn: &Connection) -> Result<bool> {
    // NULL means "no boundary": the frame keeps matching in both time
    // directions, exactly as every frame did before the column existed.
    add_column_if_missing(
        conn,
        "psf_guard_calibration_frame",
        "valid_direction",
        "TEXT",
    )
}

fn add_rotation_column(conn: &Connection) -> Result<bool> {
    // NULL means "not recorded", which the matcher treats as compatible, so
    // an upgraded catalog keeps matching the flats it matched before.
    // [`backfill_flat_rotation`] then fills in what the files actually say.
    add_column_if_missing(conn, "psf_guard_calibration_frame", "rotation", "REAL")
}

/// Read the rotator angle off the flats that predate the `rotation` column.
///
/// Adding the column left every existing row NULL, and NULL means "not
/// recorded", which matching treats as compatible with any angle. A library
/// filled before the column existed therefore looked like one where the
/// rotator had never moved, and flats from nights an angle apart were offered
/// as one coherent set. The files knew all along; only the catalog did not.
///
/// Flats alone, because only a flat records an optical path — that also keeps
/// this to the smallest group in a library, where darks and biases usually
/// outnumber flats many times over. Headers only, no pixels. A file that has
/// moved away or has no `ROTATANG` keeps its NULL and is read, as before, as
/// an angle nobody wrote down.
fn backfill_flat_rotation(conn: &Connection) -> Result<bool> {
    // Data rungs run once, unlike column rungs, whose re-runs are free. A
    // flat whose file has no ROTATANG keeps its NULL forever, so re-reading
    // every NULL row's header on each open pays hundreds of file reads per
    // connection to learn nothing — a real catalog held 238 such flats and
    // paid on every open. Import records the angle itself now; the only rows
    // this can ever fill are the ones that existed before the column did,
    // and those were visited the first time.
    if recorded_schema_version(conn)? >= 3 {
        return Ok(false);
    }
    // A rung must survive a catalog that predates the columns it reads. This
    // one needs `kind` and `source_path` to find a flat and its file at all,
    // and a catalog without them holds no frame this could fill in. Failing
    // here would stall the ladder and leave every later rung unrun.
    let columns = table_column_names(conn, "psf_guard_calibration_frame").unwrap_or_default();
    let has = |wanted: &str| {
        columns
            .iter()
            .any(|column| column.eq_ignore_ascii_case(wanted))
    };
    if !(has("kind") && has("source_path") && has("rotation")) {
        return Ok(false);
    }

    let pending: Vec<(i64, String)> = conn
        .prepare(
            "SELECT id, source_path FROM psf_guard_calibration_frame
             WHERE kind = ?1 AND rotation IS NULL",
        )?
        .query_map([CalibrationKind::Flat.as_str()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if pending.is_empty() {
        return Ok(false);
    }

    let mut recovered = 0_usize;
    for (id, source_path) in &pending {
        let meta = crate::frame_headers::read_frame_meta(Path::new(source_path));
        let Some(rotation) = meta.rotator_position else {
            continue;
        };
        conn.execute(
            "UPDATE psf_guard_calibration_frame SET rotation = ?1 WHERE id = ?2",
            rusqlite::params![rotation, id],
        )?;
        recovered += 1;
    }
    tracing::info!(
        "calibration upgrade: recovered a rotator angle for {recovered} of {} flat(s)",
        pending.len()
    );
    Ok(recovered > 0)
}

fn add_readout_mode_name_column(conn: &Connection) -> Result<bool> {
    // NULL means "not recorded", which matching treats as compatible, so an
    // upgraded catalog keeps matching what it matched before until
    // [`backfill_readout_mode_name`] reads the names off the files.
    add_column_if_missing(
        conn,
        "psf_guard_calibration_frame",
        "readout_mode_name",
        "TEXT",
    )
}

/// Rung 6 used to read the readout mode's name off every calibration frame
/// here, on the open path. A N.I.N.A. library names its mode on every frame,
/// so that meant opening thousands of FITS headers serially, on a NAS, before
/// the server had bound its port or logged a word — and a 0.9.2 upgrade that
/// "did not start" for minutes. The rung now does nothing; the names are
/// filled by [`backfill_readout_mode_names`], which the server runs after it
/// is up, in chunks, resumably. A rung must never read a frame file.
fn defer_readout_mode_name_backfill(_conn: &Connection) -> Result<bool> {
    Ok(false)
}

/// How many frames one background pass writes per transaction. Small enough
/// that a lock held by N.I.N.A. costs one short retry, large enough that a
/// library of thousands finishes in a few dozen commits.
const HEADER_BACKFILL_CHUNK: usize = 100;

/// What one pass of [`backfill_readout_mode_names`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HeaderBackfillOutcome {
    /// Rows that still had no readout-mode verdict when the pass began.
    pub pending: usize,
    /// Frames whose header named a mode, now recorded.
    pub named: usize,
    /// Frames read fine but name no mode; marked so they are not read again.
    pub nameless: usize,
    /// Files that could not be read this time; left for a later pass.
    pub unreadable: usize,
}

/// Fill in the readout mode's name for frames imported before the catalog
/// kept it, off the open path.
///
/// Reads headers only. Each frame gets one of three verdicts: the name its
/// header spells, an empty string meaning "read it, names none" so it is
/// never opened again, or — when the file could not be read at all, as with
/// an unmounted share — nothing, so a later pass tries again. Work is
/// committed every [`HEADER_BACKFILL_CHUNK`] frames, so a restart or a lock
/// held by the capture software loses at most one chunk. `progress` is told
/// how many of the pending frames have been handled after each chunk, and
/// `keep_going` is asked before each one, so a server stop ends the pass at
/// a commit.
pub fn backfill_readout_mode_names(
    conn: &Connection,
    keep_going: impl Fn() -> bool,
    progress: impl FnMut(usize, usize),
) -> Result<HeaderBackfillOutcome> {
    backfill_readout_mode_names_in_steps(
        || pending_readout_modes(conn),
        |verdicts, outcome| record_readout_modes(conn, verdicts, outcome),
        keep_going,
        progress,
    )
}

/// [`backfill_readout_mode_names`] with each database step its own call:
/// `pending` reads the frames to check, and `record` writes one chunk's
/// verdicts. Headers are read between them, with no connection held.
pub fn backfill_readout_mode_names_in_steps(
    pending: impl FnOnce() -> Result<Option<Vec<(i64, String)>>>,
    mut record: impl FnMut(&[(i64, Option<String>)], &mut HeaderBackfillOutcome) -> Result<()>,
    keep_going: impl Fn() -> bool,
    mut progress: impl FnMut(usize, usize),
) -> Result<HeaderBackfillOutcome> {
    let Some(pending) = pending()? else {
        return Ok(HeaderBackfillOutcome::default());
    };
    let mut outcome = HeaderBackfillOutcome {
        pending: pending.len(),
        ..Default::default()
    };
    let mut handled = 0_usize;
    for chunk in pending.chunks(HEADER_BACKFILL_CHUNK) {
        if !keep_going() {
            break;
        }
        let verdicts: Vec<(i64, Option<String>)> = chunk
            .iter()
            .map(|(id, source_path)| {
                let meta = crate::frame_headers::read_frame_meta(Path::new(source_path));
                if !meta.readable {
                    return (*id, None);
                }
                (*id, Some(meta.readout_mode_name.unwrap_or_default()))
            })
            .collect();
        record(&verdicts, &mut outcome)?;
        handled += chunk.len();
        progress(handled, pending.len());
    }
    Ok(outcome)
}

/// The frames whose readout mode's name is still unknown, by id with their
/// file, or `None` when the catalog's schema has no calibration frames yet.
pub fn pending_readout_modes(conn: &Connection) -> Result<Option<Vec<(i64, String)>>> {
    if !schema_supports_current_reads(conn) {
        return Ok(None);
    }
    // A row with a numeric readout mode came from a numeric header, which
    // can never yield a name; a row already given a verdict is done.
    let pending = conn
        .prepare(
            "SELECT id, source_path FROM psf_guard_calibration_frame
             WHERE readout_mode_name IS NULL AND readout_mode IS NULL
             ORDER BY id",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(pending))
}

/// Write one chunk's verdicts in one transaction, and count them.
pub fn record_readout_modes(
    conn: &Connection,
    verdicts: &[(i64, Option<String>)],
    outcome: &mut HeaderBackfillOutcome,
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    let mut counted = HeaderBackfillOutcome::default();
    {
        let mut update = tx.prepare(
            "UPDATE psf_guard_calibration_frame SET readout_mode_name = ?1 WHERE id = ?2",
        )?;
        for (id, verdict) in verdicts {
            match verdict {
                Some(name) => {
                    update.execute(rusqlite::params![name, id])?;
                    if name.is_empty() {
                        counted.nameless += 1;
                    } else {
                        counted.named += 1;
                    }
                }
                None => counted.unreadable += 1,
            }
        }
    }
    tx.commit()?;
    outcome.named += counted.named;
    outcome.nameless += counted.nameless;
    outcome.unreadable += counted.unreadable;
    Ok(())
}

fn add_is_master_column(conn: &Connection) -> Result<bool> {
    // Zero means "a raw frame", which is what every row was taken for before
    // the column existed; [`backfill_is_master`] then marks the masters.
    add_column_if_missing(
        conn,
        "psf_guard_calibration_frame",
        "is_master",
        "INTEGER NOT NULL DEFAULT 0",
    )
}

/// Mark the masters that were imported before the catalog could tell them
/// from raw frames. The header's own word for it was recorded as
/// `image_type_raw` all along, so this is one UPDATE and reads no files.
fn backfill_is_master(conn: &Connection) -> Result<bool> {
    if recorded_schema_version(conn)? >= 8 {
        return Ok(false);
    }
    let columns = table_column_names(conn, "psf_guard_calibration_frame").unwrap_or_default();
    let has = |wanted: &str| {
        columns
            .iter()
            .any(|column| column.eq_ignore_ascii_case(wanted))
    };
    if !(has("is_master") && has("image_type_raw")) {
        return Ok(false);
    }
    let marked = conn.execute(
        "UPDATE psf_guard_calibration_frame SET is_master = 1
         WHERE is_master = 0 AND UPPER(COALESCE(image_type_raw, '')) LIKE '%MASTER%'",
        [],
    )?;
    if marked > 0 {
        tracing::info!("calibration upgrade: marked {marked} imported master(s)");
    }
    Ok(marked > 0)
}

pub(super) fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    declaration: &str,
) -> Result<bool> {
    let present = table_column_names(conn, table)?
        .iter()
        .any(|name| name.eq_ignore_ascii_case(column));
    if present {
        return Ok(false);
    }
    match conn.execute_batch(&format!(
        "ALTER TABLE {table} ADD COLUMN {column} {declaration};"
    )) {
        Ok(()) => Ok(true),
        // Two processes can open the same catalog at the same moment, both
        // find the column missing, and both try to add it. SQLite serializes
        // the writes, so one wins and the other is told the column is already
        // there — which is the state we wanted. Treating that as a failure
        // would make the loser log an upgrade error and report no calibration
        // library for a catalog that had just been upgraded correctly.
        Err(error) => {
            let present_after_error = table_column_names(conn, table)
                .map(|columns| columns.iter().any(|name| name.eq_ignore_ascii_case(column)))
                .unwrap_or(false);
            if present_after_error {
                Ok(false)
            } else {
                Err(error).with_context(|| format!("adding {table}.{column}"))
            }
        }
    }
}

pub(super) fn recorded_schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT version FROM psf_guard_calibration_schema WHERE singleton = 1",
        [],
        |row| row.get(0),
    )?)
}

/// Advance the migration cursor without ever overwriting a version written by
/// a newer process. Return the version currently stored and whether this call
/// moved it.
fn advance_schema_version(conn: &Connection, to_version: i64) -> Result<(i64, bool)> {
    let advanced = conn.execute(
        "UPDATE psf_guard_calibration_schema
         SET version = ?1
         WHERE singleton = 1 AND version < ?1",
        [to_version],
    )? > 0;
    Ok((recorded_schema_version(conn)?, advanced))
}

/// Run every idempotent physical check and advance the stored version through
/// any steps this catalog still needs. Assumes the tables exist.
fn run_migrations(conn: &Connection) -> Result<bool> {
    let mut version = recorded_schema_version(conn)?;
    if version > CALIBRATION_SCHEMA_VERSION {
        anyhow::bail!(
            "PSF Guard calibration schema version {version} is newer than this build \
             supports (expected at most {CALIBRATION_SCHEMA_VERSION}); upgrade PSF Guard"
        );
    }
    let mut changed = false;
    for migration in MIGRATIONS {
        // Another process may have advanced the catalog since the previous
        // rung. Known physical steps are additive, but this build must stop
        // before changing a schema whose recorded version is now newer.
        version = recorded_schema_version(conn)?;
        if version > CALIBRATION_SCHEMA_VERSION {
            anyhow::bail!(
                "PSF Guard calibration schema version {version} is newer than this build \
                 supports (expected at most {CALIBRATION_SCHEMA_VERSION}); upgrade PSF Guard"
            );
        }
        // The version row is a migration cursor, not proof that the physical
        // change survived. Each step is required to be idempotent, so rerun
        // it even at the recorded version and repair supported schema drift.
        changed |= (migration.apply)(conn).with_context(|| {
            format!(
                "upgrading the PSF Guard calibration schema to version {}",
                migration.to_version
            )
        })?;
        if version < migration.to_version {
            let (observed, advanced) = advance_schema_version(conn, migration.to_version)?;
            version = observed;
            changed |= advanced;
            if advanced {
                tracing::info!("Upgraded the PSF Guard calibration schema to version {version}");
            }
        } else {
            // Detect a concurrent newer writer even when this rung needed no
            // cursor update of its own.
            version = recorded_schema_version(conn)?;
        }
        if version > CALIBRATION_SCHEMA_VERSION {
            anyhow::bail!(
                "PSF Guard calibration schema version {version} is newer than this build \
                 supports (expected at most {CALIBRATION_SCHEMA_VERSION}); upgrade PSF Guard"
            );
        }
    }
    Ok(changed)
}

/// Upgrade a catalog that already carries PSF Guard's tables, and report
/// whether there was anything to upgrade.
///
/// This never creates the calibration tables. A catalog that has never held
/// calibration data is left alone by this function; the first calibration
/// import creates those tables.
pub fn migrate_existing(conn: &Connection) -> Result<bool> {
    if !schema_exists(conn) {
        return Ok(false);
    }
    if recorded_schema_version(conn)? < CALIBRATION_SCHEMA_VERSION {
        backup_before_upgrade(conn)?;
    }
    run_migrations(conn)
}

/// How many upgrade backups of one catalog are kept; the oldest go as new
/// ones arrive, so a catalog that has crossed many versions does not carry
/// one full copy per version forever.
const UPGRADE_BACKUPS_KEPT: usize = 3;

/// Snapshot the catalog file beside itself before the schema ladder changes
/// it. `VACUUM INTO` takes a consistent copy through SQLite, so a capture
/// program mid-write cannot tear it and a WAL is folded in. Only a real,
/// writable file outside a transaction is backed up; an in-memory or
/// read-only catalog has nothing to lose or cannot be upgraded anyway. A
/// backup that cannot be written stops the upgrade: the catalog stays as it
/// is and readable, and the warning names the path to clear.
fn backup_before_upgrade(conn: &Connection) -> Result<()> {
    let Some(path) = conn.path().filter(|path| !path.is_empty()) else {
        return Ok(());
    };
    let path = Path::new(path);
    if !path.is_file() || conn.is_readonly(rusqlite::MAIN_DB)? {
        return Ok(());
    }
    if !conn.is_autocommit() {
        // Inside someone else's transaction there is no consistent moment to
        // copy from; the entry points upgrade before they begin one.
        tracing::debug!(
            "skipping the upgrade backup of {}: called inside a transaction",
            path.display()
        );
        return Ok(());
    }
    let version = recorded_schema_version(conn)?;
    let backup = upgrade_backup_path(path, version);
    conn.execute("VACUUM INTO ?1", [backup.to_string_lossy().as_ref()])
        .with_context(|| format!("backing up {} to {}", path.display(), backup.display()))?;
    tracing::info!(
        "Backed up {} to {} before upgrading its PSF Guard tables from schema {version} to {}",
        path.display(),
        backup.display(),
        CALIBRATION_SCHEMA_VERSION
    );
    prune_upgrade_backups(path);
    Ok(())
}

/// `<catalog>.psf-guard-backup-v<schema>-<UTC stamp>.sqlite`, beside the
/// catalog so it is found where the catalog is looked for.
fn upgrade_backup_path(catalog: &Path, version: i64) -> PathBuf {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let name = catalog
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "catalog".into());
    catalog.with_file_name(format!("{name}.psf-guard-backup-v{version}-{stamp}.sqlite"))
}

fn upgrade_backup_prefix(catalog: &Path) -> String {
    format!(
        "{}.psf-guard-backup-v",
        catalog
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "catalog".into())
    )
}

/// Keep the newest [`UPGRADE_BACKUPS_KEPT`] backups of this catalog. Names
/// sort by version then UTC stamp, so lexical order is age order.
fn prune_upgrade_backups(catalog: &Path) {
    let Some(directory) = catalog.parent() else {
        return;
    };
    let prefix = upgrade_backup_prefix(catalog);
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut backups: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".sqlite"))
        })
        .collect();
    backups.sort();
    let excess = backups.len().saturating_sub(UPGRADE_BACKUPS_KEPT);
    for old in backups.into_iter().take(excess) {
        match std::fs::remove_file(&old) {
            Ok(()) => tracing::info!("Removed old upgrade backup {}", old.display()),
            Err(error) => tracing::warn!("Could not remove old backup {}: {error}", old.display()),
        }
    }
}

/// Whether this catalog's PSF Guard tables carry every frame column this build
/// reads, regardless of what the version row claims.
///
/// An older or read-only catalog can have the required columns while its
/// version row still lags; it remains safe to read. Conversely, a version row
/// at or above the current number is not allowed to hide a missing physical
/// column and recreate the `no such column` failure this guard prevents.
pub fn schema_supports_current_reads(conn: &Connection) -> bool {
    if !schema_exists(conn) {
        return false;
    }
    let complete = table_column_names(conn, "psf_guard_calibration_frame")
        .map(|columns| {
            READABLE_FRAME_COLUMNS.iter().all(|required| {
                columns
                    .iter()
                    .any(|column| column.eq_ignore_ascii_case(required))
            })
        })
        .unwrap_or(false);
    if !complete {
        // Loud, because the alternative is a stack or export quietly
        // calibrating nothing. This is the one state a user has to act on.
        tracing::warn!(
            "This catalog's calibration tables are missing columns this build reads and \
             could not be upgraded, so no calibration will be applied. Open it with \
             write access once to upgrade it."
        );
    }
    complete
}

pub fn ensure_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS psf_guard_calibration_schema (
            singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
            version   INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS psf_guard_rig (
            rig_uuid      TEXT PRIMARY KEY,
            signature     TEXT NOT NULL UNIQUE,
            name          TEXT NOT NULL,
            profile_id    TEXT,
            telescope     TEXT,
            camera        TEXT,
            width         INTEGER,
            height        INTEGER,
            binning_x     INTEGER,
            binning_y     INTEGER,
            created_at    INTEGER NOT NULL,
            updated_at    INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS psf_guard_calibration_frame (
            id                 INTEGER PRIMARY KEY AUTOINCREMENT,
            frame_uuid         TEXT NOT NULL UNIQUE,
            rig_uuid           TEXT NOT NULL,
            kind               TEXT NOT NULL CHECK (kind IN ('bias', 'dark', 'dark_flat', 'flat')),
            source_path        TEXT NOT NULL UNIQUE,
            source_fingerprint TEXT NOT NULL,
            captured_at        INTEGER,
            image_type_raw     TEXT,
            telescope          TEXT,
            camera             TEXT,
            width              INTEGER,
            height             INTEGER,
            channels           INTEGER,
            binning_x          INTEGER,
            binning_y          INTEGER,
            gain               INTEGER,
            offset             INTEGER,
            readout_mode       INTEGER,
            readout_mode_name  TEXT,
            is_master          INTEGER NOT NULL DEFAULT 0,
            bayer_pattern      TEXT,
            bayer_x_offset     INTEGER,
            bayer_y_offset     INTEGER,
            exposure_s         REAL,
            camera_temp        REAL,
            filter_name        TEXT,
            focal_length_mm    REAL,
            rotation           REAL,
            valid_direction    TEXT,
            dark_level         REAL,
            dark_level_sigma   REAL,
            stray_light        TEXT,
            file_size          INTEGER,
            file_mtime_ns      TEXT,
            added_at           INTEGER NOT NULL,
            updated_at         INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_psf_guard_calibration_frame_match
            ON psf_guard_calibration_frame
               (kind, camera, width, height, binning_x, binning_y, gain, offset, readout_mode);
        CREATE INDEX IF NOT EXISTS idx_psf_guard_calibration_frame_rig
            ON psf_guard_calibration_frame(rig_uuid, kind);

        CREATE TABLE IF NOT EXISTS psf_guard_rig_binding (
            binding_uuid TEXT PRIMARY KEY,
            rig_uuid     TEXT NOT NULL,
            profile_id   TEXT NOT NULL,
            created_at   INTEGER NOT NULL,
            UNIQUE(rig_uuid, profile_id)
        );

        CREATE TABLE IF NOT EXISTS psf_guard_calibration_master (
            master_uuid         TEXT PRIMARY KEY,
            rig_uuid            TEXT NOT NULL,
            kind                TEXT NOT NULL CHECK (kind IN ('bias', 'dark', 'dark_flat', 'flat')),
            cache_path          TEXT NOT NULL UNIQUE,
            source_set_hash     TEXT NOT NULL,
            source_count        INTEGER NOT NULL,
            source_frame_uuids  TEXT NOT NULL,
            created_at          INTEGER NOT NULL,
            seiza_version       TEXT NOT NULL,
            cache_version       INTEGER NOT NULL,
            exposure_s          REAL,
            filter_name         TEXT,
            camera_temp         REAL,
            bias_master_uuid    TEXT,
            dark_master_uuid    TEXT,
            statistics_json     TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_psf_guard_calibration_master_lookup
            ON psf_guard_calibration_master(rig_uuid, kind, source_set_hash);
        "#,
    )
    .context("creating PSF Guard calibration tables")?;
    conn.execute_batch(quality::QUALITY_TABLE_SQL)
        .context("creating PSF Guard calibration tables")?;
    conn.execute_batch(twins::TWIN_TABLE_SQL)
        .context("creating PSF Guard calibration tables")?;
    conn.execute_batch(flat_groups::store::TABLES_SQL)
        .context("creating PSF Guard calibration tables")?;
    conn.execute_batch(night::SITE_TABLE_SQL)
        .context("creating PSF Guard calibration tables")?;
    conn.execute_batch(flat_groups::override_store::TABLES_SQL)
        .context("creating PSF Guard calibration tables")?;
    // A catalog that has just had its tables created is already at the
    // current version; one that had them from an older build is stamped with
    // whatever it was, and the ladder below carries it up.
    conn.execute(
        "INSERT INTO psf_guard_calibration_schema (singleton, version)
             VALUES (1, ?1)
             ON CONFLICT(singleton) DO NOTHING",
        [CALIBRATION_SCHEMA_VERSION],
    )?;
    run_migrations(conn).map(|_| ())
}

pub fn schema_exists(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master
         WHERE type = 'table' AND name = 'psf_guard_calibration_frame'",
        [],
        |_| Ok(()),
    )
    .optional()
    .map(|row| row.is_some())
    .unwrap_or(false)
}

#[cfg(test)]
mod tests;
