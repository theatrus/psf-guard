//! Tests of importing frames, validity marks, forgetting frames and copying a library.

use super::*;
use crate::calibration::tests::*;
use crate::calibration::*;
use crate::test_support::write_test_fits;

#[test]
fn the_upgrade_is_what_lets_a_stack_read_the_library() {
    // The reported failure: `no such column: rotation`, raised from
    // inside a stack build against a catalog an older build wrote.
    let conn = version_one_catalog();
    let light = frame("/lights/one.fits", "LIGHT");
    assert!(
        select_for_light(&conn, &light).is_ok(),
        "an un-upgraded catalog must report no calibration, not fail"
    );
    assert!(select_for_light(&conn, &light).unwrap().bias.is_empty());

    migrate_existing(&conn).unwrap();
    assert!(select_for_light(&conn, &light).is_ok());
    assert!(query_kind(&conn, CalibrationKind::Flat).is_ok());
}

#[test]
fn a_catalog_that_has_the_columns_reads_even_with_a_stale_version() {
    // The state real catalogs are in: an earlier build added the column
    // from its write path and never recorded a version. Gating reads on
    // the version row would report no calibration for a catalog that is
    // perfectly readable, including where it cannot be upgraded at all.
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
        "the columns are all there"
    );
    let light = frame("/lights/one.fits", "LIGHT");
    assert!(select_for_light(&conn, &light).is_ok());
    assert!(query_kind(&conn, CalibrationKind::Flat).is_ok());
}

#[test]
fn a_version_row_cannot_hide_a_missing_required_column() {
    let conn = version_one_catalog();
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = ?1 WHERE singleton = 1",
        [CALIBRATION_SCHEMA_VERSION + 1],
    )
    .unwrap();

    assert!(!schema_supports_current_reads(&conn));
    let light = frame("/lights/one.fits", "LIGHT");
    let selection = select_for_light(&conn, &light).unwrap();
    assert!(selection.bias.is_empty());
    assert!(query_kind(&conn, CalibrationKind::Flat).unwrap().is_empty());
}

#[test]
fn empty_summary_does_not_create_tables() {
    let conn = Connection::open_in_memory().unwrap();
    let summary = library_summary(&conn).unwrap();
    assert_eq!(summary.frame_count, 0);
    assert!(!schema_exists(&conn));
}

#[test]
fn a_named_readout_mode_separates_the_modes_of_one_camera() {
    // N.I.N.A. writes READOUTM as a name, so the integer is unknown on
    // both sides and Seiza alone calls every mode of the camera the same.
    // The name round-trips through import and decides the match.
    let temp = tempfile::tempdir().unwrap();
    let mut darks = Vec::new();
    for (file, name) in [
        ("extend.fits", Some("Extend Fullwell 2CMS")),
        ("highgain.fits", Some("High Gain Mode")),
        ("unnamed.fits", None),
    ] {
        let path = temp.path().join(file);
        std::fs::write(&path, b"dark").unwrap();
        let mut dark = frame(path.to_str().unwrap(), "DARK");
        dark.readout_mode_name = name.map(str::to_string);
        darks.push(dark);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &darks, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let names = |light: &FrameMeta| {
        let mut names: Vec<Option<String>> = select_for_light(&conn, light)
            .unwrap()
            .dark
            .into_iter()
            .map(|dark| dark.readout_mode_name)
            .collect();
        names.sort();
        names
    };

    // A light that names its mode refuses a dark naming another. A dark
    // that recorded no name is tolerated: the name is a label the capture
    // software chose, and a library from SharpCap or an older N.I.N.A.
    // would otherwise lose every frame the day the lights started naming
    // one.
    let mut light = frame("/light.fits", "LIGHT");
    light.readout_mode_name = Some("extend fullwell 2cms".into());
    assert_eq!(
        names(&light),
        vec![None, Some("Extend Fullwell 2CMS".into())]
    );

    // A light that names no mode cannot rule any dark out.
    light.readout_mode_name = None;
    assert_eq!(names(&light).len(), 3);

    // The listing shows the name so the operator can see why.
    let details = library_details(&conn).unwrap();
    assert!(details
        .frames
        .iter()
        .any(|frame| frame.readout_mode_name.as_deref() == Some("High Gain Mode")));
}

#[test]
fn a_moved_calibration_file_keeps_its_row() {
    // The filer moves a frame from the drop zone to the calibration tree
    // overnight. Importing the new location must not create a twin: the
    // row keeps its uuid and learns the new path.
    let temp = tempfile::tempdir().unwrap();
    let incoming = temp.path().join("_Incoming").join("BIAS");
    let filed = temp.path().join("_Calibration").join("BIAS");
    std::fs::create_dir_all(&incoming).unwrap();
    std::fs::create_dir_all(&filed).unwrap();
    let name = "2026-08-25_21-15-28_R_-3.50_0.00s_0024.fits";
    write_test_fits(&incoming.join(name), "BIAS", 100);

    let mut conn = Connection::open_in_memory().unwrap();
    // As its DATE-OBS would date it: a missing file is only followed
    // for a dated frame (see `calibration::twins`).
    let captured_at = Some(1_756_156_528);
    let mut first = crate::frame_headers::read_frame_meta(&incoming.join(name));
    first.timestamp = captured_at;
    {
        let tx = conn.transaction().unwrap();
        let outcome = import_calibration_frames(&tx, &[first], Some("profile")).unwrap();
        assert_eq!(outcome.imported, 1);
        tx.commit().unwrap();
    }
    let uuid_before: String = conn
        .query_row(
            "SELECT frame_uuid FROM psf_guard_calibration_frame",
            [],
            |r| r.get(0),
        )
        .unwrap();

    std::fs::rename(incoming.join(name), filed.join(name)).unwrap();
    let mut moved = crate::frame_headers::read_frame_meta(&filed.join(name));
    moved.timestamp = captured_at;
    {
        let tx = conn.transaction().unwrap();
        let outcome = import_calibration_frames(&tx, &[moved], Some("profile")).unwrap();
        assert_eq!((outcome.imported, outcome.updated), (0, 1), "{outcome:?}");
        tx.commit().unwrap();
    }
    let (count, uuid_after, path_after): (i64, String, String) = conn
        .query_row(
            "SELECT count(*), max(frame_uuid), max(source_path) FROM psf_guard_calibration_frame",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(count, 1, "one frame, one row");
    assert_eq!(uuid_after, uuid_before, "the row kept its identity");
    assert!(
        path_after.contains("_Calibration"),
        "and learned the new path: {path_after}"
    );

    // A different frame that merely reuses the name, while the first
    // file is still present, is its own row.
    let elsewhere = temp.path().join("_Other").join("BIAS");
    std::fs::create_dir_all(&elsewhere).unwrap();
    write_test_fits(&elsewhere.join(name), "BIAS", 101);
    let other = crate::frame_headers::read_frame_meta(&elsewhere.join(name));
    {
        let tx = conn.transaction().unwrap();
        let outcome = import_calibration_frames(&tx, &[other], Some("profile")).unwrap();
        assert_eq!(outcome.imported, 1, "{outcome:?}");
        tx.commit().unwrap();
    }
}

#[test]
fn a_rig_lists_every_profile_its_frames_came_from() {
    let temp = tempfile::tempdir().unwrap();
    let mut conn = Connection::open_in_memory().unwrap();
    for (index, profile) in ["night", "remote"].into_iter().enumerate() {
        let path = temp.path().join(format!("dark-{index}.fits"));
        std::fs::write(&path, format!("dark {index}")).unwrap();
        let mut dark = frame(path.to_str().unwrap(), "DARK");
        dark.timestamp = Some(1_000 + index as i64);
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &[dark], Some(profile)).unwrap();
        tx.commit().unwrap();
    }
    let summary = library_summary(&conn).unwrap();
    assert_eq!(summary.rigs.len(), 1, "one camera and scope is one rig");
    assert_eq!(summary.rigs[0].profile_id.as_deref(), Some("night"));
    assert_eq!(summary.rigs[0].profile_ids, vec!["night", "remote"]);
}

#[test]
fn imports_matches_and_deduplicates_calibration_frames() {
    let temp = tempfile::tempdir().unwrap();
    let dark_path = temp.path().join("dark.fits");
    std::fs::write(&dark_path, b"dark").unwrap();
    let mut dark = frame(dark_path.to_str().unwrap(), "DARK");
    dark.timestamp = Some(1_000);

    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        let first = import_calibration_frames(&tx, &[dark.clone()], Some("profile")).unwrap();
        assert_eq!(first.imported, 1);
        tx.commit().unwrap();
    }
    {
        let tx = conn.transaction().unwrap();
        let second = import_calibration_frames(&tx, &[dark], Some("profile")).unwrap();
        assert_eq!(second.skipped_existing, 1);
        tx.commit().unwrap();
    }

    let mut light = frame("/light.fits", "LIGHT");
    light.timestamp = Some(1_100);
    let selection = select_for_light(&conn, &light).unwrap();
    assert_eq!(selection.dark.len(), 1);
    assert!(selection.bias.is_empty());
    assert_eq!(library_summary(&conn).unwrap().frame_count, 1);
    let details = library_details(&conn).unwrap();
    assert_eq!(details.frames.len(), 1);
    assert_eq!(details.frames[0].kind, CalibrationKind::Dark);
}

#[test]
fn a_validity_boundary_is_never_crossed() {
    // A dark shot after a sensor cleaning must never serve a light from
    // before it once marked forward, and the reverse for backward. Both
    // directions return when the mark is cleared.
    let temp = tempfile::tempdir().unwrap();
    let dark_path = temp.path().join("dark.fits");
    std::fs::write(&dark_path, b"dark").unwrap();
    let mut dark = frame(dark_path.to_str().unwrap(), "DARK");
    dark.timestamp = Some(1_000);

    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &[dark], Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let uuid: String = conn
        .query_row(
            "SELECT frame_uuid FROM psf_guard_calibration_frame",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let mut older_light = frame("/light.fits", "LIGHT");
    older_light.timestamp = Some(900);
    let mut newer_light = frame("/light.fits", "LIGHT");
    newer_light.timestamp = Some(1_100);

    let selects = |conn: &Connection, light: &FrameMeta| {
        select_for_light(conn, light).unwrap().dark.len() == 1
    };
    assert!(selects(&conn, &older_light));
    assert!(selects(&conn, &newer_light));

    assert_eq!(
        set_frames_validity(
            &conn,
            std::slice::from_ref(&uuid),
            Some(ValidDirection::Forward)
        )
        .unwrap(),
        1
    );
    assert!(!selects(&conn, &older_light), "forward excludes the past");
    assert!(selects(&conn, &newer_light));

    set_frames_validity(
        &conn,
        std::slice::from_ref(&uuid),
        Some(ValidDirection::Backward),
    )
    .unwrap();
    assert!(selects(&conn, &older_light));
    assert!(
        !selects(&conn, &newer_light),
        "backward excludes the future"
    );

    // A light captured exactly at the boundary is admitted either way.
    let mut boundary_light = frame("/light.fits", "LIGHT");
    boundary_light.timestamp = Some(1_000);
    assert!(selects(&conn, &boundary_light));

    set_frames_validity(&conn, std::slice::from_ref(&uuid), None).unwrap();
    assert!(selects(&conn, &older_light));
    assert!(selects(&conn, &newer_light));

    // The listing carries the mark for the UI.
    set_frames_validity(&conn, &[uuid], Some(ValidDirection::Forward)).unwrap();
    let details = library_details(&conn).unwrap();
    assert_eq!(
        details.frames[0].valid_direction,
        Some(ValidDirection::Forward)
    );
}

#[test]
fn darks_that_caught_stray_light_leave_masters_and_exports() {
    // Grading replaced the dark-level pass; its own tests cover the
    // grades (see `quality::tests`). This keeps the stray-light rule in
    // sight: three steady darks and one shot as dawn reached the
    // sensor. The frames carry noise, since Seiza judges a level only
    // against a frame whose pixels have a measurable spread.
    let temp = tempfile::tempdir().unwrap();
    let mut meta = Vec::new();
    for (index, value) in [503.0, 503.0, 503.0, 900.0].into_iter().enumerate() {
        let path = temp.path().join(format!("dark-{index}.fits"));
        quality::tests::write_frame(&path, "DARK", (64, 64), "2026-09-10T10:00:00", |x, y| {
            value + 5.0 * quality::tests::noise(x, y, index as u64)
        });
        meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    let bias_path = temp.path().join("bias.fits");
    quality::tests::write_frame(
        &bias_path,
        "BIAS",
        (64, 64),
        "2026-09-10T10:00:00",
        |x, y| 500.0 + 5.0 * quality::tests::noise(x, y, 9),
    );
    meta.push(crate::frame_headers::read_frame_meta(&bias_path));
    let light_path = temp.path().join("light.fits");
    quality::tests::write_frame(
        &light_path,
        "LIGHT",
        (64, 64),
        "2026-09-11T03:00:00",
        |_, _| 1_100.0,
    );
    let light = crate::frame_headers::read_frame_meta(&light_path);
    // Catalog paths are canonical (macOS resolves /var to /private/var,
    // Windows adds a verbatim prefix), so frames are told apart by name.
    let is_leak = |path: &Path| path.file_name() == Some(std::ffi::OsStr::new("dark-3.fits"));

    let mut conn = Connection::open(temp.path().join("catalog.sqlite")).unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }

    let before = select_for_light(&conn, &light).unwrap();
    assert_eq!(before.dark.len(), 4, "unmeasured darks all match");

    let (measured, graded) = measure_and_grade(&conn).unwrap();
    assert_eq!(measured.pending, 5, "every raw frame is measured");
    assert_eq!(graded.poor, 1);
    assert_eq!(
        measure_and_grade(&conn).unwrap().0.pending,
        0,
        "a measured frame is not read again"
    );

    let details = library_details(&conn).unwrap();
    let leaked = details
        .frames
        .iter()
        .find(|frame| is_leak(Path::new(&frame.source_path)))
        .unwrap();
    assert!(leaked
        .dark_level
        .is_some_and(|level| (level - 900.0).abs() < 2.0));
    // Five counts of noise, which the noiseless fixture this test had
    // before grading could not show.
    assert!(leaked
        .dark_level_sigma
        .is_some_and(|sigma| (3.0..7.0).contains(&sigma)));
    assert!(
        leaked
            .stray_light
            .as_deref()
            .is_some_and(|reason| reason.starts_with("stray light")),
        "{:?}",
        leaked.stray_light
    );
    assert!(details
        .frames
        .iter()
        .filter(|frame| !is_leak(Path::new(&frame.source_path)))
        .all(|frame| frame.stray_light.is_none()));
    // The finding names the level it was measured against: the quietest
    // dark's, about 503 counts, not the leaking dark's own night.
    let findings: String = conn
        .query_row(
            "SELECT q.findings_json FROM psf_guard_calibration_frame_quality q
                 JOIN psf_guard_calibration_frame f ON f.frame_uuid = q.frame_uuid
                 WHERE f.source_path LIKE '%dark-3.fits'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let findings: Vec<serde_json::Value> = serde_json::from_str(&findings).unwrap();
    assert!(
        findings.iter().any(|finding| finding["reference"]
            .as_f64()
            .is_some_and(|reference| (reference - 503.0).abs() < 2.0)),
        "{findings:?}"
    );

    let selected = select_for_light(&conn, &light).unwrap();
    assert_eq!(selected.dark.len(), 3);
    assert_eq!(selected.bias.len(), 1);
    assert_eq!(selected.kept_out.len(), 1);
    assert!(is_leak(&selected.kept_out[0].source_path));

    let export = export_destinations(
        &conn,
        &light,
        "Target",
        None,
        crate::hosted::ExportLayout::Wbpp,
        &Nights::fixed(12 * 3600),
        false,
    )
    .unwrap();
    assert_eq!(export.kept_out.len(), 1);
    assert!(is_leak(&export.kept_out[0]));
    assert!(
        export
            .items
            .iter()
            .all(|(_, frame, _)| !is_leak(&frame.source_path)),
        "a WBPP export leaves the leaking dark behind"
    );
    assert_eq!(
        export
            .items
            .iter()
            .filter(|(kind, _, _)| *kind == CalibrationKind::Dark)
            .count(),
        3
    );

    // With its quiet peers forgotten, a lone dark has nothing to be
    // judged against and is admitted again.
    let quiet: Vec<String> = conn
        .prepare(
            "SELECT frame_uuid FROM psf_guard_calibration_frame
                 WHERE kind = 'dark' AND stray_light IS NULL",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    forget_frames(&mut conn, &quiet).unwrap();
    assert_eq!(grade_library(&conn).unwrap().poor, 0);
    assert_eq!(select_for_light(&conn, &light).unwrap().dark.len(), 1);
}

#[test]
fn forgetting_a_whole_night_removes_every_named_frame_at_once() {
    let temp = tempfile::tempdir().unwrap();
    let mut meta = Vec::new();
    for index in 0..3 {
        let path = temp.path().join(format!("dark-{index}.fits"));
        std::fs::write(&path, format!("dark {index}")).unwrap();
        let mut dark = frame(path.to_str().unwrap(), "DARK");
        dark.timestamp = Some(1_000 + index);
        meta.push(dark);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let uuids: Vec<String> = conn
        .prepare("SELECT frame_uuid FROM psf_guard_calibration_frame")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(uuids.len(), 3);

    // Unknown ids remove nothing rather than failing the batch.
    let outcome = forget_frames(
        &mut conn,
        &["missing".to_string(), uuids[0].clone(), uuids[1].clone()],
    )
    .unwrap();
    assert_eq!(outcome.frames_removed, 2);
    assert_eq!(library_summary(&conn).unwrap().frame_count, 1);

    assert_eq!(
        forget_frames(&mut conn, &[]).unwrap().frames_removed,
        0,
        "an empty batch is a no-op"
    );
}

#[test]
fn a_reimport_does_not_clear_a_validity_mark() {
    // Re-scanning a folder updates a row's header-derived columns; the
    // user's mark is not header-derived and must survive.
    let temp = tempfile::tempdir().unwrap();
    let dark_path = temp.path().join("dark.fits");
    std::fs::write(&dark_path, b"dark").unwrap();
    let mut dark = frame(dark_path.to_str().unwrap(), "DARK");
    dark.timestamp = Some(1_000);

    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &[dark.clone()], Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let uuid: String = conn
        .query_row(
            "SELECT frame_uuid FROM psf_guard_calibration_frame",
            [],
            |row| row.get(0),
        )
        .unwrap();
    set_frames_validity(&conn, &[uuid], Some(ValidDirection::Backward)).unwrap();

    // A changed file takes the upsert's update path.
    std::fs::write(&dark_path, b"dark v2 with more bytes").unwrap();
    dark.timestamp = Some(1_001);
    {
        let tx = conn.transaction().unwrap();
        let outcome = import_calibration_frames(&tx, &[dark], Some("profile")).unwrap();
        assert_eq!(outcome.updated, 1);
        tx.commit().unwrap();
    }
    let details = library_details(&conn).unwrap();
    assert_eq!(
        details.frames[0].valid_direction,
        Some(ValidDirection::Backward)
    );
}

#[test]
fn marking_validity_needs_an_upgraded_catalog() {
    let conn = version_one_catalog();
    let error = set_frames_validity(&conn, &["x".to_string()], None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("has not been upgraded"), "{error}");

    migrate_existing(&conn).unwrap();
    // Upgraded, an unknown frame is simply zero rows changed.
    assert_eq!(
        set_frames_validity(&conn, &["x".to_string()], None).unwrap(),
        0
    );
}

#[test]
fn sync_copies_owned_metadata_but_not_cached_masters() {
    let temp = tempfile::tempdir().unwrap();
    let bias_path = temp.path().join("bias.fits");
    std::fs::write(&bias_path, b"bias").unwrap();
    let bias = frame(bias_path.to_str().unwrap(), "BIAS");

    let mut source = Connection::open_in_memory().unwrap();
    {
        let tx = source.transaction().unwrap();
        import_calibration_frames(&tx, &[bias], Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let mut destination = Connection::open_in_memory().unwrap();
    {
        let tx = destination.transaction().unwrap();
        let outcome = sync_library(&source, &tx).unwrap();
        assert_eq!(outcome.rigs.inserted, 1);
        assert_eq!(outcome.rig_bindings.inserted, 1);
        assert_eq!(outcome.frames.inserted, 1);
        tx.commit().unwrap();
    }
    let summary = library_summary(&destination).unwrap();
    assert_eq!(summary.frame_count, 1);
    assert_eq!(summary.master_count, 0);

    source
        .execute(
            "UPDATE psf_guard_calibration_frame
                 SET source_fingerprint = 'changed'",
            [],
        )
        .unwrap();
    {
        let tx = destination.transaction().unwrap();
        let outcome = sync_library(&source, &tx).unwrap();
        assert_eq!(outcome.rigs.unchanged, 1);
        assert_eq!(outcome.rig_bindings.unchanged, 1);
        assert_eq!(outcome.frames.updated, 1);
        tx.commit().unwrap();
    }
    assert_eq!(
        destination
            .query_row(
                "SELECT source_fingerprint
                     FROM psf_guard_calibration_frame",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        "changed"
    );
}

#[test]
fn builds_and_reuses_a_complete_master_set() {
    // The fingerprints compared below take the server's calibration
    // rules, which other tests change while they hold this lock.
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for (kind, stem, value) in [
        ("BIAS", "bias", 100),
        ("DARK", "dark", 120),
        ("DARKFLAT", "dark-flat", 110),
        ("FLAT", "flat", 1_000),
    ] {
        for index in 0..2 {
            let path = temp.path().join(format!("{stem}-{index}.fits"));
            // Test frames are noiseless, so darks one count apart would
            // read as stray light; only the other kinds vary.
            let step = if kind.starts_with("DARK") { 0 } else { index };
            write_test_fits(&path, kind, value + step);
            calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
        }
    }
    let light_path = temp.path().join("light.fits");
    write_test_fits(&light_path, "LIGHT", 1_100);

    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let cache = temp.path().join("cache");
    let (masters, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(!masters.is_empty());
    assert_eq!(applied.state, "applied");
    assert!(applied
        .bias_master
        .as_ref()
        .is_some_and(|name| name.starts_with("bias-") && name.ends_with(".fits")));
    assert!(applied
        .dark_master
        .as_ref()
        .is_some_and(|name| name.starts_with("dark-") && name.ends_with(".fits")));
    assert!(applied
        .dark_flat_master
        .as_ref()
        .is_some_and(|name| name.starts_with("dark_flat-") && name.ends_with(".fits")));
    assert!(applied
        .flat_master
        .as_ref()
        .is_some_and(|name| name.starts_with("flat-") && name.ends_with(".fits")));
    assert_eq!(library_summary(&conn).unwrap().master_count, 4);
    let dark_bias_dependency: Option<String> = conn
        .query_row(
            "SELECT bias_master_uuid FROM psf_guard_calibration_master
                 WHERE kind = 'dark'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(dark_bias_dependency.is_some());
    let flat_dependencies: (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT bias_master_uuid, dark_master_uuid
                 FROM psf_guard_calibration_master WHERE kind = 'flat'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(flat_dependencies.0.is_some());
    assert!(flat_dependencies.1.is_some());

    let (_, reused) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert_eq!(reused.fingerprint, applied.fingerprint);
    assert_eq!(library_summary(&conn).unwrap().master_count, 4);

    let bias_uuid: String = conn
        .query_row(
            "SELECT frame_uuid FROM psf_guard_calibration_frame
                 WHERE kind = 'bias' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let forgotten = forget_frame(&mut conn, &bias_uuid).unwrap();
    assert_eq!(forgotten.frames_removed, 1);
    assert_eq!(forgotten.masters_removed, 4);
    assert_eq!(library_summary(&conn).unwrap().master_count, 0);
}
