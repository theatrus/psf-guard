use super::*;

/// Where the Medusa Nebula's frames solve, and where an import that took the
/// mount's reported position stored its target (#1219).
const FRAMES: SkyPosition = SkyPosition {
    ra_deg: 112.245,
    dec_deg: 13.331,
};
const MOUNT: SkyPosition = SkyPosition {
    ra_deg: 110.64497,
    dec_deg: 14.08911,
};
/// A 0.226″/px camera's short side of 4,000 px.
const SHORT_SIDE: f64 = 904.0;

fn solve(image_id: psf_stacking::ids::ImageId, ra_deg: f64, dec_deg: f64) -> FrameSolve {
    FrameSolve {
        image_id,
        center: SkyPosition { ra_deg, dec_deg },
        short_side_arcsec: SHORT_SIDE,
    }
}

/// Dithered solves of frames `first..first + count` around a center, a few
/// arcseconds apart.
fn dithered_from(first: i32, center: SkyPosition, count: usize) -> Vec<FrameSolve> {
    (0..count)
        .map(|i| {
            let step = (i as f64 - count as f64 / 2.0) * 4.0 / 3600.0;
            solve(
                psf_stacking::ids::ImageId(first + i as i32),
                center.ra_deg + step,
                center.dec_deg - step / 2.0,
            )
        })
        .collect()
}

/// Dithered solves of frames 1 to `count`.
fn dithered(center: SkyPosition, count: usize) -> Vec<FrameSolve> {
    dithered_from(1, center, count)
}

#[test]
fn the_frames_agree_on_their_center_and_leave_an_outlier_out() {
    let mut solves = dithered(FRAMES, 9);
    solves.push(solve(
        psf_stacking::ids::ImageId(10),
        FRAMES.ra_deg + 1.0,
        FRAMES.dec_deg,
    ));
    let found = agreement(&solves).unwrap();
    assert_eq!(
        found.agreeing,
        (1..=9).map(psf_stacking::ids::ImageId).collect::<Vec<_>>()
    );
    assert!(separation_arcsec(found.center, FRAMES) < 5.0, "{found:?}");
    assert!(found.spread_arcsec < 30.0, "{found:?}");
    assert_eq!(found.short_side_arcsec, SHORT_SIDE);
}

#[test]
fn frames_across_zero_hours_agree_on_one_center() {
    let solves = [
        solve(psf_stacking::ids::ImageId(1), 359.99, 10.0),
        solve(psf_stacking::ids::ImageId(2), 0.01, 10.0),
        solve(psf_stacking::ids::ImageId(3), 0.0, 10.0),
    ];
    let found = agreement(&solves).unwrap();
    assert_eq!(found.agreeing.len(), 3);
    let center = SkyPosition {
        ra_deg: 0.0,
        dec_deg: 10.0,
    };
    assert!(separation_arcsec(found.center, center) < 20.0, "{found:?}");
}

#[test]
fn a_target_stored_where_the_mount_said_is_offered_a_move_to_its_frames() {
    let preview = assess(
        psf_stacking::ids::TargetId(7),
        "Medusa Nebula".into(),
        Some(MOUNT),
        12,
        &dithered(FRAMES, 10),
        // Frame 11 has no solve, so nothing shows it is on target.
        &[1, 2, 3, 4, 11].map(psf_stacking::ids::ImageId),
    );
    assert_eq!(preview.status, RepairStatus::Ready);
    assert_eq!(
        (preview.frames, preview.solved, preview.agreeing),
        (12, 10, 10)
    );
    assert_eq!(preview.off_target_rejects, 4);
    assert_eq!(preview.off_target_kept, 1);
    let moved = preview.move_arcsec.unwrap();
    assert!((moved - 6226.0).abs() < 30.0, "{moved}");
}

#[test]
fn a_target_near_its_frames_is_already_there() {
    let near = SkyPosition {
        ra_deg: FRAMES.ra_deg + 20.0 / 3600.0,
        dec_deg: FRAMES.dec_deg,
    };
    let preview = assess(
        psf_stacking::ids::TargetId(7),
        "M".into(),
        Some(near),
        10,
        &dithered(FRAMES, 10),
        &[],
    );
    assert_eq!(preview.status, RepairStatus::AlreadyThere);
}

#[test]
fn frames_that_point_at_several_places_name_no_center() {
    // Two panels' frames under one target, half and half.
    let mut solves = dithered(FRAMES, 5);
    solves.extend(dithered(
        SkyPosition {
            ra_deg: FRAMES.ra_deg + 0.3,
            dec_deg: FRAMES.dec_deg,
        },
        5,
    ));
    let preview = assess(
        psf_stacking::ids::TargetId(7),
        "M".into(),
        Some(MOUNT),
        10,
        &solves,
        &[],
    );
    assert_eq!(preview.status, RepairStatus::FramesDisagree);
    assert_eq!(preview.solved, 10);

    // Seven of ten at one place is still too few to move the target.
    let mut mostly = dithered(FRAMES, 7);
    mostly.extend(dithered(
        SkyPosition {
            ra_deg: FRAMES.ra_deg + 0.3,
            dec_deg: FRAMES.dec_deg,
        },
        3,
    ));
    let preview = assess(
        psf_stacking::ids::TargetId(7),
        "M".into(),
        Some(MOUNT),
        10,
        &mostly,
        &[],
    );
    assert_eq!(preview.status, RepairStatus::FramesDisagree);
    assert_eq!(preview.agreeing, 7);
}

#[test]
fn a_target_without_solves_cannot_be_measured() {
    let preview = assess(
        psf_stacking::ids::TargetId(7),
        "M".into(),
        Some(MOUNT),
        10,
        &[],
        &[
            psf_stacking::ids::ImageId(1),
            psf_stacking::ids::ImageId(2),
            psf_stacking::ids::ImageId(3),
        ],
    );
    assert_eq!(preview.status, RepairStatus::NoSolves);
    assert_eq!(preview.measured, None);
    assert_eq!(preview.move_arcsec, None);
}

fn catalog() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    psf_stacking::ts_schema::apply_schema(&conn).unwrap();
    conn.execute_batch(&format!(
        "INSERT INTO project (Id, profileId, name, guid) VALUES (1, 'p1', 'Medusa', 'project-guid');
         INSERT INTO target (Id, name, active, ra, dec, epochcode, rotation, roi, projectid, guid)
         VALUES (7, 'Medusa Nebula', 1, {ra}, {dec}, 2, 0, 100, 1, 'target-guid');
         INSERT INTO acquiredimage (Id, projectId, targetId, acquireddate, filtername, gradingStatus, metadata, rejectreason, profileId, guid)
         VALUES
           (1, 1, 7, 0, 'Ha', 2, '{{}}', '[Auto] Astrometry: Off target - score 0.20; offset 430% of field', 'p1', 'g1'),
           (2, 1, 7, 0, 'Ha', 2, '{{}}', '[Auto] Max HFR - 3.46 px over limit 2', 'p1', 'g2'),
           (3, 1, 7, 0, 'Ha', 2, '{{}}', 'Clouds', 'p1', 'g3'),
           (4, 1, 7, 0, 'Ha', 1, '{{}}', NULL, 'p1', 'g4');",
        ra = MOUNT.ra_deg / 15.0,
        dec = MOUNT.dec_deg,
    ))
    .unwrap();
    conn
}

fn ready(conn: &Connection) -> TargetPositionPreview {
    let (name, stored) = stored_target(conn, psf_stacking::ids::TargetId(7))
        .unwrap()
        .unwrap();
    assess(
        psf_stacking::ids::TargetId(7),
        name,
        stored,
        4,
        &dithered(FRAMES, 4),
        &[psf_stacking::ids::ImageId(1)],
    )
}

fn grades(conn: &Connection) -> Vec<(i32, i32, Option<String>)> {
    let mut statement = conn
        .prepare("SELECT Id, gradingStatus, rejectreason FROM acquiredimage ORDER BY Id")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_move_corrects_the_target_and_returns_only_off_target_rejects_to_pending() {
    let conn = catalog();
    let preview = ready(&conn);
    let request = MoveRequest {
        from: preview.stored,
        to: preview.measured.unwrap(),
    };
    let outcome = apply(&conn, preview, &request).unwrap().unwrap();
    let MoveOutcome::Moved {
        preview: after,
        returned_to_pending,
    } = outcome
    else {
        panic!("not moved: {outcome:?}");
    };
    assert_eq!(returned_to_pending, 1);
    assert_eq!(after.off_target_rejects, 0);

    let (_, stored) = stored_target(&conn, psf_stacking::ids::TargetId(7))
        .unwrap()
        .unwrap();
    assert!(
        separation_arcsec(stored.unwrap(), FRAMES) < 5.0,
        "{stored:?}"
    );
    let grades = grades(&conn);
    assert_eq!(grades[0], (1, 0, None), "off target returns to Pending");
    assert_eq!(grades[1].1, 2, "another automatic reject stays");
    assert_eq!(
        grades[2],
        (3, 2, Some("Clouds".into())),
        "a person's reject stays"
    );
    assert_eq!(grades[3].1, 1, "an accepted frame stays");
}

#[test]
fn a_frame_rejected_as_off_target_that_points_elsewhere_keeps_its_reject() {
    let conn = catalog();
    let (name, stored) = stored_target(&conn, psf_stacking::ids::TargetId(7))
        .unwrap()
        .unwrap();
    // Frame 1 really missed: its solve is a degree from the eight frames
    // that agree.
    let mut solves = dithered_from(2, FRAMES, 8);
    solves.push(solve(
        psf_stacking::ids::ImageId(1),
        FRAMES.ra_deg + 1.0,
        FRAMES.dec_deg,
    ));
    let preview = assess(
        psf_stacking::ids::TargetId(7),
        name,
        stored,
        9,
        &solves,
        &[psf_stacking::ids::ImageId(1)],
    );
    assert_eq!(preview.status, RepairStatus::Ready);
    assert_eq!(
        (preview.off_target_rejects, preview.off_target_kept),
        (0, 1)
    );
    let request = MoveRequest {
        from: preview.stored,
        to: preview.measured.unwrap(),
    };
    let outcome = apply(&conn, preview, &request).unwrap().unwrap();
    assert!(
        matches!(
            outcome,
            MoveOutcome::Moved {
                returned_to_pending: 0,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(grades(&conn)[0].1, 2);
}

#[test]
fn a_move_from_an_out_of_date_preview_changes_nothing() {
    let conn = catalog();
    let preview = ready(&conn);
    let request = MoveRequest {
        // The preview showed another stored position: the target was edited
        // since.
        from: Some(FRAMES),
        to: preview.measured.unwrap(),
    };
    let outcome = apply(&conn, preview, &request).unwrap().unwrap();
    assert!(
        matches!(outcome, MoveOutcome::Changed { .. }),
        "{outcome:?}"
    );
    let (_, stored) = stored_target(&conn, psf_stacking::ids::TargetId(7))
        .unwrap()
        .unwrap();
    assert!(separation_arcsec(stored.unwrap(), MOUNT) < 0.01);
    assert_eq!(grades(&conn)[0].1, 2);
}

#[test]
fn a_target_edited_while_its_solves_were_read_is_measured_again() {
    let conn = catalog();
    let preview = ready(&conn);
    let request = MoveRequest {
        from: preview.stored,
        to: preview.measured.unwrap(),
    };
    conn.execute("UPDATE target SET ra = 1.0 WHERE Id = 7", [])
        .unwrap();
    assert_eq!(apply(&conn, preview, &request).unwrap(), None);
    let (_, stored) = stored_target(&conn, psf_stacking::ids::TargetId(7))
        .unwrap()
        .unwrap();
    assert_eq!(stored.unwrap().ra_deg, 15.0);
    assert_eq!(grades(&conn)[0].1, 2);
}

#[test]
fn a_target_already_at_its_frames_is_not_moved() {
    let conn = catalog();
    let (name, _) = stored_target(&conn, psf_stacking::ids::TargetId(7))
        .unwrap()
        .unwrap();
    let preview = assess(
        psf_stacking::ids::TargetId(7),
        name,
        Some(FRAMES),
        4,
        &dithered(FRAMES, 4),
        &[psf_stacking::ids::ImageId(1)],
    );
    let request = MoveRequest {
        from: preview.stored,
        to: preview.measured.unwrap(),
    };
    let outcome = apply(&conn, preview, &request).unwrap().unwrap();
    assert!(
        matches!(outcome, MoveOutcome::Changed { .. }),
        "{outcome:?}"
    );
}

/// Persist a hinted pixel solve of `file` centered at `center`.
fn persist_solve(
    cache: &Path,
    image_id: psf_stacking::ids::ImageId,
    file: &Path,
    center: SkyPosition,
) {
    use psf_guard_quality::astrometry::*;
    let analysis = AstrometryAnalysis {
        camera: None,
        image_id,
        status: AstrometryAnalysisStatus::Solved,
        mode: Some(AstrometrySolveMode::Hinted),
        hint_source: None,
        expected_source: None,
        solution: Some(AstrometrySolutionResponse {
            center_ra_deg: center.ra_deg,
            center_dec_deg: center.dec_deg,
            pixel_scale_arcsec_per_pixel: 0.226,
            matched_stars: 50,
            rms_arcsec: 0.3,
            image_width: 6000,
            image_height: 4000,
            wcs: WcsResponse {
                crval: [center.ra_deg, center.dec_deg],
                crpix: [3000.5, 2000.5],
                cd: [[-0.226 / 3600.0, 0.0], [0.0, 0.226 / 3600.0]],
                ctype: ["RA---TAN".into(), "DEC--TAN".into()],
                cunit: ["deg".into(), "deg".into()],
                radesys: "ICRS".into(),
                equinox: 2000.0,
            },
            footprint: vec![],
            objects: vec![],
            catalog_version: None,
            capture_time: None,
        }),
        catalog_hits: vec![],
        catalog_scope: None,
        catalog_radius_deg: None,
        pointing: None,
        source_fingerprint: source_fingerprint(file).unwrap(),
        catalog_signature: None,
        solver_provenance: None,
        solve_attempt: Some(AstrometrySolveAttempt {
            outcome: AstrometryAttemptOutcome::Solved,
            modes_attempted: vec![AstrometrySolveMode::Hinted],
            detected_stars: Some(80),
            duration_ms: 5,
            image_quality_evidence: true,
            cacheable: true,
        }),
        computed_at: 1,
        error: None,
    };
    persist_pixel_analysis(cache, &analysis).unwrap();
}

#[test]
fn the_preview_counts_only_current_solves_of_each_frames_own_file() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path().join("cache");
    let conn = catalog();
    let frame = |id: i32| {
        let path = temp.path().join(format!("frame{id}.fits"));
        std::fs::write(&path, format!("frame {id}")).unwrap();
        conn.execute(
            "UPDATE acquiredimage SET metadata = ?2 WHERE Id = ?1",
            params![
                id,
                format!(r#"{{"FileName":"C:\\Lights\\frame{id}.fits"}}"#)
            ],
        )
        .unwrap();
        path
    };
    for id in [1, 2] {
        let path = frame(id);
        persist_solve(&cache, psf_stacking::ids::ImageId(id), &path, FRAMES);
    }
    // Frame 3's cached solve is of another file: it says nothing of frame 3.
    frame(3);
    let other = temp.path().join("other.fits");
    std::fs::write(&other, "other").unwrap();
    persist_solve(&cache, psf_stacking::ids::ImageId(3), &other, MOUNT);
    // Frame 4 has no solve.
    frame(4);

    let evidence = AstrometryEvidenceCache::new();
    let shown = preview(
        &conn,
        &cache,
        &[],
        &evidence,
        psf_stacking::ids::TargetId(7),
    )
    .unwrap()
    .unwrap();
    assert_eq!(shown.target_name, "Medusa Nebula");
    assert_eq!((shown.frames, shown.solved, shown.agreeing), (4, 2, 2));
    assert_eq!(shown.status, RepairStatus::Ready);
    assert_eq!(shown.off_target_rejects, 1);
    assert!(separation_arcsec(shown.measured.unwrap(), FRAMES) < 1.0);
    assert!((shown.short_side_arcsec.unwrap() - 904.0).abs() < 1e-6);

    assert_eq!(
        preview(
            &conn,
            &cache,
            &[],
            &evidence,
            psf_stacking::ids::TargetId(99)
        )
        .unwrap(),
        None
    );
}
