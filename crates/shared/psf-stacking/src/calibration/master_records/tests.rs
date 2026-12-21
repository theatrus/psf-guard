//! Tests of the catalog's record of master files.

use super::*;
use crate::calibration::*;

#[test]
fn moved_master_rows_follow_their_folder_and_others_stay() {
    // Native absolute paths built part by part, as the builder writes
    // them, so the test holds on Windows too.
    let root = std::env::temp_dir().join("psf-guard-master-rows");
    let at = |parts: &[&str]| -> String {
        parts
            .iter()
            .fold(root.clone(), |path, part| path.join(part))
            .to_string_lossy()
            .into_owned()
    };
    let mut conn = Connection::open_in_memory().unwrap();
    ensure_schema(&conn).unwrap();
    for (uuid, path) in [
        (
            "a",
            at(&["old", "db", "calibration-masters", "dark-a.fits"]),
        ),
        (
            "b",
            at(&["elsewhere", "db", "calibration-masters", "dark-b.fits"]),
        ),
        // The same master already recorded at the new place.
        (
            "c",
            at(&["old", "db", "calibration-masters", "dark-c.fits"]),
        ),
        (
            "c-new",
            at(&["new", "db", "calibration-masters", "dark-c.fits"]),
        ),
    ] {
        conn.execute(
            "INSERT INTO psf_guard_calibration_master
                    (master_uuid, rig_uuid, kind, cache_path, source_set_hash, source_count,
                     source_frame_uuids, created_at, seiza_version, cache_version,
                     statistics_json)
                 VALUES (?1, 'rig', 'dark', ?2, 'hash', 1, '[]', 0, 'v', 1, '{}')",
            rusqlite::params![uuid, path],
        )
        .unwrap();
    }

    let rewritten = rewrite_master_paths(
        &mut conn,
        Path::new(&at(&["old", "db"])),
        Path::new(&at(&["new", "db"])),
    )
    .unwrap();

    assert_eq!(rewritten, 2);
    let rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM psf_guard_calibration_master",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, 3);
    let path = |uuid: &str| -> String {
        conn.query_row(
            "SELECT cache_path FROM psf_guard_calibration_master WHERE master_uuid = ?1",
            [uuid],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(
        path("a"),
        at(&["new", "db", "calibration-masters", "dark-a.fits"])
    );
    assert_eq!(
        path("b"),
        at(&["elsewhere", "db", "calibration-masters", "dark-b.fits"])
    );
    assert_eq!(
        rewrite_master_paths(
            &mut Connection::open_in_memory().unwrap(),
            Path::new(&at(&["old"])),
            Path::new(&at(&["new"]))
        )
        .unwrap(),
        0
    );
}
