//! Tests of which frames a light takes.

use super::*;
use crate::calibration::report::refusal;
use crate::calibration::rigs::{rig_signature, stable_uuid};
use crate::calibration::tests::*;
use crate::calibration::*;
use crate::test_support::{fits_card, write_test_fits};
use seiza_calibration::library::matching::{
    exposure_matches, temperature_admits, temperature_matches,
};
use std::io::Write;

#[test]
fn an_external_master_without_gain_or_temperature_still_matches() {
    // The reporter's case: a WBPP master dark records neither CCD-TEMP
    // nor GAIN/OFFSET, and a light that records all three refused it.
    let light = frame("/light.fits", "LIGHT");
    let master = CalibrationFrame {
        id: 1,
        frame_uuid: "m".into(),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Dark,
        source_path: "/masterDark.fits".into(),
        source_fingerprint: "x".into(),
        captured_at: None,
        telescope: Some("Scope".into()),
        camera: Some("Camera".into()),
        width: Some(3000),
        height: Some(2000),
        channels: Some(1),
        binning_x: Some(1),
        binning_y: Some(1),
        gain: None,
        offset: None,
        readout_mode: None,
        readout_mode_name: None,
        is_master: true,
        dark_subtracted: false,
        bayer_pattern: None,
        exposure_s: Some(300.0),
        camera_temp: None,
        filter: None,
        focal_length_mm: None,
        rotation: None,
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    assert!(sensor_matches(&light, &master, &global_rules()));
    assert!(temperature_admits(
        light.camera_temp,
        &master,
        &global_rules()
    ));

    // The same header on a raw frame still cannot prove it is this rig's
    // gain and offset, so it is refused as before.
    let raw = CalibrationFrame {
        is_master: false,
        ..master.clone()
    };
    assert!(!sensor_matches(&light, &raw, &global_rules()));
    assert!(!temperature_admits(
        light.camera_temp,
        &raw,
        &global_rules()
    ));

    // A master of another camera is still another camera.
    let other = CalibrationFrame {
        camera: Some("Other".into()),
        ..master.clone()
    };
    assert!(!sensor_matches(&light, &other, &global_rules()));
}

/// A flat master another program integrated at gain 0, from flats and
/// flat darks of its own: `DARKSUB` and `FLATNORM` set, as in #1021.
fn write_flat_master_at_gain_zero(path: &Path) {
    let mut header = Vec::new();
    fits_card(&mut header, "SIMPLE  =                    T");
    fits_card(&mut header, "BITPIX  =                  -32");
    fits_card(&mut header, "NAXIS   =                    2");
    fits_card(&mut header, "NAXIS1  =                    4");
    fits_card(&mut header, "NAXIS2  =                    4");
    fits_card(&mut header, "IMAGETYP= 'MASTER FLAT'");
    fits_card(&mut header, "FILTER  = 'Ha'");
    fits_card(&mut header, "EXPTIME =               3.9065");
    fits_card(&mut header, "GAIN    =                    0");
    fits_card(&mut header, "OFFSET  =                    0");
    fits_card(&mut header, "XBINNING=                    1");
    fits_card(&mut header, "YBINNING=                    1");
    fits_card(&mut header, "TELESCOP= 'Scope'");
    fits_card(&mut header, "INSTRUME= 'Camera'");
    fits_card(&mut header, "DARKSUB =                    T");
    fits_card(&mut header, "FLATNORM=                    T");
    fits_card(&mut header, "DATE-OBS= '2025-11-11T08:52:21.616'");
    fits_card(&mut header, "END");
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut payload = Vec::new();
    for _ in 0..16 {
        payload.extend(1.0f32.to_be_bytes());
    }
    payload.resize(2880, 0);
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    file.write_all(&payload).unwrap();
}

#[test]
fn an_external_flat_master_at_another_gain_serves_when_the_setting_allows_it() {
    let _policy = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    configure_external_master_policy(None);
    let temp = tempfile::tempdir().unwrap();
    let master_path = temp.path().join("master_flat_Ha_fd.fits");
    write_flat_master_at_gain_zero(&master_path);
    let light_path = temp.path().join("light.fits");
    write_test_fits(&light_path, "LIGHT", 1_100);
    // A flat needs a dark or bias master beside it.
    let dark_path = temp.path().join("masterDark_BIN-1_EXPOSURE-300.00s.fits");
    write_pixinsight_master(&dark_path, "Master Dark", 0.02, None);
    let metas = [&master_path, &dark_path].map(|path| crate::frame_headers::read_frame_meta(path));
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        let outcome = import_calibration_frames(&tx, &metas, Some("profile")).unwrap();
        assert_eq!((outcome.flat, outcome.dark), (1, 1));
        tx.commit().unwrap();
    }
    let light = crate::frame_headers::read_frame_meta(&light_path);

    // Off, the default: the light is shot at gain 100 and offset 20, so
    // the master is refused, and the refusal names the setting.
    assert!(select_for_light(&conn, &light).unwrap().flat.is_empty());
    let explained = explain_calibration(&conn, &light).unwrap();
    let flat = explained
        .kinds
        .iter()
        .find(|kind| kind.kind == "flat")
        .unwrap();
    assert_eq!(
        flat.refused
            .iter()
            .map(|refused| refused.reason.as_str())
            .collect::<Vec<_>>(),
        ["gain light=100 master=0; offset light=20 master=0 \
              (turn on \"External flat masters at another gain\" to use it)"]
    );

    // The hint is only for a master its gain and offset alone keep out:
    // one for another filter would not serve either way.
    let master = query_kind(&conn, CalibrationKind::Flat).unwrap().remove(0);
    assert!(master.dark_subtracted, "adopted as dark-subtracted");
    let other_filter = CalibrationFrame {
        filter: Some("OIII".into()),
        ..master.clone()
    };
    let reason = refusal(
        &light,
        &light_signature(&light),
        &other_filter,
        &global_rules(),
    );
    assert_eq!(reason, "gain light=100 master=0; offset light=20 master=0");

    // Set for the light's rig alone, it serves that rig's lights.
    {
        let rig = rules::light_rig_uuid(&light);
        let _rules = RulesInForce::with(
            &[],
            &[(
                rig.as_str(),
                "Scope · Camera",
                &[("allow_flat_gain_offset_mismatch", serde_json::json!(true))],
            )],
        );
        assert_eq!(select_for_light(&conn, &light).unwrap().flat.len(), 1);
        // Once gain and offset are let go, a refusal names only the rest.
        let other_camera = CalibrationFrame {
            camera: Some("Other".into()),
            ..master.clone()
        };
        let rules = rules::rules_for_light(&light);
        let reason = refusal(&light, &light_signature(&light), &other_camera, &rules);
        assert!(
            reason.contains("Other") && !reason.contains("gain"),
            "{reason}"
        );
    }

    // On: the master serves, is adopted, and the stack's gate for the
    // light takes it.
    let _rules =
        RulesInForce::global(&[("allow_flat_gain_offset_mismatch", serde_json::json!(true))]);
    let selection = select_for_light(&conn, &light).unwrap();
    assert_eq!(selection.flat.len(), 1);
    assert!(selection.flat[0].is_master);
    let (masters, applied) = resolve_or_build_masters(
        &conn,
        &temp.path().join("cache"),
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(
        applied.flat_master.is_some() && applied.dark_master.is_some(),
        "{applied:?}"
    );
    let light_frame = crate::image_io::open_linear_frame(&light_path).unwrap();
    assert!(masters.validate_light_frame(&light_frame).is_err());
    masters
        .validate_light_frame_with(&light_frame, &light_match_tolerances(&light))
        .unwrap();
}

/// Frames of one kind at these times and sensor temperatures.
fn library_at(temp: &tempfile::TempDir, kind: &str, frames: &[(i64, f64)]) -> Connection {
    let mut metas = Vec::new();
    for (index, (at, celsius)) in frames.iter().enumerate() {
        let path = temp.path().join(format!("{kind}-{index}.fits"));
        write_test_fits(&path, kind, 1_000);
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(*at);
        meta.camera_temp = Some(*celsius);
        metas.push(meta);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    let tx = conn.transaction().unwrap();
    import_calibration_frames(&tx, &metas, Some("profile")).unwrap();
    tx.commit().unwrap();
    conn
}

#[test]
fn a_complete_night_of_darks_stands_alone_and_a_short_one_pools() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let day = 86_400i64;
    // Twelve darks the night before, five a month earlier.
    let temp = tempfile::tempdir().unwrap();
    let mut times: Vec<i64> = (0..12).map(|i| light_at - day + i * 60).collect();
    times.extend((0..5).map(|i| light_at - 30 * day + i * 60));
    let conn = dark_library(&temp, &times);
    let selected = select_for_light(&conn, &test_light(&temp, light_at)).unwrap();
    assert_eq!(selected.dark.len(), 17);
    let master = coherent_master_subset(CalibrationKind::Dark, &selected.dark, &selected.rules);
    assert_eq!(master.len(), 12, "the complete night alone");
    assert!(master
        .iter()
        .all(|frame| frame.captured_at.unwrap() > light_at - 2 * day));

    // Three the night before are not a complete set: the month-old five join.
    let temp = tempfile::tempdir().unwrap();
    let mut times: Vec<i64> = (0..3).map(|i| light_at - day + i * 60).collect();
    times.extend((0..5).map(|i| light_at - 30 * day + i * 60));
    let conn = dark_library(&temp, &times);
    let selected = select_for_light(&conn, &test_light(&temp, light_at)).unwrap();
    assert_eq!(
        coherent_master_subset(CalibrationKind::Dark, &selected.dark, &selected.rules).len(),
        8
    );

    // "Complete" is a setting: three is enough when it says so.
    configure_complete_dark_frames(Some(3));
    assert_eq!(
        coherent_master_subset(CalibrationKind::Dark, &selected.dark, &global_rules()).len(),
        3
    );
    configure_complete_dark_frames(None);
}

#[test]
fn a_complete_set_at_the_set_point_beats_a_nearer_warm_pair() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let day = 86_400i64;
    // The Cat's Eye library: two warm darks the nights after the lights,
    // twelve at the -10 °C set point a week later. All fall within the
    // light's 3 °C match, and the pair sits within 1 °C of each other.
    let warm = [(light_at + day, -7.9), (light_at + 2 * day, -8.3)];
    let set_point = (0..12).map(|i| (light_at + 7 * day + i * 60, -10.0));
    let temp = tempfile::tempdir().unwrap();
    let conn = library_at(
        &temp,
        "DARK",
        &warm.into_iter().chain(set_point).collect::<Vec<_>>(),
    );
    let selected = select_for_light(&conn, &test_light(&temp, light_at)).unwrap();
    assert_eq!(selected.dark.len(), 14);
    let master = coherent_master_subset(CalibrationKind::Dark, &selected.dark, &selected.rules);
    assert_eq!(master.len(), 12, "the complete set, not the warm pair");
    assert!(master.iter().all(|frame| frame.camera_temp == Some(-10.0)));

    // The explanation shows what the master spans and what it passed over.
    let explained = explain_calibration(&conn, &test_light(&temp, light_at)).unwrap();
    let dark = explained
        .kinds
        .iter()
        .find(|kind| kind.kind == "dark")
        .unwrap();
    assert_eq!(
        (
            dark.master.frames,
            dark.master.temp_min_c,
            dark.master.temp_max_c
        ),
        (12, Some(-10.0), Some(-10.0))
    );
    let unused: Vec<_> = dark
        .matching_unused
        .iter()
        .map(|night| (night.frames, night.temp_min_c))
        .collect();
    assert_eq!(unused, vec![(1, Some(-8.3)), (1, Some(-7.9))]);

    // A WBPP export places the same set, so WBPP builds the same master.
    let export = export_destinations(
        &conn,
        &test_light(&temp, light_at),
        "NGC 6543",
        None,
        crate::hosted::ExportLayout::Wbpp,
        &Nights::fixed(0),
        false,
    )
    .unwrap();
    let placed = export
        .items
        .iter()
        .filter(|(kind, _, _)| *kind == CalibrationKind::Dark)
        .count();
    assert_eq!(placed, 12);
    assert_eq!(export.dark_set.unwrap().frame_uuids.len(), 12);

    // The setting can ask for the nearest set instead, however short.
    configure_dark_choice(Some(DarkChoice::Nearest));
    let nearest = coherent_master_subset(CalibrationKind::Dark, &selected.dark, &global_rules());
    configure_dark_choice(None);
    assert_eq!(nearest.len(), 2);
    assert!(nearest
        .iter()
        .all(|frame| frame.captured_at.unwrap() < light_at + 3 * day));

    // With no complete set anywhere, the nearest pair still makes a master.
    let set_point = (0..5).map(|i| (light_at + 7 * day + i * 60, -10.0));
    let temp = tempfile::tempdir().unwrap();
    let conn = library_at(
        &temp,
        "DARK",
        &warm.into_iter().chain(set_point).collect::<Vec<_>>(),
    );
    let selected = select_for_light(&conn, &test_light(&temp, light_at)).unwrap();
    let master = coherent_master_subset(CalibrationKind::Dark, &selected.dark, &selected.rules);
    assert_eq!(master.len(), 2);
    assert!(master
        .iter()
        .all(|frame| frame.captured_at.unwrap() < light_at + 3 * day));
}

#[test]
fn bias_prefers_a_complete_set_too() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let day = 86_400i64;
    // Five warm bias frames the night after the lights, twelve at the
    // set point a week later. Bias does not match on temperature.
    let warm = (0..5).map(|i| (light_at + day + i * 60, -4.1));
    let set_point = (0..12).map(|i| (light_at + 7 * day + i * 60, -10.0));
    let temp = tempfile::tempdir().unwrap();
    let conn = library_at(&temp, "BIAS", &warm.chain(set_point).collect::<Vec<_>>());
    let selected = select_for_light(&conn, &test_light(&temp, light_at)).unwrap();
    assert_eq!(selected.bias.len(), 17);
    let master = coherent_master_subset(CalibrationKind::Bias, &selected.bias, &selected.rules);
    assert_eq!(master.len(), 12);
    assert!(master.iter().all(|frame| frame.camera_temp == Some(-10.0)));

    configure_dark_choice(Some(DarkChoice::Nearest));
    let nearest = coherent_master_subset(CalibrationKind::Bias, &selected.bias, &global_rules());
    configure_dark_choice(None);
    assert_eq!(nearest.len(), 5);
}

#[test]
fn darks_reach_six_months_unless_a_mark_or_the_setting_says_otherwise() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let day = 86_400i64;
    let temp = tempfile::tempdir().unwrap();
    let conn = dark_library(
        &temp,
        &[
            light_at - 10 * day,
            light_at - 10 * day + 60,
            light_at - 400 * day,
        ],
    );
    let light = test_light(&temp, light_at);
    assert_eq!(select_for_light(&conn, &light).unwrap().dark.len(), 2);

    // A dark marked for lights after it follows its mark, however old.
    conn.execute(
        "UPDATE psf_guard_calibration_frame SET valid_direction = 'forward' WHERE captured_at = ?1",
        [light_at - 400 * day],
    )
    .unwrap();
    assert_eq!(select_for_light(&conn, &light).unwrap().dark.len(), 3);
    conn.execute(
        "UPDATE psf_guard_calibration_frame SET valid_direction = NULL",
        [],
    )
    .unwrap();

    // The reach is a setting.
    configure_dark_reach(Some(5.0));
    assert_eq!(select_for_light(&conn, &light).unwrap().dark.len(), 0);
    configure_dark_reach(Some(500.0));
    assert_eq!(select_for_light(&conn, &light).unwrap().dark.len(), 3);
    configure_dark_reach(None);
    assert_eq!(dark_reach_days(), DEFAULT_DARK_REACH_DAYS);
}

/// A library of flats (and optionally bias frames) shot `flats_at`, at
/// one rotator angle, for [`calibration_gap`] tests.
fn gap_library(temp: &tempfile::TempDir, flats_at: i64, with_bias: bool) -> Connection {
    let mut metas = Vec::new();
    for index in 0..3 {
        let path = temp.path().join(format!("flat-{index}.fits"));
        write_test_fits(&path, "FLAT", 1_000 + index as i16);
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(flats_at + index as i64);
        meta.rotator_position = Some(94.7);
        metas.push(meta);
    }
    if with_bias {
        for index in 0..3 {
            let path = temp.path().join(format!("bias-{index}.fits"));
            write_test_fits(&path, "BIAS", 500 + index as i16);
            let mut meta = crate::frame_headers::read_frame_meta(&path);
            meta.timestamp = Some(flats_at + index as i64);
            metas.push(meta);
        }
    }
    let mut conn = Connection::open_in_memory().unwrap();
    let tx = conn.transaction().unwrap();
    import_calibration_frames(&tx, &metas, Some("profile")).unwrap();
    tx.commit().unwrap();
    conn
}

#[test]
fn a_light_the_library_cannot_calibrate_says_why() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let day = 86_400i64;
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let conn = gap_library(&temp, light_at - 2 * day, false);
    let gap = |light: &FrameMeta| {
        let selected = select_for_light(&conn, light).unwrap();
        calibration_gap(&conn, light, &selected, &Nights::fixed(12 * 3600)).unwrap()
    };

    // The flats' angle, two days on: calibrated. The library holds no
    // bias or dark, so their absence is not a gap.
    let mut light = test_light(&temp, light_at);
    light.rotator_position = Some(94.7);
    assert_eq!(gap(&light), None);

    // Another angle: the library holds flats, none fits.
    light.rotator_position = Some(120.0);
    assert_eq!(
        gap(&light).as_deref(),
        Some("No matching flat: the nearest Ha flats are 25° off its rotation")
    );

    // The right angle, but seventy days on.
    light.rotator_position = Some(94.7);
    light.timestamp = Some(light_at + 68 * day);
    assert_eq!(
        gap(&light).as_deref(),
        Some("Its flats are 70 days from it, past the 60-day limit")
    );
    configure_flat_max_age(Some(0.0));
    assert_eq!(gap(&light), None, "zero lifts the limit");
    configure_flat_max_age(Some(90.0));
    assert_eq!(gap(&light), None);
    configure_flat_max_age(None);
}

#[test]
fn a_light_matcher_judges_gaps_as_the_catalog_does() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let day = 86_400;
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let conn = gap_library(&temp, light_at - 2 * day, false);
    let matcher = LightMatcher::load(&conn, true).unwrap();
    let nights = Nights::load(&conn);
    let mut light = test_light(&temp, light_at);
    let mut seen = Vec::new();
    for (rotation, at) in [
        (94.7, light_at),
        (120.0, light_at),
        (94.7, light_at + 68 * day),
    ] {
        light.rotator_position = Some(rotation);
        light.timestamp = Some(at);
        let selected = select_for_light(&conn, &light).unwrap();
        let expected = calibration_gap(&conn, &light, &selected, &nights).unwrap();
        assert_eq!(matcher.gap(&light, &selected).unwrap(), expected);
        seen.push(expected.is_some());
    }
    assert_eq!(
        seen,
        [false, true, true],
        "calibrated, wrong angle, flats too old"
    );
    let unloaded = LightMatcher::load(&conn, false).unwrap();
    let selected = select_for_light(&conn, &light).unwrap();
    assert_eq!(unloaded.gap(&light, &selected).unwrap(), None);
}

#[test]
fn a_rig_without_flats_is_not_short_of_one() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let conn = Connection::open_in_memory().unwrap();
    let light = test_light(&temp, light_at);
    let selected = select_for_light(&conn, &light).unwrap();
    assert_eq!(selected.library, LibraryKinds::default());
    assert_eq!(
        calibration_gap(&conn, &light, &selected, &Nights::fixed(12 * 3600)).unwrap(),
        None
    );
}

#[test]
fn bias_kept_behind_a_validity_mark_leaves_the_light_without_any() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let day = 86_400i64;
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let conn = gap_library(&temp, light_at + day, true);
    let mut light = test_light(&temp, light_at);
    light.rotator_position = Some(94.7);
    let selected = select_for_light(&conn, &light).unwrap();
    assert!(!selected.bias.is_empty());
    assert_eq!(
        calibration_gap(&conn, &light, &selected, &Nights::fixed(12 * 3600)).unwrap(),
        None
    );

    // The bias was shot after a cleaning and serves only lights after it.
    let bias: Vec<String> = conn
        .prepare("SELECT frame_uuid FROM psf_guard_calibration_frame WHERE kind = 'bias'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    set_frames_validity(&conn, &bias, Some(ValidDirection::Forward)).unwrap();
    let selected = select_for_light(&conn, &light).unwrap();
    assert!(selected.bias.is_empty() && selected.library.bias);
    assert_eq!(
        calibration_gap(&conn, &light, &selected, &Nights::fixed(12 * 3600))
            .unwrap()
            .as_deref(),
        Some("No matching bias or dark")
    );
}

#[test]
fn the_external_master_policy_decides_between_a_master_and_raw_frames() {
    let _policy = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    let master_path = temp.path().join("masterDark.fits");
    write_pixinsight_master(&master_path, "Master Dark", 0.02, None);
    calibration_meta.push(crate::frame_headers::read_frame_meta(&master_path));
    for index in 0..2 {
        let path = temp.path().join(format!("dark-{index}.fits"));
        // Noiseless test darks must agree exactly to pass dark screening.
        write_test_fits(&path, "DARK", 1_000);
        calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    let light_path = temp.path().join("light.fits");
    write_test_fits(&light_path, "LIGHT", 1_100);
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let light = crate::frame_headers::read_frame_meta(&light_path);
    let resolve = |conn: &Connection, cache: &str| {
        resolve_or_build_masters(
            conn,
            &temp.path().join(cache),
            std::slice::from_ref(&light_path),
            None,
            None,
            CalibrationMode::Auto,
        )
        .unwrap()
        .1
    };

    // Prefer (the default): the master wins even with two raw darks.
    configure_external_master_policy(Some(ExternalMasterPolicy::Prefer));
    assert_eq!(select_for_light(&conn, &light).unwrap().dark.len(), 3);
    let applied = resolve(&conn, "prefer");
    assert!(applied.dark_master.is_some());
    assert!(applied
        .warning
        .as_deref()
        .unwrap_or_default()
        .contains("Used masters built by other software"));

    // Fallback: two raw darks are enough, so PSF Guard integrates its own.
    configure_external_master_policy(Some(ExternalMasterPolicy::Fallback));
    let applied = resolve(&conn, "fallback");
    assert!(applied.dark_master.is_some());
    assert!(!applied
        .warning
        .as_deref()
        .unwrap_or_default()
        .contains("Used masters built by other software"));

    // Ignore: the master is not even a candidate.
    configure_external_master_policy(Some(ExternalMasterPolicy::Ignore));
    let selection = select_for_light(&conn, &light).unwrap();
    assert_eq!(selection.dark.len(), 2);
    assert!(selection.dark.iter().all(|frame| !frame.is_master));

    configure_external_master_policy(None);
}

#[test]
fn a_long_dark_matches_within_a_proportion_of_its_exposure() {
    // The rule is a floor or a proportion of the longer exposure,
    // whichever is larger. A flat 0.05 s is a six-thousandth of a
    // five-minute sub — tighter than a shutter, and tighter than the rule
    // the master builder applies to the same frames.
    assert!(exposure_matches(Some(300.0), Some(300.25)));
    assert!(!exposure_matches(Some(300.0), Some(301.0)));
    // Below a minute the floor still decides, because a tenth of a
    // percent of half a second is nothing any header records.
    assert!(exposure_matches(Some(0.5), Some(0.52)));
    assert!(!exposure_matches(Some(0.5), Some(0.7)));
}

#[test]
fn configured_rotation_tolerance_reaches_every_match() {
    // The knob is process-wide, and these tests share the process, so the
    // probe value differs from the default only by epsilon: enough to
    // prove the configured number is the one used, small enough that no
    // concurrent test's angle comparison can flip on it.
    let probe = seiza_calibration::MatchTolerances::default().rotation_deg + 1.0e-7;
    configure_rotation_tolerance(Some(probe));
    assert_eq!(tolerances().rotation_deg.to_bits(), probe.to_bits());

    // Nonsense is refused and the previous setting stands.
    configure_rotation_tolerance(Some(f64::NAN));
    assert_eq!(tolerances().rotation_deg.to_bits(), probe.to_bits());
    configure_rotation_tolerance(Some(-1.0));
    assert_eq!(tolerances().rotation_deg.to_bits(), probe.to_bits());

    // Unsetting restores the library default.
    configure_rotation_tolerance(None);
    assert_eq!(
        tolerances().rotation_deg,
        seiza_calibration::MatchTolerances::default().rotation_deg
    );
}

#[test]
fn one_odd_filter_does_not_cost_the_whole_flat_master() {
    // Taken from a real night: C925, 2026-08-11. Forty-one flats, one
    // rotator angle, one focal length, one temperature band — and five
    // filters, because the whole wheel was run back to back. A single
    // OIII frame was shot four minutes before the R set.
    //
    // Every one of those frames clusters: same angle, same session, same
    // temperature. The integrator then measured each against its first
    // frame, hit the filter change, and refused the master outright, so a
    // good R flat was lost to one frame from another filter.
    let flat = |id: i64, filter: &str, captured_at: i64| CalibrationFrame {
        id,
        frame_uuid: format!("f{id}"),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Flat,
        source_path: format!("/flat-{id}-{filter}.fits").into(),
        source_fingerprint: "x".into(),
        captured_at: Some(captured_at),
        telescope: Some("C925".into()),
        camera: Some("ZWO ASI2600MM Pro".into()),
        width: Some(6248),
        height: Some(4176),
        channels: Some(1),
        binning_x: Some(1),
        binning_y: Some(1),
        gain: Some(100),
        offset: Some(30),
        readout_mode: None,
        readout_mode_name: None,
        is_master: false,
        dark_subtracted: false,
        bayer_pattern: None,
        exposure_s: Some(5.0),
        camera_temp: Some(-9.8),
        filter: Some(filter.into()),
        focal_length_mm: Some(2350.0),
        rotation: Some(101.99),
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    // Nearest-first, as selection delivers them: the R set, with the one
    // OIII frame trailing it.
    let mut frames: Vec<CalibrationFrame> = (0..10)
        .map(|id| flat(id, "R", 1_000_000_000 + id))
        .collect();
    frames.push(flat(10, "OIII", 999_999_787));

    let report = master_subset_report(CalibrationKind::Flat, &frames, &global_rules());
    assert_eq!(report.kept.len(), 10, "the ten R flats still make a master");
    assert!(
        report
            .kept
            .iter()
            .all(|frame| frame.filter.as_deref() == Some("R")),
        "a master must not average two filters"
    );
    assert_eq!(
        report.dropped.len(),
        1,
        "the odd frame is set aside, not fatal"
    );
    assert_eq!(report.dropped[0].filter.as_deref(), Some("OIII"));
}

#[test]
fn a_bias_master_does_not_care_which_filter_was_in_the_way() {
    // The optical test is for flats alone. Biases carry a filter name
    // only because the wheel happened to be somewhere; refusing to
    // combine them on that basis would leave a rig with no bias at all.
    let bias = |id: i64, filter: &str| CalibrationFrame {
        id,
        frame_uuid: format!("b{id}"),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Bias,
        source_path: format!("/bias-{id}.fits").into(),
        source_fingerprint: "x".into(),
        captured_at: Some(1_000_000_000 + id),
        telescope: Some("C925".into()),
        camera: Some("ZWO ASI2600MM Pro".into()),
        width: Some(6248),
        height: Some(4176),
        channels: Some(1),
        binning_x: Some(1),
        binning_y: Some(1),
        gain: Some(100),
        offset: Some(30),
        readout_mode: None,
        readout_mode_name: None,
        is_master: false,
        dark_subtracted: false,
        bayer_pattern: None,
        exposure_s: Some(0.0),
        camera_temp: Some(-10.0),
        filter: Some(filter.into()),
        focal_length_mm: Some(2350.0),
        rotation: Some(101.99),
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    let frames = vec![bias(0, "R"), bias(1, "OIII"), bias(2, "L")];
    let report = master_subset_report(CalibrationKind::Bias, &frames, &global_rules());
    assert_eq!(report.kept.len(), 3);
    assert!(report.dropped.is_empty());
}

#[test]
fn a_frame_from_another_camera_never_joins_a_master() {
    // Sensor disagreement is not tolerated for any kind: averaging two
    // cameras produces a master that describes neither.
    let frame = |id: i64, camera: &str, gain: i64| CalibrationFrame {
        id,
        frame_uuid: format!("d{id}"),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Dark,
        source_path: format!("/dark-{id}.fits").into(),
        source_fingerprint: "x".into(),
        captured_at: Some(1_000_000_000 + id),
        telescope: Some("C925".into()),
        camera: Some(camera.into()),
        width: Some(6248),
        height: Some(4176),
        channels: Some(1),
        binning_x: Some(1),
        binning_y: Some(1),
        gain: Some(gain),
        offset: Some(30),
        readout_mode: None,
        readout_mode_name: None,
        is_master: false,
        dark_subtracted: false,
        bayer_pattern: None,
        exposure_s: Some(300.0),
        camera_temp: Some(-10.0),
        filter: None,
        focal_length_mm: Some(2350.0),
        rotation: None,
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    let frames = vec![
        frame(0, "ZWO ASI2600MM Pro", 100),
        frame(1, "ZWO ASI2600MM Pro", 100),
        frame(2, "ZWO ASI6200MM Pro", 100),
        frame(3, "ZWO ASI2600MM Pro", 200),
    ];
    let report = master_subset_report(CalibrationKind::Dark, &frames, &global_rules());
    assert_eq!(report.kept.len(), 2, "only the matching pair combines");
    assert_eq!(
        report.dropped.len(),
        2,
        "other camera and other gain are set aside"
    );
}

#[test]
fn flat_master_never_mixes_rotator_angles() {
    let flat = |id: i64, rotation: Option<f64>| CalibrationFrame {
        id,
        frame_uuid: format!("f{id}"),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Flat,
        source_path: format!("/flat-{id}.fits").into(),
        source_fingerprint: "x".into(),
        captured_at: Some(1_000_000_000),
        telescope: None,
        camera: None,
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
        rotation,
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    // Five flats at 30° and two strays at 120°: the master takes only
    // the coherent angle, because integrating both would average two
    // different vignette orientations into one wrong correction.
    let frames: Vec<CalibrationFrame> = (0..5)
        .map(|id| flat(id, Some(30.0 + 0.1 * id as f64)))
        .chain((5..7).map(|id| flat(id, Some(120.0))))
        .collect();
    let subset = coherent_master_subset(CalibrationKind::Flat, &frames, &global_rules());
    assert_eq!(subset.len(), 5);
    assert!(subset.iter().all(|frame| frame.rotation.unwrap() < 40.0));
}

#[test]
fn rejects_wrong_sensor_or_dark_temperature() {
    let light = frame("/light.fits", "LIGHT");
    let candidate = CalibrationFrame {
        id: 1,
        frame_uuid: "f".into(),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Dark,
        source_path: "/dark.fits".into(),
        source_fingerprint: "x".into(),
        captured_at: None,
        telescope: None,
        camera: Some("Other".into()),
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
        exposure_s: Some(300.0),
        camera_temp: Some(0.0),
        filter: None,
        focal_length_mm: None,
        rotation: None,
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    assert!(!sensor_matches(&light, &candidate, &global_rules()));
    assert!(!temperature_matches(
        light.camera_temp,
        candidate.camera_temp,
        &global_rules()
    ));
}

#[test]
fn master_subset_keeps_one_coherent_session() {
    let flat = |id: i64, captured_at: Option<i64>, temp: Option<f64>| CalibrationFrame {
        id,
        frame_uuid: format!("f{id}"),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Flat,
        source_path: format!("/flat-{id}.fits").into(),
        source_fingerprint: "x".into(),
        captured_at,
        telescope: None,
        camera: None,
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
        camera_temp: temp,
        filter: Some("Ha".into()),
        focal_length_mm: None,
        rotation: None,
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    let day = 24 * 60 * 60;
    let now = 1_000_000_000_i64;
    let ids =
        |frames: &[CalibrationFrame]| -> Vec<i64> { frames.iter().map(|frame| frame.id).collect() };

    // Fresh cooled session first (nearest to the light), then an
    // uncooled set from months earlier: the old set must not join.
    let mixed = vec![
        flat(1, Some(now), Some(-10.2)),
        flat(2, Some(now - 600), Some(-10.0)),
        flat(3, Some(now - 80 * day), Some(39.5)),
        flat(4, Some(now - 80 * day + 60), Some(39.4)),
    ];
    assert_eq!(
        ids(&coherent_master_subset(
            CalibrationKind::Flat,
            &mixed,
            &global_rules()
        )),
        vec![1, 2],
        "the old uncooled session must not feed the master"
    );

    // A stray single flat near the lights must not orphan the complete
    // session from a week earlier: the stray's cluster has one frame,
    // so the next anchor's full session wins.
    let stray = vec![
        flat(1, Some(now), Some(-10.0)),
        flat(2, Some(now - 7 * day), Some(-10.1)),
        flat(3, Some(now - 7 * day + 120), Some(-10.0)),
        flat(4, Some(now - 7 * day + 240), Some(-10.2)),
    ];
    let subset = coherent_master_subset(CalibrationKind::Flat, &stray, &global_rules());
    assert_eq!(ids(&subset), vec![2, 3, 4], "the full session wins");

    // Temperature coherence matches seiza's ±1 °C gate, not the ±3 °C
    // light-matching tolerance: a cooler settling 2 °C splits the set.
    let settling = vec![
        flat(1, Some(now), Some(-10.0)),
        flat(2, Some(now - 60), Some(-12.5)),
        flat(3, Some(now - 120), Some(-10.4)),
    ];
    assert_eq!(
        ids(&coherent_master_subset(
            CalibrationKind::Flat,
            &settling,
            &global_rules()
        )),
        vec![1, 3],
        "frames beyond seiza's 1 °C gate must not feed the master"
    );

    // Unknown capture time or temperature cannot prove incoherence.
    let unknown = vec![flat(1, Some(now), Some(-10.0)), flat(2, None, None)];
    assert_eq!(
        coherent_master_subset(CalibrationKind::Flat, &unknown, &global_rules()).len(),
        2
    );

    // Bias/darks get temperature coherence but no session window: a
    // months-old same-temperature dark library still combines.
    let mut dark_library = vec![
        flat(1, Some(now), Some(-10.0)),
        flat(2, Some(now - 90 * day), Some(-10.3)),
    ];
    for frame in &mut dark_library {
        frame.kind = CalibrationKind::Dark;
    }
    assert_eq!(
        coherent_master_subset(CalibrationKind::Dark, &dark_library, &global_rules()).len(),
        2,
        "dark libraries span months"
    );

    // No viable cluster: the nearest cluster comes back and the build
    // skips quietly below MIN_MASTER_FRAMES.
    let lone = vec![flat(1, Some(now), Some(-10.0))];
    assert_eq!(
        coherent_master_subset(CalibrationKind::Flat, &lone, &global_rules()).len(),
        1
    );
    assert!(coherent_master_subset(CalibrationKind::Flat, &[], &global_rules()).is_empty());
}

#[test]
fn a_light_matcher_matches_as_each_light_alone_and_reads_each_file_once() {
    // A stack build prepares every light in one request: re-reading
    // each shared flat's header per light took it past a proxy timeout.
    let temp = tempfile::tempdir().unwrap();
    let (conn, _cache, lights) = vignetted_flat_only_library(&temp, "ZWO ASI2600MM Pro", 30, 300.0);
    let mut matcher = LightMatcher::load(&conn, false).unwrap();
    for light in &lights {
        let (fingerprint, gap) = matcher
            .light_calibration(light, None, false, false)
            .unwrap();
        assert_eq!(
            fingerprint,
            selection_fingerprint_with_masking(&conn, light, None, false).unwrap()
        );
        assert_eq!(gap, None);
    }
    let light = crate::frame_headers::read_frame_meta(&lights[0]);
    let flats = select_for_light(&conn, &light).unwrap().flat.len();
    assert_eq!(flats, 2);
    assert_eq!(lights.len(), 2);
    assert_eq!(
        matcher.checked.len(),
        flats,
        "each flat checked once, not once a light"
    );
    assert_eq!(matcher.fingerprints.len(), flats, "and fingerprinted once");
}

#[test]
fn the_dark_temperature_limit_admits_at_and_below_it_and_refuses_past_it() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    // The light reads -10 °C; the darks sit 2 °C warmer.
    let conn = library_at(
        &temp,
        "DARK",
        &[(light_at - 3600, -8.0), (light_at - 3540, -8.0)],
    );
    let light = test_light(&temp, light_at);
    let darks = |values: &[(&str, serde_json::Value)]| {
        let _rules = RulesInForce::global(values);
        select_for_light(&conn, &light).unwrap().dark.len()
    };
    assert_eq!(darks(&[]), 2, "the default 3 °C admits 2 °C");
    assert_eq!(
        darks(&[("dark_temperature_tolerance_c", serde_json::json!(2.5))]),
        2,
        "below the limit"
    );
    assert_eq!(
        darks(&[("dark_temperature_tolerance_c", serde_json::json!(2.0))]),
        2,
        "at the limit"
    );
    assert_eq!(
        darks(&[("dark_temperature_tolerance_c", serde_json::json!(1.5))]),
        0,
        "past the limit"
    );

    // The account of the light names the gap and the limit it crossed.
    let _rules = RulesInForce::global(&[("dark_temperature_tolerance_c", serde_json::json!(1.5))]);
    let explained = explain_calibration(&conn, &light).unwrap();
    let dark = explained
        .kinds
        .iter()
        .find(|kind| kind.kind == "dark")
        .unwrap();
    assert_eq!(
        dark.refused
            .iter()
            .map(|refused| refused.reason.as_str())
            .collect::<Vec<_>>(),
        ["dark is 2.0 °C warmer than the light (limit 1.5 °C, set globally)"]
    );
    assert_eq!(
        explained
            .rules
            .notes
            .iter()
            .map(|note| (note.key.as_str(), note.text.as_str(), note.source))
            .collect::<Vec<_>>(),
        [("dark_temperature_tolerance_c", "1.5 °C", RuleSource::Global)]
    );
}

#[test]
fn a_rigs_own_value_beats_the_global_one_for_its_lights_only() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let conn = library_at(
        &temp,
        "DARK",
        &[(light_at - 3600, -8.0), (light_at - 3540, -8.0)],
    );
    let light = test_light(&temp, light_at);
    let own = rules::light_rig_uuid(&light);
    assert_eq!(
        own,
        stable_uuid(&rig_signature(None, &light)),
        "a light's rig is the library's rig for its header"
    );
    let tight = [("dark_temperature_tolerance_c", serde_json::json!(1.0))];
    let loose = [("dark_temperature_tolerance_c", serde_json::json!(3.0))];

    // Another rig's value leaves this light on the global one.
    {
        let _rules = RulesInForce::with(
            &tight,
            &[("5a1e0000-0000-5000-8000-0000000000aa", "Other rig", &loose)],
        );
        let selected = select_for_light(&conn, &light).unwrap();
        assert!(selected.dark.is_empty());
        assert_eq!(selected.rules.rig, None);
    }
    // Its own rig's value beats the global one.
    let _rules = RulesInForce::with(&tight, &[(own.as_str(), "Scope · Camera", &loose)]);
    let selected = select_for_light(&conn, &light).unwrap();
    assert_eq!(selected.dark.len(), 2);
    assert_eq!(
        selected.rules.rig.as_ref().map(|rig| rig.name.as_str()),
        Some("Scope · Camera")
    );
    assert_eq!(
        selected.rules.source(SettingKey::DarkTemperatureToleranceC),
        RuleSource::Rig
    );
    let explained = explain_calibration(&conn, &light).unwrap();
    assert!(explained.rules.rig_has_settings);
    assert_eq!(explained.rules.rig_uuid, own);
    // Back at the default, the rig's value is not a note.
    assert!(explained.rules.notes.is_empty());
}

#[test]
fn darks_off_for_a_rig_leaves_its_darks_out() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let conn = dark_library(&temp, &[light_at - 3600, light_at - 3540]);
    let light = test_light(&temp, light_at);
    let selected = select_for_light(&conn, &light).unwrap();
    assert_eq!(selected.dark.len(), 2);
    let default_hash = selection_hash(&selected, false);

    let _rules = RulesInForce::global(&[("use_darks", serde_json::json!(false))]);
    let selected = select_for_light(&conn, &light).unwrap();
    assert!(selected.dark.is_empty());
    assert!(!selected.library.dark, "lacking a dark is not a gap");
    assert!(selected.library.unused_dark, "but the library has some");
    assert_eq!(
        calibration_gap(&conn, &light, &selected, &Nights::fixed(0)).unwrap(),
        None
    );
    assert_ne!(selection_hash(&selected, false), default_hash);
    let explained = explain_calibration(&conn, &light).unwrap();
    let dark = explained
        .kinds
        .iter()
        .find(|kind| kind.kind == "dark")
        .unwrap();
    assert_eq!(dark.refused[0].reason, "darks are not used (set globally)");
    assert_eq!(dark.refused[0].frames, 2);
}

#[test]
fn a_wider_flat_session_pools_flats_shot_further_apart() {
    let flat = |id: i64, captured_at: i64| CalibrationFrame {
        id,
        frame_uuid: format!("f{id}"),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Flat,
        source_path: format!("/flat-{id}.fits").into(),
        source_fingerprint: "x".into(),
        captured_at: Some(captured_at),
        telescope: None,
        camera: None,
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
        rotation: None,
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    let hour = 3600;
    let now = 1_000_000_000_i64;
    // Two evenings of sky flats, 30 hours apart.
    let frames = vec![
        flat(1, now),
        flat(2, now + 600),
        flat(3, now - 30 * hour),
        flat(4, now - 30 * hour + 600),
    ];
    let rules_with = |hours: f64| {
        RuleBook::new(
            [("flat_session_hours".to_string(), serde_json::json!(hours))]
                .into_iter()
                .collect(),
            Default::default(),
        )
        .global()
    };
    let pooled =
        |rules: &Rules| coherent_master_subset(CalibrationKind::Flat, &frames, rules).len();
    assert_eq!(
        pooled(rules::defaults()),
        2,
        "the default 24 h keeps one evening"
    );
    assert_eq!(pooled(&rules_with(29.0)), 2, "below the gap");
    assert_eq!(pooled(&rules_with(30.0)), 4, "at the gap");
    assert_eq!(pooled(&rules_with(36.0)), 4, "past the gap");
    // A wider session takes part in the stack's key; the default does not.
    assert_eq!(rules::defaults().matching_digest(), None);
    assert!(rules_with(36.0).matching_digest().is_some());
}

#[test]
fn a_wider_rotation_still_keeps_one_masters_flats_within_two_degrees() {
    let flat = |id: i64, rotation: f64| CalibrationFrame {
        id,
        frame_uuid: format!("f{id}"),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Flat,
        source_path: format!("/flat-{id}.fits").into(),
        source_fingerprint: "x".into(),
        captured_at: Some(1_000_000_000 + id),
        telescope: None,
        camera: None,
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
        rotation: Some(rotation),
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    let frames = vec![flat(1, 10.0), flat(2, 10.5), flat(3, 14.0), flat(4, 14.5)];
    let wide = RuleBook::new(
        [(
            "rotation_tolerance_deg".to_string(),
            serde_json::json!(10.0),
        )]
        .into_iter()
        .collect(),
        Default::default(),
    )
    .global();
    // A light may take flats 10° off, but the integrator compares one
    // master's flats with its first at 2°: four degrees apart is two sets.
    let report = master_subset_report(CalibrationKind::Flat, &frames, &wide);
    assert_eq!(
        report.kept.iter().map(|frame| frame.id).collect::<Vec<_>>(),
        vec![1, 2]
    );
}
