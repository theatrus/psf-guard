//! Tests of creating the calibration tables and upgrading an older catalog.

use super::*;
use crate::calibration::catalog::query_kind;
use crate::calibration::tests::*;
use crate::calibration::*;
use crate::test_support::{fits_card, write_test_fits};
use std::io::Write;

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    table_column_names(conn, table).unwrap()
}

#[test]
fn opening_a_version_one_catalog_upgrades_it_in_place() {
    let conn = version_one_catalog();
    assert!(!columns(&conn, "psf_guard_calibration_frame")
        .iter()
        .any(|name| name == "rotation"));

    assert!(migrate_existing(&conn).unwrap(), "there was work to do");

    assert!(columns(&conn, "psf_guard_calibration_frame")
        .iter()
        .any(|name| name == "rotation"));
    assert!(schema_supports_current_reads(&conn));
    let version: i64 = conn
        .query_row(
            "SELECT version FROM psf_guard_calibration_schema WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, CALIBRATION_SCHEMA_VERSION);
}

#[test]
fn upgrading_twice_is_a_no_op() {
    let conn = version_one_catalog();
    assert!(migrate_existing(&conn).unwrap());
    assert!(!migrate_existing(&conn).unwrap(), "nothing left to do");
    assert!(!migrate_existing(&conn).unwrap());
}

#[test]
fn a_half_upgraded_catalog_finishes_the_job() {
    // An older build added the column from its own write path without
    // recording a version, so the step must survive being run over it.
    let conn = version_one_catalog();
    conn.execute_batch(
        "ALTER TABLE psf_guard_calibration_frame ADD COLUMN rotation REAL;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN valid_direction TEXT;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN readout_mode_name TEXT;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN is_master INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN dark_level REAL;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN dark_level_sigma REAL;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN stray_light TEXT;",
    )
    .unwrap();
    assert!(
        schema_supports_current_reads(&conn),
        "the physical shape is readable even while its version lags"
    );
    assert!(migrate_existing(&conn).unwrap());
    assert!(schema_supports_current_reads(&conn));
}

#[test]
fn a_current_version_row_does_not_hide_schema_drift() {
    let conn = version_one_catalog();
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = ?1 WHERE singleton = 1",
        [CALIBRATION_SCHEMA_VERSION],
    )
    .unwrap();
    assert!(!schema_supports_current_reads(&conn));

    assert!(
        migrate_existing(&conn).unwrap(),
        "the missing column was repaired"
    );
    assert!(schema_supports_current_reads(&conn));
    assert!(
        !migrate_existing(&conn).unwrap(),
        "the repair is idempotent"
    );
}

#[test]
fn a_catalog_with_no_psf_guard_tables_is_left_alone() {
    // Opening someone's scheduler database must not write to it.
    let conn = Connection::open_in_memory().unwrap();
    assert!(!migrate_existing(&conn).unwrap());
    assert!(!schema_exists(&conn));
    assert!(!schema_supports_current_reads(&conn));
}

#[test]
fn a_fresh_catalog_is_created_at_the_current_version() {
    let conn = Connection::open_in_memory().unwrap();
    ensure_schema(&conn).unwrap();
    assert!(schema_supports_current_reads(&conn));
    assert!(!migrate_existing(&conn).unwrap(), "nothing to upgrade");
}

#[test]
fn every_version_this_build_claims_has_a_step_that_reaches_it() {
    // The constant and the ladder live far apart. Bumping one without the
    // other would log a successful upgrade on every open while the catalog
    // stayed behind, and calibration would quietly vanish.
    assert_eq!(
        MIGRATIONS.last().map(|migration| migration.to_version),
        Some(CALIBRATION_SCHEMA_VERSION),
        "the last rung must reach the version this build claims"
    );
    let mut previous = 1;
    for migration in MIGRATIONS {
        assert!(
            migration.to_version > previous,
            "rungs must ascend; run_migrations walks them in order"
        );
        previous = migration.to_version;
    }
}

#[test]
fn a_stale_migrator_cannot_move_the_version_backward() {
    let conn = version_one_catalog();
    let newer_version = CALIBRATION_SCHEMA_VERSION + 1;
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = ?1 WHERE singleton = 1",
        [newer_version],
    )
    .unwrap();

    let (observed, advanced) = advance_schema_version(&conn, CALIBRATION_SCHEMA_VERSION).unwrap();
    assert!(!advanced);
    assert_eq!(observed, newer_version);
    assert_eq!(recorded_schema_version(&conn).unwrap(), newer_version);
}

#[test]
fn a_catalog_missing_the_columns_reports_absent_rather_than_failing() {
    let conn = version_one_catalog();
    assert!(!schema_supports_current_reads(&conn));
    let light = frame("/lights/one.fits", "LIGHT");
    assert!(select_for_light(&conn, &light).unwrap().bias.is_empty());
}

#[test]
fn two_openers_racing_the_same_upgrade_both_succeed() {
    // Both pass the column check, both try the ALTER, SQLite serializes
    // them and tells the loser the column already exists. That is the
    // state we wanted, so it is not a failure.
    let conn = version_one_catalog();
    add_column_if_missing(&conn, "psf_guard_calibration_frame", "rotation", "REAL").unwrap();
    assert!(
        add_column_if_missing(&conn, "psf_guard_calibration_frame", "rotation", "REAL").is_ok(),
        "the loser of the race must not report an upgrade failure"
    );
}

#[test]
fn a_catalog_from_a_newer_build_is_refused_rather_than_guessed_at() {
    let conn = version_one_catalog();
    // A newer build would have run every step this one knows about, so the
    // columns are there; it simply also knows steps this build does not.
    conn.execute_batch(
        "ALTER TABLE psf_guard_calibration_frame ADD COLUMN rotation REAL;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN valid_direction TEXT;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN readout_mode_name TEXT;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN is_master INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN dark_level REAL;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN dark_level_sigma REAL;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN stray_light TEXT;",
    )
    .unwrap();
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = ?1 WHERE singleton = 1",
        [CALIBRATION_SCHEMA_VERSION + 1],
    )
    .unwrap();
    let error = migrate_existing(&conn).unwrap_err().to_string();
    assert!(error.contains("newer than this build"), "{error}");
    // Refusing to upgrade it is not the same as refusing to read it.
    // Steps only add columns, so every column this build names is there.
    assert!(schema_supports_current_reads(&conn));
    let light = frame("/lights/one.fits", "LIGHT");
    assert!(select_for_light(&conn, &light).is_ok());
}

#[test]
fn upgrading_recovers_the_rotator_angle_the_catalog_never_recorded() {
    // Adding the `rotation` column left every existing row NULL, and NULL
    // reads as "no angle was written down", which matches any angle. A
    // library filled before the column existed therefore looked like one
    // where the rotator had never moved, and flats from nights an angle
    // apart were offered as one set. The files knew all along.
    let temp = tempfile::tempdir().unwrap();
    let flat = temp.path().join("flat.fits");
    let mut header = Vec::new();
    fits_card(&mut header, "SIMPLE  =                    T");
    fits_card(&mut header, "BITPIX  =                   16");
    fits_card(&mut header, "NAXIS   =                    2");
    fits_card(&mut header, "NAXIS1  =                    4");
    fits_card(&mut header, "NAXIS2  =                    4");
    fits_card(&mut header, "IMAGETYP= 'FLAT'");
    fits_card(&mut header, "ROTATANG=      101.98999786377");
    fits_card(&mut header, "END");
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut payload = vec![0_u8; 2880];
    payload[0] = 1;
    let mut file = std::fs::File::create(&flat).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&payload).unwrap();

    let conn = Connection::open_in_memory().unwrap();
    ensure_schema(&conn).unwrap();
    conn.execute(
        "INSERT INTO psf_guard_calibration_frame
               (frame_uuid, rig_uuid, kind, source_path, source_fingerprint, rotation, added_at, updated_at)
             VALUES ('u', 'r', 'flat', ?1, 'fp', NULL, 0, 0)",
        [flat.to_string_lossy().as_ref()],
    )
    .unwrap();
    // A flat whose file has gone must survive the upgrade, not stop it.
    conn.execute(
        "INSERT INTO psf_guard_calibration_frame
               (frame_uuid, rig_uuid, kind, source_path, source_fingerprint, rotation, added_at, updated_at)
             VALUES ('gone', 'r', 'flat', '/nowhere/missing.fits', 'fp', NULL, 0, 0)",
        [],
    )
    .unwrap();

    // The rung runs only while the catalog still claims a version that
    // predates it: on a current catalog every candidate was already
    // visited once, and re-reading headers on each open buys nothing.
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = 2 WHERE singleton = 1",
        [],
    )
    .unwrap();
    assert!(backfill_flat_rotation(&conn).unwrap(), "an angle was found");
    let recovered: Option<f64> = conn
        .query_row(
            "SELECT rotation FROM psf_guard_calibration_frame WHERE frame_uuid = 'u'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        recovered.is_some_and(|angle| (angle - 101.99).abs() < 0.01),
        "the angle comes off the file: {recovered:?}"
    );
    let missing: Option<f64> = conn
        .query_row(
            "SELECT rotation FROM psf_guard_calibration_frame WHERE frame_uuid = 'gone'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(missing, None, "a vanished file keeps its NULL");

    // Once the catalog records version 3 the rung is spent: it does not
    // re-read hundreds of headers on every open to learn nothing.
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = 3 WHERE singleton = 1",
        [],
    )
    .unwrap();
    assert!(!backfill_flat_rotation(&conn).unwrap());
}

#[test]
fn upgrading_opens_no_frame_files_and_the_background_pass_fills_names() {
    // Rung 6 used to read every calibration frame's header on the open
    // path. A frame on an unmounted share must not stall the upgrade:
    // the ladder completes without touching files, and the background
    // pass gives every frame a verdict later.
    let temp = tempfile::tempdir().unwrap();
    let named = temp.path().join("named.fits");
    let mut header = Vec::new();
    fits_card(&mut header, "SIMPLE  =                    T");
    fits_card(&mut header, "BITPIX  =                   16");
    fits_card(&mut header, "NAXIS   =                    2");
    fits_card(&mut header, "NAXIS1  =                    4");
    fits_card(&mut header, "NAXIS2  =                    4");
    fits_card(&mut header, "IMAGETYP= 'DARK'");
    fits_card(
        &mut header,
        "READOUTM= 'Extend Fullwell 2CMS' / Sensor readout mode",
    );
    fits_card(&mut header, "END");
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut payload = vec![0_u8; 2880];
    payload[0] = 1;
    let mut file = std::fs::File::create(&named).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&payload).unwrap();
    let nameless = temp.path().join("nameless.fits");
    write_test_fits(&nameless, "DARK", 100);

    let conn = version_one_catalog();
    conn.execute_batch(
        "ALTER TABLE psf_guard_calibration_frame ADD COLUMN rotation REAL;
             ALTER TABLE psf_guard_calibration_frame ADD COLUMN valid_direction TEXT;
             UPDATE psf_guard_calibration_schema SET version = 4;",
    )
    .unwrap();
    for (uuid, path, readout_mode) in [
        ("named", named.to_string_lossy().into_owned(), None),
        ("nameless", nameless.to_string_lossy().into_owned(), None),
        (
            "gone",
            "/nowhere/unmounted-share/dark.fits".to_string(),
            None,
        ),
        (
            "numeric",
            nameless.to_string_lossy().into_owned() + ".copy",
            Some(3),
        ),
    ] {
        conn.execute(
            "INSERT INTO psf_guard_calibration_frame
                   (frame_uuid, rig_uuid, kind, source_path, source_fingerprint,
                    readout_mode, added_at, updated_at)
                 VALUES (?1, 'r', 'dark', ?2, 'fp', ?3, 0, 0)",
            rusqlite::params![uuid, path, readout_mode],
        )
        .unwrap();
    }
    let name_of = |uuid: &str| -> Option<String> {
        conn.query_row(
            "SELECT readout_mode_name FROM psf_guard_calibration_frame WHERE frame_uuid = ?1",
            [uuid],
            |row| row.get(0),
        )
        .unwrap()
    };

    // The upgrade itself: every rung runs, nothing is read, no name is
    // written. (An in-memory catalog also takes no backup.)
    assert!(migrate_existing(&conn).unwrap());
    assert_eq!(
        recorded_schema_version(&conn).unwrap(),
        CALIBRATION_SCHEMA_VERSION
    );
    for uuid in ["named", "nameless", "gone", "numeric"] {
        assert_eq!(name_of(uuid), None, "{uuid} untouched by the ladder");
    }

    // A stop before the first chunk leaves every frame for a later pass.
    let stopped = backfill_readout_mode_names(&conn, || false, |_, _| {}).unwrap();
    assert_eq!(
        stopped,
        HeaderBackfillOutcome {
            pending: 3,
            ..Default::default()
        }
    );
    assert_eq!(name_of("named"), None);

    // The background pass gives each frame its verdict.
    let mut reported = Vec::new();
    let outcome =
        backfill_readout_mode_names(&conn, || true, |done, total| reported.push((done, total)))
            .unwrap();
    assert_eq!(
        outcome,
        HeaderBackfillOutcome {
            pending: 3,
            named: 1,
            nameless: 1,
            unreadable: 1,
        }
    );
    assert_eq!(reported, vec![(3, 3)]);
    assert_eq!(name_of("named").as_deref(), Some("Extend Fullwell 2CMS"));
    assert_eq!(name_of("nameless").as_deref(), Some(""), "read, names none");
    assert_eq!(
        name_of("gone"),
        None,
        "unreadable stays open for a later pass"
    );
    assert_eq!(
        name_of("numeric"),
        None,
        "a numeric mode is never a candidate"
    );

    // A later pass revisits only the unreadable file.
    let again = backfill_readout_mode_names(&conn, || true, |_, _| {}).unwrap();
    assert_eq!(again.pending, 1);
    assert_eq!(again.unreadable, 1);

    // The empty verdict reads back as "unknown" to matching.
    let frames = query_kind(&conn, CalibrationKind::Dark).unwrap();
    let read_back = frames
        .iter()
        .find(|frame| frame.frame_uuid == "nameless")
        .unwrap();
    assert_eq!(read_back.readout_mode_name, None);
}

#[test]
fn an_upgrade_backs_the_catalog_up_beside_itself_first() {
    let temp = tempfile::tempdir().unwrap();
    let catalog = temp.path().join("scheduler.sqlite");
    {
        let conn = Connection::open(&catalog).unwrap();
        ensure_schema(&conn).unwrap();
        conn.execute(
            "UPDATE psf_guard_calibration_schema SET version = 4 WHERE singleton = 1",
            [],
        )
        .unwrap();
    }
    let backups = || -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(temp.path())
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.contains(".psf-guard-backup-v"))
            })
            .collect();
        found.sort();
        found
    };

    let conn = Connection::open(&catalog).unwrap();
    assert!(migrate_existing(&conn).unwrap());
    let made = backups();
    assert_eq!(made.len(), 1, "one backup for one upgrade: {made:?}");
    let name = made[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("scheduler.sqlite.psf-guard-backup-v4-"),
        "{name}"
    );
    // The copy is the catalog as it was: still at schema 4, and a working
    // SQLite file.
    let copy =
        Connection::open_with_flags(&made[0], rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(recorded_schema_version(&copy).unwrap(), 4);

    // A catalog already current is not copied again.
    assert!(!migrate_existing(&conn).unwrap());
    assert_eq!(backups().len(), 1);

    // Older backups beyond the newest three are removed.
    for stamp in ["20240101-000000", "20240102-000000", "20240103-000000"] {
        std::fs::write(
            temp.path().join(format!(
                "scheduler.sqlite.psf-guard-backup-v2-{stamp}.sqlite"
            )),
            b"old",
        )
        .unwrap();
    }
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = 7 WHERE singleton = 1",
        [],
    )
    .unwrap();
    assert!(migrate_existing(&conn).unwrap());
    let kept = backups();
    assert_eq!(kept.len(), UPGRADE_BACKUPS_KEPT, "{kept:?}");
    assert!(kept
        .iter()
        .all(|path| !path.to_string_lossy().contains("-v2-20240101")));
}

#[test]
fn an_upgrade_inside_a_transaction_still_runs_but_takes_no_backup() {
    // The import path used to be the only place a CLI-opened catalog was
    // upgraded, inside its transaction. Entry points now upgrade first;
    // if one is missed the ladder must still work, just unbacked.
    let temp = tempfile::tempdir().unwrap();
    let catalog = temp.path().join("scheduler.sqlite");
    let mut conn = Connection::open(&catalog).unwrap();
    ensure_schema(&conn).unwrap();
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = 4 WHERE singleton = 1",
        [],
    )
    .unwrap();
    let tx = conn.transaction().unwrap();
    assert!(migrate_existing(&tx).unwrap());
    tx.commit().unwrap();
    assert_eq!(
        recorded_schema_version(&conn).unwrap(),
        CALIBRATION_SCHEMA_VERSION
    );
    let backups = std::fs::read_dir(temp.path())
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("psf-guard-backup")
        })
        .count();
    assert_eq!(backups, 0);
}

#[test]
fn upgrading_marks_the_masters_the_catalog_already_held() {
    let conn = Connection::open_in_memory().unwrap();
    ensure_schema(&conn).unwrap();
    for (uuid, image_type) in [("m", "MASTER DARK"), ("d", "DARK")] {
        conn.execute(
            "INSERT INTO psf_guard_calibration_frame
                   (frame_uuid, rig_uuid, kind, source_path, source_fingerprint,
                    image_type_raw, added_at, updated_at)
                 VALUES (?1, 'r', 'dark', ?2, 'fp', ?3, 0, 0)",
            rusqlite::params![uuid, format!("/{uuid}.fits"), image_type],
        )
        .unwrap();
    }
    let is_master = |uuid: &str| -> i64 {
        conn.query_row(
            "SELECT is_master FROM psf_guard_calibration_frame WHERE frame_uuid = ?1",
            [uuid],
            |row| row.get(0),
        )
        .unwrap()
    };
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = 7 WHERE singleton = 1",
        [],
    )
    .unwrap();
    assert!(backfill_is_master(&conn).unwrap());
    assert_eq!(is_master("m"), 1);
    assert_eq!(is_master("d"), 0);
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = 8 WHERE singleton = 1",
        [],
    )
    .unwrap();
    assert!(!backfill_is_master(&conn).unwrap(), "the rung is spent");
}
