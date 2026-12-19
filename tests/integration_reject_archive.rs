//! End-to-end test for the out-of-tree reject archive (A7).
//!
//! Builds a tempdir with a NINA-style layout, a SQLite DB containing the
//! Target Scheduler tables (including the v22 `guid` column required by
//! the archive feature), rejects three images, then exercises the
//! `move_rejects` orchestrator. Verifies the move plan, the on-disk
//! result, the `psf_guard_archive` row, the manifest file, and
//! idempotent re-runs.

use std::fs;
use std::path::PathBuf;

use psf_guard_frames::commands::reject_archive::{
    ensure_archive_schema, move_rejects, require_target_scheduler_guid, resolve_config,
    restore_rejects, MoveRejectsOptions, RestoreRejectsOptions, RestoreRejectsSummary,
};
use rusqlite::{params, Connection};
use tempfile::tempdir;

struct Fixture {
    _tmp: tempfile::TempDir,
    image_dir: PathBuf,
    db_path: PathBuf,
    // Per-image absolute source paths so the test can assert their move/non-move.
    img1_src: PathBuf, // rejected, has sidecars
    img2_src: PathBuf, // rejected, no sidecars
    img3_src: PathBuf, // accepted, must NOT move
}

/// Build a self-contained NINA-style layout:
///
/// ```
/// images/
///   M31/
///     2026-04-16/
///       LIGHT/
///         img_0028.fits          (rejected) + .txt + .json sidecars
///         img_0029.fits          (rejected, no sidecars)
///         img_0030.fits          (accepted)
///   M42/
///     2026-04-17/
///       LIGHT/
///         (calibration master that must not be touched)
///         Bias_master.fits
/// ```
fn build_fixture() -> Fixture {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let image_dir = root.join("images");
    let m31_light = image_dir.join("M31").join("2026-04-16").join("LIGHT");
    let m42_light = image_dir.join("M42").join("2026-04-17").join("LIGHT");
    fs::create_dir_all(&m31_light).unwrap();
    fs::create_dir_all(&m42_light).unwrap();

    let img1_src = m31_light.join("img_0028.fits");
    fs::write(&img1_src, b"primary 28").unwrap();
    fs::write(m31_light.join("img_0028.txt"), b"notes 28").unwrap();
    fs::write(m31_light.join("img_0028.json"), b"json 28").unwrap();
    // Non-matching extension; should NOT move.
    fs::write(m31_light.join("img_0028.log"), b"log 28").unwrap();

    let img2_src = m31_light.join("img_0029.fits");
    fs::write(&img2_src, b"primary 29").unwrap();

    let img3_src = m31_light.join("img_0030.fits");
    fs::write(&img3_src, b"primary 30 accepted").unwrap();

    // Calibration master in a different folder — same .fits ext but
    // different stem from any LIGHT, never touched.
    fs::write(m42_light.join("Bias_master.fits"), b"bias").unwrap();

    let db_path = root.join("scheduler.sqlite");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE project (
            Id INTEGER PRIMARY KEY,
            profileId TEXT,
            name TEXT NOT NULL,
            description TEXT
        );
        CREATE TABLE target (
            Id INTEGER PRIMARY KEY,
            projectId INTEGER NOT NULL,
            name TEXT NOT NULL,
            active INTEGER NOT NULL DEFAULT 1,
            ra REAL,
            dec REAL
        );
        CREATE TABLE acquiredimage (
            Id INTEGER PRIMARY KEY,
            projectId INTEGER NOT NULL,
            targetId INTEGER NOT NULL,
            acquireddate INTEGER,
            filtername TEXT NOT NULL,
            gradingStatus INTEGER NOT NULL DEFAULT 0,
            metadata TEXT NOT NULL DEFAULT '{}',
            rejectreason TEXT,
            profileId TEXT,
            guid TEXT
        );

        INSERT INTO project (Id, profileId, name) VALUES (1, 'default', 'M31');
        INSERT INTO target (Id, projectId, name) VALUES (1, 1, 'M31');
    "#,
    )
    .unwrap();

    // 1700000000 = 2023-11-14 UTC; date doesn't matter for the archive
    // logic — we go through directory_tree fallback. The metadata FileName
    // is what matters for source-on-disk discovery.
    let insert = "INSERT INTO acquiredimage
        (Id, projectId, targetId, acquireddate, filtername, gradingStatus, metadata, guid)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?)";
    conn.execute(
        insert,
        params![
            1,
            1,
            1,
            1700000000i64,
            "L",
            2, // Rejected
            r#"{"FileName": "img_0028.fits"}"#,
            "guid-img-28",
        ],
    )
    .unwrap();
    conn.execute(
        insert,
        params![
            2,
            1,
            1,
            1700000100i64,
            "L",
            2,
            r#"{"FileName": "img_0029.fits"}"#,
            "guid-img-29",
        ],
    )
    .unwrap();
    conn.execute(
        insert,
        params![
            3,
            1,
            1,
            1700000200i64,
            "L",
            1, // Accepted — must NOT move
            r#"{"FileName": "img_0030.fits"}"#,
            "guid-img-30",
        ],
    )
    .unwrap();

    Fixture {
        _tmp: tmp,
        image_dir,
        db_path,
        img1_src,
        img2_src,
        img3_src,
    }
}

fn open_conn(path: &std::path::Path) -> Connection {
    Connection::open(path).unwrap()
}

fn run_archive(
    fixture: &Fixture,
    dry_run: bool,
) -> psf_guard_frames::commands::reject_archive::MoveRejectsSummary {
    let conn = open_conn(&fixture.db_path);
    require_target_scheduler_guid(&conn).unwrap();
    ensure_archive_schema(&conn).unwrap();

    let config = resolve_config(None, None, None, None).unwrap();
    let options = MoveRejectsOptions {
        config,
        project_filter: None,
        target_filter: None,
        dry_run,
        source_db_slug: "test-rig".into(),
        verbose: false,
    };
    let dirs = vec![fixture.image_dir.to_string_lossy().into_owned()];
    move_rejects(&conn, &dirs, &options).unwrap()
}

fn run_restore(fixture: &Fixture, options: RestoreRejectsOptions) -> RestoreRejectsSummary {
    let conn = open_conn(&fixture.db_path);
    require_target_scheduler_guid(&conn).unwrap();
    restore_rejects(&conn, &options).unwrap()
}

fn set_grade(fixture: &Fixture, image_id: i64, grade: i32) {
    let conn = open_conn(&fixture.db_path);
    conn.execute(
        "UPDATE acquiredimage SET gradingStatus = ?1 WHERE Id = ?2",
        params![grade, image_id],
    )
    .unwrap();
}

#[test]
fn dry_run_leaves_filesystem_and_db_alone() {
    let fixture = build_fixture();
    let summary = run_archive(&fixture, true);

    assert_eq!(summary.planned, 2, "two rejected rows expected");
    assert_eq!(summary.archived, 0);
    assert_eq!(summary.already_archived, 0);
    assert_eq!(summary.errors, 0);

    // Files still at their source paths.
    assert!(fixture.img1_src.exists());
    assert!(fixture.img2_src.exists());
    assert!(fixture.img3_src.exists());

    // No archive table rows were inserted.
    let conn = open_conn(&fixture.db_path);
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM psf_guard_archive", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn live_run_moves_primary_plus_matching_sidecars_only() {
    let fixture = build_fixture();
    let summary = run_archive(&fixture, false);

    assert_eq!(summary.archived, 2);
    assert_eq!(summary.errors, 0);

    // Primary should have moved to <image_dir>/M31/REJECT/2026-04-16/LIGHT/.
    // (Date string in get_possible_paths comes from acquireddate; but the
    // directory_tree fallback works regardless. We just check the new
    // location matches the depth-1 rule against image_dir.)
    let archive_dir = fixture
        .image_dir
        .join("M31")
        .join("REJECT")
        .join("2026-04-16")
        .join("LIGHT");
    assert!(
        archive_dir.join("img_0028.fits").exists(),
        "primary 28 should have moved"
    );
    assert!(
        archive_dir.join("img_0028.txt").exists(),
        "matching .txt sidecar should have moved"
    );
    assert!(
        archive_dir.join("img_0028.json").exists(),
        "matching .json sidecar should have moved"
    );
    assert!(
        !archive_dir.join("img_0028.log").exists(),
        "non-matching extension should NOT have moved"
    );

    // The .log file stays where the primary was.
    let orig_dir = fixture.img1_src.parent().unwrap();
    assert!(orig_dir.join("img_0028.log").exists());
    // The accepted image stays put.
    assert!(fixture.img3_src.exists());

    // Archive table records both moves keyed on guid.
    let conn = open_conn(&fixture.db_path);
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM psf_guard_archive", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 2);

    let (orig, arch, segment, depth, sidecar_json): (String, String, String, i64, String) = conn
        .query_row(
            "SELECT original_path, archive_path, segment_name, archive_depth, sidecar_files
             FROM psf_guard_archive WHERE acquired_image_guid = 'guid-img-28'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert!(orig.contains("img_0028.fits"));
    assert!(arch.ends_with(
        std::path::PathBuf::from("REJECT")
            .join("2026-04-16")
            .join("LIGHT")
            .join("img_0028.fits")
            .to_string_lossy()
            .as_ref()
    ));
    assert_eq!(segment, "REJECT");
    assert_eq!(depth, 1);
    let sidecars: Vec<String> = serde_json::from_str(&sidecar_json).unwrap();
    let mut sidecars_sorted = sidecars.clone();
    sidecars_sorted.sort();
    assert_eq!(sidecars_sorted, vec!["img_0028.json", "img_0028.txt"]);

    // Manifest lives at the REJECT root (<image_dir>/M31/REJECT), not in the
    // leaf archive directory — one manifest per archive tree.
    let manifest = fixture
        .image_dir
        .join("M31")
        .join("REJECT")
        .join(".psf-guard-manifest.json");
    assert!(manifest.exists(), "manifest should live at the REJECT root");
    assert!(
        !archive_dir.join(".psf-guard-manifest.json").exists(),
        "no manifest should be written in the leaf archive dir"
    );
    let body: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
    let moves = body["moves"].as_array().unwrap();
    assert_eq!(moves.len(), 2, "manifest should have both moves");
}

#[test]
fn re_run_is_idempotent_and_reports_already_archived() {
    let fixture = build_fixture();
    let _first = run_archive(&fixture, false);
    let second = run_archive(&fixture, false);

    assert_eq!(second.archived, 0, "second run should archive nothing");
    assert_eq!(
        second.already_archived, 2,
        "both prior moves should be counted as already_archived"
    );
    assert_eq!(second.errors, 0);
}

#[test]
fn legacy_db_without_guid_column_is_refused() {
    // Same layout as build_fixture, but drop the `guid` column on
    // acquiredimage. The schema guard should refuse the run with a
    // clear message.
    let tmp = tempdir().unwrap();
    let db_path = tmp.path().join("legacy.sqlite");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE acquiredimage (
            Id INTEGER PRIMARY KEY,
            projectId INTEGER NOT NULL,
            targetId INTEGER NOT NULL,
            gradingStatus INTEGER NOT NULL DEFAULT 0,
            metadata TEXT NOT NULL DEFAULT '{}'
        );",
    )
    .unwrap();

    let err = require_target_scheduler_guid(&conn).unwrap_err();
    let msg = format!("{err}");
    assert!(msg.contains("guid"), "msg should mention guid: {msg}");
    assert!(
        msg.contains("filter-rejected"),
        "msg should point at the legacy command: {msg}"
    );
}

fn archive_count(fixture: &Fixture) -> i64 {
    let conn = open_conn(&fixture.db_path);
    conn.query_row("SELECT COUNT(*) FROM psf_guard_archive", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn restore_default_only_moves_un_rejected() {
    let fixture = build_fixture();
    run_archive(&fixture, false);
    assert_eq!(archive_count(&fixture), 2);

    // Un-reject img1 (id=1) to Accepted; leave img2 (id=2) Rejected.
    set_grade(&fixture, 1, 1);

    let summary = run_restore(&fixture, RestoreRejectsOptions::default());
    assert_eq!(summary.planned, 1);
    assert_eq!(summary.restored, 1);
    assert_eq!(summary.skipped_still_rejected, 1);
    assert_eq!(summary.errors, 0);

    // img1 primary + sidecars are back at their original paths.
    assert!(fixture.img1_src.exists(), "primary 28 restored");
    let orig_dir = fixture.img1_src.parent().unwrap();
    assert!(orig_dir.join("img_0028.txt").exists());
    assert!(orig_dir.join("img_0028.json").exists());

    // img2 is still archived (still Rejected); its row remains.
    assert_eq!(archive_count(&fixture), 1);
    assert!(!fixture.img2_src.exists(), "img2 still archived on disk");
}

#[test]
fn restore_all_moves_everything_and_prunes() {
    let fixture = build_fixture();
    run_archive(&fixture, false);

    // Both still Rejected; --all overrides the grade filter.
    let summary = run_restore(
        &fixture,
        RestoreRejectsOptions {
            restore_all: true,
            ..Default::default()
        },
    );
    assert_eq!(summary.planned, 2);
    assert_eq!(summary.restored, 2);
    assert_eq!(summary.skipped_still_rejected, 0);
    assert_eq!(archive_count(&fixture), 0);

    assert!(fixture.img1_src.exists());
    assert!(fixture.img2_src.exists());

    // The emptied leaf archive dirs are pruned; the REJECT root survives
    // because it still holds the manifest.
    let reject_root = fixture.image_dir.join("M31").join("REJECT");
    assert!(
        reject_root.join(".psf-guard-manifest.json").exists(),
        "manifest kept at REJECT root"
    );
    assert!(
        !reject_root.join("2026-04-16").exists(),
        "emptied date dir should be pruned"
    );
}

#[test]
fn restore_never_overwrites_uses_suffix() {
    let fixture = build_fixture();
    run_archive(&fixture, false);
    set_grade(&fixture, 1, 1); // un-reject img1

    // A *different* file now occupies img1's original path.
    let orig = &fixture.img1_src;
    fs::write(orig, b"a different newer capture").unwrap();

    let summary = run_restore(&fixture, RestoreRejectsOptions::default());
    assert_eq!(summary.restored, 1);
    assert_eq!(summary.restored_with_suffix, 1);
    assert_eq!(summary.errors, 0);

    // The occupant is untouched.
    assert_eq!(
        fs::read_to_string(orig).unwrap(),
        "a different newer capture"
    );
    // The archived primary landed beside it with a .restored suffix.
    let restored = orig.parent().unwrap().join("img_0028.restored.fits");
    assert!(restored.exists(), "restored beside the occupant");
    assert_eq!(fs::read_to_string(&restored).unwrap(), "primary 28");
}

#[test]
fn restore_dry_run_changes_nothing() {
    let fixture = build_fixture();
    run_archive(&fixture, false);
    set_grade(&fixture, 1, 1);
    set_grade(&fixture, 2, 1);

    let summary = run_restore(
        &fixture,
        RestoreRejectsOptions {
            dry_run: true,
            ..Default::default()
        },
    );
    assert_eq!(summary.planned, 2);
    assert_eq!(summary.restored, 2); // counted as planned-and-would-restore
    assert_eq!(archive_count(&fixture), 2, "rows untouched in dry-run");
    assert!(!fixture.img1_src.exists(), "files not moved in dry-run");
}

#[test]
fn restore_targeted_by_guid_ignores_grade() {
    let fixture = build_fixture();
    run_archive(&fixture, false);
    // Both still Rejected. Target img2's guid explicitly.
    let summary = run_restore(
        &fixture,
        RestoreRejectsOptions {
            guid_filter: Some("guid-img-29".into()),
            ..Default::default()
        },
    );
    assert_eq!(summary.planned, 1);
    assert_eq!(summary.restored, 1);
    assert_eq!(summary.skipped_still_rejected, 0);
    assert!(fixture.img2_src.exists(), "targeted img2 restored");
    assert!(!fixture.img1_src.exists(), "img1 left archived");
    assert_eq!(archive_count(&fixture), 1);
}

// ── Paired calibrated / registered copies ───────────────────────────────────

use psf_guard_frames::frame_derivatives::{
    derivatives_for_light, ensure_schema as ensure_derivative_schema, record_pairing,
    DerivativeRecord,
};
use psf_studio_core::image_io::{FrameKind, KindEvidence, ProcessingSteps, Producer};

/// Record a copy of guid-img-28 at `path`, as pairing would.
fn pair_copy(fixture: &Fixture, uuid: &str, path: &std::path::Path, primary: bool) {
    let conn = open_conn(&fixture.db_path);
    ensure_derivative_schema(&conn).unwrap();
    let registered = path.to_string_lossy().contains("_r.");
    record_pairing(
        &conn,
        &DerivativeRecord {
            derivative_uuid: uuid.into(),
            acquired_image_guid: "guid-img-28".into(),
            kind: if registered {
                FrameKind::Registered
            } else {
                FrameKind::Calibrated
            },
            steps: if registered {
                ProcessingSteps::CALIBRATED.with(ProcessingSteps::REGISTERED)
            } else {
                ProcessingSteps::CALIBRATED
            },
            primary_source: primary,
            file_name: path.file_name().unwrap().to_string_lossy().into_owned(),
            source_tail: psf_guard_frames::frame_derivatives::source_tail(path),
            size: fs::metadata(path).ok().map(|meta| meta.len() as i64),
            mtime: None,
            width: None,
            height: None,
            producer: Producer::Pixinsight,
            evidence: KindEvidence::Header,
            created_at: 1,
            updated_at: 1,
        },
    )
    .unwrap();
}

/// WBPP output for img_0028 under `images/_Process/M31/{calibrated,registered}`.
fn wbpp_copies(fixture: &Fixture) -> (PathBuf, PathBuf) {
    let process = fixture.image_dir.join("_Process").join("M31");
    let calibrated = process.join("calibrated").join("img_0028_c.xisf");
    let registered = process.join("registered").join("img_0028_c_r.xisf");
    for path in [&calibrated, &registered] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"copy pixels").unwrap();
    }
    pair_copy(fixture, "copy-c", &calibrated, false);
    pair_copy(fixture, "copy-cr", &registered, false);
    (calibrated, registered)
}

fn tail_of(fixture: &Fixture, uuid: &str) -> Option<String> {
    let conn = open_conn(&fixture.db_path);
    derivatives_for_light(&conn, "guid-img-28")
        .unwrap()
        .into_iter()
        .find(|record| record.derivative_uuid == uuid)
        .and_then(|record| record.source_tail)
}

#[test]
fn copies_move_into_the_archive_of_their_own_folders_and_back() {
    let fixture = build_fixture();
    let (calibrated, registered) = wbpp_copies(&fixture);
    let archived_calibrated = fixture
        .image_dir
        .join("_Process/REJECT/M31/calibrated/img_0028_c.xisf");
    let archived_registered = fixture
        .image_dir
        .join("_Process/REJECT/M31/registered/img_0028_c_r.xisf");

    // A dry run lists the copies and moves nothing.
    let plan = run_archive(&fixture, true);
    assert_eq!(plan.copies_moved, 2);
    assert!(calibrated.exists() && registered.exists());
    assert!(!archived_calibrated.exists());

    let moved = run_archive(&fixture, false);
    assert_eq!(moved.archived, 2);
    assert_eq!((moved.copies_moved, moved.copies_left), (2, 0));
    assert!(!calibrated.exists() && !registered.exists());
    assert!(archived_calibrated.exists() && archived_registered.exists());
    assert_eq!(
        tail_of(&fixture, "copy-c").as_deref(),
        Some("M31/calibrated"),
        "the record follows its file"
    );
    let conn = open_conn(&fixture.db_path);
    let record = psf_guard_frames::commands::reject_archive::get_archive_record_by_guid(
        &conn,
        "guid-img-28",
    )
    .unwrap()
    .unwrap();
    assert_eq!(record.copy_files.len(), 2);
    drop(conn);

    set_grade(&fixture, 1, 1);
    let restored = run_restore(&fixture, RestoreRejectsOptions::default());
    assert_eq!(restored.restored, 1);
    assert_eq!(restored.copies_restored, 2);
    assert!(calibrated.exists() && registered.exists());
    assert!(!archived_calibrated.exists());
    assert!(
        !fixture.image_dir.join("_Process/REJECT").exists(),
        "the emptied copy archive is pruned"
    );
    assert_eq!(
        tail_of(&fixture, "copy-c").as_deref(),
        Some("M31/calibrated")
    );
    let tail = tail_of(&fixture, "copy-cr").unwrap();
    assert_eq!(tail, "M31/registered");
}

#[test]
fn a_missing_copy_is_reported_and_the_light_still_moves() {
    let fixture = build_fixture();
    let (calibrated, _) = wbpp_copies(&fixture);
    fs::remove_file(&calibrated).unwrap();

    let moved = run_archive(&fixture, false);
    assert_eq!(moved.archived, 2);
    assert_eq!((moved.copies_moved, moved.copies_left), (1, 1));
    assert!(!fixture.img1_src.exists(), "the light moved anyway");
}

#[test]
fn a_primary_copy_moves_once_as_the_light() {
    let fixture = build_fixture();
    // The light's own file is its calibrated copy.
    pair_copy(&fixture, "copy-primary", &fixture.img1_src, true);

    let moved = run_archive(&fixture, false);
    assert_eq!(moved.archived, 2);
    assert_eq!((moved.copies_moved, moved.copies_left), (0, 0));
    assert_eq!(moved.errors, 0);
}
