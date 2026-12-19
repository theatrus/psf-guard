//! Calibration frames in the reject archive: the files of frames kept out
//! by hand move into the image folder's archive and back, and each frame's
//! record follows its file, so a rescan adds nothing.

use psf_guard_core::commands::calibration_archive::{
    ensure_schema, move_kept_out, restore, MoveOptions, RestoreOptions,
};
use psf_guard_core::commands::reject_archive::RejectArchiveConfig;
use rusqlite::Connection;
use std::io::Write as _;
use std::path::Path;

/// A 16x16 dark, enough for the header the import reads.
fn write_dark(path: &Path, minute: u32) {
    let cards = [
        "SIMPLE  =                    T".to_string(),
        "BITPIX  =                   16".to_string(),
        "NAXIS   =                    2".to_string(),
        "NAXIS1  =                   16".to_string(),
        "NAXIS2  =                   16".to_string(),
        "BZERO   =                32768".to_string(),
        "IMAGETYP= 'DARK'".to_string(),
        format!("DATE-OBS= '2026-09-10T10:{minute:02}:00'"),
        "EXPTIME =                300.0".to_string(),
        "GAIN    =                  100".to_string(),
        "OFFSET  =                   20".to_string(),
        "CCD-TEMP=                -10.0".to_string(),
        "INSTRUME= 'Camera'".to_string(),
        "END".to_string(),
    ];
    let mut header = Vec::new();
    for card in cards {
        let mut bytes = card.into_bytes();
        bytes.resize(80, b' ');
        header.extend(bytes);
    }
    header.resize(2880, b' ');
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&vec![0u8; 2880]).unwrap();
}

fn import(connection: &mut Connection, paths: &[std::path::PathBuf]) {
    let metas: Vec<_> = paths
        .iter()
        .map(|path| psf_guard_core::commands::import::headers::read_frame_meta(path))
        .collect();
    let tx = connection.transaction().unwrap();
    psf_stacking::calibration::import_calibration_frames(&tx, &metas, Some("p")).unwrap();
    tx.commit().unwrap();
}

fn recorded_paths(connection: &Connection) -> Vec<(String, String)> {
    let mut statement = connection
        .prepare(
            "SELECT frame_uuid, source_path FROM psf_guard_calibration_frame ORDER BY frame_uuid",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn uuid_of(connection: &Connection, name: &str) -> String {
    recorded_paths(connection)
        .into_iter()
        .find(|(_, path)| path.ends_with(name))
        .unwrap()
        .0
}

#[test]
fn kept_out_calibration_files_move_to_the_archive_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let darks = root.join("DARK");
    std::fs::create_dir_all(&darks).unwrap();
    let paths: Vec<_> = (0..3)
        .map(|index| darks.join(format!("dark-{index}.fits")))
        .collect();
    for (index, path) in paths.iter().enumerate() {
        write_dark(path, index as u32);
    }
    std::fs::write(darks.join("dark-2.json"), "{}").unwrap();
    let database = root.join("catalog.sqlite");
    let mut connection = Connection::open(&database).unwrap();
    psf_stacking::ts_schema::apply_schema(&connection).unwrap();
    import(&mut connection, &paths);
    let kept_out = uuid_of(&connection, "dark-2.fits");
    psf_stacking::calibration::set_overrides(
        &connection,
        std::slice::from_ref(&kept_out),
        Some(psf_stacking::calibration::QualityOverride::Exclude),
    )
    .unwrap();
    let image_dirs = vec![root.display().to_string()];
    let options = |dry_run| MoveOptions {
        config: RejectArchiveConfig::default(),
        dry_run,
        source_db_slug: "rig".into(),
        verbose: false,
    };
    let archived = root.join("DARK").join("REJECT").join("dark-2.fits");

    // A dry run plans the move and changes nothing.
    let planned = move_kept_out(&connection, &image_dirs, &options(true)).unwrap();
    assert_eq!((planned.planned, planned.archived), (1, 0));
    assert!(paths[2].exists() && !archived.exists());

    ensure_schema(&connection).unwrap();
    let moved = move_kept_out(&connection, &image_dirs, &options(false)).unwrap();
    assert_eq!((moved.planned, moved.archived, moved.errors), (1, 1, 0));
    assert!(!paths[2].exists() && archived.exists());
    assert!(
        archived.with_extension("json").exists(),
        "the sidecar moved too"
    );
    assert!(paths[0].exists() && paths[1].exists(), "frames in use stay");
    let after_move = recorded_paths(&connection);
    assert!(after_move
        .iter()
        .any(|(uuid, path)| uuid == &kept_out && path == &archived.to_string_lossy()));

    // A second run finds the frame archived; a rescan of the folders,
    // archive included, adds no frame.
    let again = move_kept_out(&connection, &image_dirs, &options(false)).unwrap();
    assert_eq!((again.planned, again.already_archived), (0, 1));
    import(
        &mut connection,
        &[paths[0].clone(), paths[1].clone(), archived.clone()],
    );
    assert_eq!(recorded_paths(&connection), after_move);

    // Still kept out: a plain restore leaves it; once let back in, it comes
    // back to its folder and the emptied archive folder is removed.
    let waiting = restore(&connection, &RestoreOptions::default()).unwrap();
    assert_eq!((waiting.restored, waiting.skipped_still_kept_out), (0, 1));
    psf_stacking::calibration::set_overrides(&connection, std::slice::from_ref(&kept_out), None)
        .unwrap();
    let restored = restore(&connection, &RestoreOptions::default()).unwrap();
    assert_eq!((restored.restored, restored.errors), (1, 0));
    assert!(paths[2].exists() && darks.join("dark-2.json").exists());
    assert!(!root.join("DARK").join("REJECT").exists());
    assert!(recorded_paths(&connection)
        .iter()
        .any(|(uuid, path)| uuid == &kept_out && path == &paths[2].to_string_lossy()));
}

#[test]
fn an_archive_path_that_is_taken_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let darks = root.join("DARK");
    std::fs::create_dir_all(darks.join("REJECT")).unwrap();
    let path = darks.join("dark-0.fits");
    write_dark(&path, 0);
    std::fs::write(darks.join("REJECT").join("dark-0.fits"), "someone else's").unwrap();
    let mut connection = Connection::open(root.join("catalog.sqlite")).unwrap();
    psf_stacking::ts_schema::apply_schema(&connection).unwrap();
    import(&mut connection, std::slice::from_ref(&path));
    let uuid = uuid_of(&connection, "dark-0.fits");
    psf_stacking::calibration::set_overrides(
        &connection,
        &[uuid],
        Some(psf_stacking::calibration::QualityOverride::Exclude),
    )
    .unwrap();
    ensure_schema(&connection).unwrap();
    let summary = move_kept_out(
        &connection,
        &[root.display().to_string()],
        &MoveOptions {
            config: RejectArchiveConfig::default(),
            dry_run: false,
            source_db_slug: "rig".into(),
            verbose: false,
        },
    )
    .unwrap();
    assert_eq!((summary.archived, summary.occupied), (0, 1));
    assert!(path.exists());
    assert_eq!(
        std::fs::read_to_string(darks.join("REJECT").join("dark-0.fits")).unwrap(),
        "someone else's"
    );
}
