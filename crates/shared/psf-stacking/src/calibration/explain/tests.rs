//! Tests of why a light got its masters.

use super::*;
use crate::calibration::report::external_master_notes;
use crate::calibration::tests::*;
use crate::calibration::*;
use crate::test_support::write_test_fits;

#[test]
fn a_light_is_told_why_each_frame_did_or_did_not_calibrate_it() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let day = 86_400i64;
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let mut metas = Vec::new();
    // Flats at the light's angle two days before, and at another angle
    // a week after.
    for (index, (at, rotation)) in [
        (light_at - 2 * day, 94.7),
        (light_at - 2 * day + 60, 94.7),
        (light_at + 7 * day, 120.0),
        (light_at + 7 * day + 60, 120.0),
    ]
    .into_iter()
    .enumerate()
    {
        let path = temp.path().join(format!("flat-{index}.fits"));
        write_test_fits(&path, "FLAT", 1_000 + index as i16);
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(at);
        meta.rotator_position = Some(rotation);
        metas.push(meta);
    }
    // Bias shot after a cleaning, for the lights after it.
    for index in 0..2 {
        let path = temp.path().join(format!("bias-{index}.fits"));
        write_test_fits(&path, "BIAS", 500 + index as i16);
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(light_at + day + index as i64);
        metas.push(meta);
    }
    let mut conn = Connection::open_in_memory().unwrap();
    let tx = conn.transaction().unwrap();
    import_calibration_frames(&tx, &metas, Some("profile")).unwrap();
    tx.commit().unwrap();
    let bias: Vec<String> = conn
        .prepare("SELECT frame_uuid FROM psf_guard_calibration_frame WHERE kind = 'bias'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    set_frames_validity(&conn, &bias, Some(ValidDirection::Forward)).unwrap();

    let mut light = test_light(&temp, light_at);
    light.rotator_position = Some(94.7);
    let explanation = explain_calibration(&conn, &light).unwrap();
    assert_eq!(explanation.light.rotator_deg, Some(94.7));
    assert_eq!(explanation.light.filter.as_deref(), Some("Ha"));
    let kind = |name: &str| {
        explanation
            .kinds
            .iter()
            .find(|kind| kind.kind == name)
            .unwrap()
    };
    let night = |at: i64| night_of(at, 12 * 3600);

    let flat = kind("flat");
    assert_eq!(
        flat.used,
        vec![NightFrames {
            night: night(light_at - 2 * day),
            frames: 2,
            temp_min_c: Some(-10.0),
            temp_max_c: Some(-10.0),
        }]
    );
    assert_eq!(
        flat.master,
        FrameSpan {
            frames: 2,
            temp_min_c: Some(-10.0),
            temp_max_c: Some(-10.0),
            first_night: Some(night(light_at - 2 * day)),
            last_night: Some(night(light_at - 2 * day)),
            nights: 1,
        }
    );
    assert_eq!(flat.refused.len(), 1, "{:?}", flat.refused);
    assert_eq!(flat.refused[0].night, night(light_at + 7 * day));
    assert_eq!(flat.refused[0].frames, 2);
    assert!(
        flat.refused[0].reason.contains("rotation"),
        "{}",
        flat.refused[0].reason
    );

    let bias = kind("bias");
    assert!(bias.used.is_empty());
    assert_eq!(
        bias.refused,
        vec![RefusedFrames {
            night: night(light_at + day),
            frames: 2,
            reason: "marked for lights after it".into(),
        }]
    );
}

#[test]
fn a_flat_refused_for_its_angle_is_named_with_how_far_off_it_is() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let light_at = 1_790_000_000i64;
    let temp = tempfile::tempdir().unwrap();
    let mut metas = Vec::new();
    for (index, rotation) in [94.7, 94.7, 120.0].iter().enumerate() {
        let path = temp.path().join(format!("flat-{index}.fits"));
        write_test_fits(&path, "FLAT", 1_000 + index as i16);
        let mut meta = crate::frame_headers::read_frame_meta(&path);
        meta.timestamp = Some(light_at - 2 * 86_400 + index as i64);
        meta.rotator_position = Some(*rotation);
        metas.push(meta);
    }
    // A WBPP master flat for the same filter, at another angle.
    let master_path = temp.path().join("masterFlat_Ha.fits");
    write_pixinsight_master(&master_path, "Master Flat", 1.0, Some("Ha"));
    let mut master = crate::frame_headers::read_frame_meta(&master_path);
    master.rotator_position = Some(200.0);
    metas.push(master);
    let mut conn = Connection::open_in_memory().unwrap();
    let tx = conn.transaction().unwrap();
    import_calibration_frames(&tx, &metas, Some("profile")).unwrap();
    tx.commit().unwrap();

    let mut light = test_light(&temp, light_at);
    light.rotator_position = Some(92.6);
    let selected = select_for_light(&conn, &light).unwrap();
    assert!(selected.flat.is_empty());
    let flats = query_kind(&conn, CalibrationKind::Flat).unwrap();
    let miss =
        flat_near_miss_in(&flats, &light, &Nights::fixed(12 * 3600), &global_rules()).unwrap();
    assert_eq!(miss.flat_rotation_deg, 94.7);
    assert!((miss.off_by_deg - 2.1).abs() < 1e-9, "{}", miss.off_by_deg);
    assert_eq!(miss.frames, 2);
    assert_eq!(miss.filter.as_deref(), Some("Ha"));

    let notes = external_master_notes(&conn, &light, &selected).unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].kind, "flat");
    assert_eq!(notes[0].file, "masterFlat_Ha.fits");
    assert!(!notes[0].matches && !notes[0].used);
    assert!(
        notes[0].reason.as_deref().unwrap().contains("rotation"),
        "{:?}",
        notes[0].reason
    );

    // A light at the flats' angle takes them, and has no near miss.
    light.rotator_position = Some(94.0);
    assert_eq!(select_for_light(&conn, &light).unwrap().flat.len(), 2);
}
