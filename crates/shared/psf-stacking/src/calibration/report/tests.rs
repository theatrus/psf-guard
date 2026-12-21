//! Tests of a project's calibration report.

use super::*;
use crate::calibration::tests::*;
use crate::calibration::*;

#[test]
fn a_western_catalog_keeps_its_night_and_dawn_flats_on_one_date() {
    // Lights from 03:00 to 13:00 UTC: 20:00 to 06:00 in California.
    let night = chrono::NaiveDate::from_ymd_opt(2026, 6, 2).unwrap();
    let at = |hour: u32| night.and_hms_opt(hour, 0, 0).unwrap().and_utc().timestamp();
    let conn = Connection::open_in_memory().unwrap();
    crate::ts_schema::apply_schema(&conn).unwrap();
    for hour in 3..=13 {
        conn.execute(
            "INSERT INTO acquiredimage (projectId, targetId, acquireddate, filtername, \
                 gradingStatus, metadata, profileId) VALUES (1, 1, ?1, 'Ha', 0, '{}', 'p')",
            [at(hour)],
        )
        .unwrap();
    }
    let boundary = catalog_night_boundary(&conn);

    // The whole night is one date, the evening it began.
    assert_eq!(night_of(at(3), boundary), "2026-06-01");
    assert_eq!(night_of(at(13), boundary), "2026-06-01");
    // Flats at 07:00 local, the dawn after, belong to that night too;
    // twelve hours off UTC called them 2 June.
    assert_eq!(night_of(at(14), boundary), "2026-06-01");
    assert_eq!(night_of(at(14), 12 * 3600), "2026-06-02");
}

/// What the report lists for a light at 90° with five good flats 18 days
/// away and `nearer` flats closer to it.
fn nearer_flats_listed(nearer: Vec<CalibrationFrame>) -> Vec<FlatsNotUsed> {
    let light_at = 1_790_000_000;
    let mut light = frame("/light.fits", "LIGHT");
    light.timestamp = Some(light_at);
    light.rotator_position = Some(90.0);
    let far = (0..5).map(|index| test_flat(18.0, index, |_| {}));
    let flats: Vec<CalibrationFrame> = nearer.into_iter().chain(far).collect();
    let library =
        seiza_calibration::library::Library::new(flats.clone(), Default::default(), Vec::new());
    let selected = library.select(&library_light(&light), global_rules());
    nearer_flats_not_used(
        &flats,
        &light,
        light_at,
        &selected,
        nearest_master_flat_at(&selected, light_at),
        &Nights::fixed(12 * 3600),
    )
}

/// A raw Ha flat at 90°, `days` after the light in [`nearer_flats_listed`].
fn test_flat(
    days: f64,
    index: i64,
    change: impl FnOnce(&mut CalibrationFrame),
) -> CalibrationFrame {
    let mut flat = CalibrationFrame {
        id: (days * 100.0) as i64 + index,
        frame_uuid: format!("flat-{days}-{index}"),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Flat,
        source_path: format!("/flat-{days}-{index}.fits").into(),
        source_fingerprint: "x".into(),
        captured_at: Some(1_790_000_000 + (days * 86_400.0) as i64 + index * 60),
        telescope: Some("Scope".into()),
        camera: Some("Camera".into()),
        width: Some(3000),
        height: Some(2000),
        channels: Some(1),
        binning_x: Some(1),
        binning_y: Some(1),
        gain: Some(100),
        offset: Some(20),
        readout_mode: None,
        readout_mode_name: None,
        is_master: false,
        dark_subtracted: false,
        bayer_pattern: None,
        exposure_s: Some(3.0),
        camera_temp: Some(-10.0),
        filter: Some("Ha".into()),
        focal_length_mm: None,
        rotation: Some(90.0),
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    change(&mut flat);
    flat
}

#[test]
fn the_report_shows_why_nearer_flats_are_not_used() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let reasons = |nearer| {
        nearer_flats_listed(nearer)
            .into_iter()
            .map(|group| (group.frames, group.reason))
            .collect::<Vec<_>>()
    };

    let rotated = reasons(vec![
        test_flat(1.0, 0, |flat| flat.rotation = Some(120.0)),
        test_flat(1.0, 1, |flat| flat.rotation = Some(120.1)),
    ]);
    assert_eq!(rotated.len(), 1, "one group despite differing readings");
    assert_eq!(rotated[0].0, 2);
    assert!(rotated[0].1.starts_with("rotation light=90"), "{rotated:?}");
    assert!(rotated[0].1.contains("flat=120"), "{rotated:?}");
    assert!(!rotated[0].1.contains("master"), "{rotated:?}");

    assert_eq!(
        reasons(vec![test_flat(1.0, 0, |flat| {
            flat.kept_out = Some("poor".into());
        })]),
        [(1, "kept out: poor".to_string())]
    );
    assert_eq!(
        reasons(vec![test_flat(1.0, 0, |flat| {
            flat.valid_direction = Some(ValidDirection::Forward);
        })]),
        [(1, "marked for lights after it".to_string())]
    );
    assert!(
        reasons(vec![test_flat(1.0, 0, |flat| flat.gain = Some(200))])[0]
            .1
            .starts_with("gain")
    );
    assert_eq!(
        reasons(vec![test_flat(1.0, 0, |_| {})]),
        [(
            1,
            "no other flat within 24 h (a master needs 2)".to_string()
        )]
    );
    assert_eq!(
        reasons(vec![
            test_flat(1.0, 0, |_| {}),
            test_flat(1.0, 1, |flat| flat.camera_temp = Some(-5.0)),
        ]),
        [(2, "no other flat within 24 h and 1 °C".to_string())]
    );
    assert_eq!(
        reasons(vec![
            test_flat(1.0, 0, |flat| flat.rotation = Some(89.0)),
            test_flat(1.0, 1, |flat| flat.rotation = Some(91.5)),
        ]),
        [(
            2,
            "no other flat within 24 h and 2° of rotation".to_string()
        )]
    );
    assert_eq!(
        reasons(vec![
            test_flat(1.0, 0, |_| {}),
            test_flat(9.0, 0, |flat| flat.is_master = true),
        ]),
        [(1, "an external master is used instead".to_string())]
    );
}

#[test]
fn a_flat_master_past_the_age_limit_gives_way_to_the_nights_raw_flats() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    configure_flat_max_age(Some(1.0));
    let light_at = 1_790_000_000;
    let mut light = frame("/light.fits", "LIGHT");
    light.timestamp = Some(light_at);
    light.rotator_position = Some(90.0);
    let old_master = test_flat(-21.0, 0, |flat| {
        flat.is_master = true;
        flat.dark_subtracted = true;
    });
    let select = |frames: Vec<CalibrationFrame>| {
        seiza_calibration::library::Library::new(frames, Default::default(), Vec::new())
            .select(&library_light(&light), global_rules())
    };
    let mut frames: Vec<CalibrationFrame> =
        (0..3).map(|index| test_flat(0.01, index, |_| {})).collect();
    frames.push(old_master.clone());

    // Flats from the light's own night build its master; the old one is
    // left out, and the report says why.
    let selected = select(frames.clone());
    let at = nearest_master_flat_at(&selected, light_at);
    assert!(
        at.is_some_and(|at| at.abs_diff(light_at) < 86_400),
        "{at:?}"
    );
    assert_eq!(
        stale_flat_master(&light, &old_master, &selected.rules).as_deref(),
        Some(
            "21 days from the light, past the 1-day flat age limit set globally; \
                 raw flats build a master instead"
        )
    );
    // With one raw flat no master can be built: the old master is used,
    // and the age check flags it.
    let lone = select(vec![frames[0].clone(), old_master.clone()]);
    assert_eq!(
        nearest_master_flat_at(&lone, light_at),
        old_master.captured_at
    );
    configure_flat_max_age(None);
    // Within the default limit the master is preferred as before.
    let within = select(frames);
    assert_eq!(
        nearest_master_flat_at(&within, light_at),
        old_master.captured_at
    );
    assert_eq!(stale_flat_master(&light, &old_master, &within.rules), None);
}

#[test]
fn the_report_shows_a_nearer_flat_held_back_by_a_measured_change() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let mut light = frame("/light.fits", "LIGHT");
    light.timestamp = Some(1_790_000_000);
    light.rotator_position = Some(90.0);
    let flat = test_flat(1.0, 0, |_| {});
    let library = seiza_calibration::library::Library::new(
        vec![flat.clone()],
        Default::default(),
        Vec::new(),
    );
    let mut selected = library.select(&library_light(&light), global_rules());
    selected.flat_held_back.push(flat.frame_uuid.clone());
    assert_eq!(
        flat_not_used_reason(&flat, &light, &light_signature(&light), &selected),
        "on the far side of a measured change"
    );
}

#[test]
fn the_report_lists_the_nearest_groups_of_nearer_flats_in_full() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let kept_out = |days, index| test_flat(days, index, |flat| flat.kept_out = Some("poor".into()));
    let listed = nearer_flats_listed(vec![
        kept_out(4.0, 0),
        kept_out(3.0, 0),
        kept_out(2.0, 0),
        kept_out(1.0, 0),
        kept_out(1.0, 1),
    ]);
    assert_eq!(listed.len(), FLATS_NOT_USED_LISTED);
    assert_eq!(listed[0].frames, 2, "the nearest night, counted in full");
    assert!(listed.windows(2).all(|pair| pair[0].night < pair[1].night));

    // A flat further away than the flats in use is not listed.
    assert!(nearer_flats_listed(vec![test_flat(30.0, 0, |_| {})]).is_empty());
}

#[test]
fn an_external_master_from_across_a_change_never_stands_in() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    configure_external_master_policy(Some(ExternalMasterPolicy::Prefer));
    let temp = tempfile::tempdir().unwrap();
    // A clean set after the dust, and someone else's master from before.
    let (conn, cache, light) = spotted_library_after_a_change(&temp, |_| 1.0);
    let master = temp.path().join("masterFlat.fits");
    write_gradient_fits_with(
        &master,
        GradientFrame {
            kind: "MASTER FLAT",
            width: 64,
            height: 64,
            camera: "Camera",
            offset: 30,
        },
        &[],
        |x, _| 100.0 + 20_000.0 * (0.7 + 0.6 * x as f64 / 63.0),
    );
    let mut meta = crate::frame_headers::read_frame_meta(&master);
    meta.timestamp = Some(1_750_000_000 - 3 * 86_400 + 300);
    {
        let tx = conn.unchecked_transaction().unwrap();
        import_calibration_frames(&tx, &[meta], Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let light_meta = crate::frame_headers::read_frame_meta(&light);
    let selected = select_for_light(&conn, &light_meta).unwrap();
    assert!(
        selected.flat.iter().any(|frame| frame.is_master),
        "the master is listed: {:?}",
        selected.flat
    );
    let (_, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    configure_external_master_policy(None);
    assert!(applied.flat_master.is_some());
    assert!(
        !applied
            .warning
            .as_deref()
            .unwrap_or_default()
            .contains("Used masters built by other software"),
        "{:?}",
        applied.warning
    );
    let notes = external_master_notes(&conn, &light_meta, &selected).unwrap();
    assert!(notes.iter().all(|note| !note.used), "{notes:?}");
}
