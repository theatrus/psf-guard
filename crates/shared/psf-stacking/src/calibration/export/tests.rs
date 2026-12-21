//! Tests of the frames delivered with an export.

use super::*;
use crate::calibration::*;
use crate::test_support::write_test_fits;

#[test]
fn a_stale_twin_of_a_moved_file_does_not_double_a_master() {
    // Both rows exist (imported before and after the move); the stale
    // one resolves to the same file by name. The resolver keeps the file
    // once, preferring the row recorded at the real path.
    let temp = tempfile::tempdir().unwrap();
    let filed = temp.path().join("_Calibration").join("BIAS");
    std::fs::create_dir_all(&filed).unwrap();
    let name = "2026-08-25_21-15-28_R_-3.50_0.00s_0024.fits";
    write_test_fits(&filed.join(name), "BIAS", 100);
    let tree = crate::directory_tree::DirectoryTree::build(temp.path()).unwrap();

    let row = |id: i64, uuid: &str, path: PathBuf| CalibrationFrame {
        id,
        frame_uuid: uuid.into(),
        rig_uuid: "r".into(),
        kind: CalibrationKind::Bias,
        source_path: path,
        source_fingerprint: "x".into(),
        captured_at: Some(1_000),
        telescope: Some("Scope".into()),
        camera: Some("Camera".into()),
        width: Some(4),
        height: Some(4),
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
        camera_temp: Some(-10.0),
        filter: Some("Ha".into()),
        focal_length_mm: None,
        rotation: None,
        valid_direction: None,
        kept_out: None,
        source_verified: false,
    };
    let stale = row(
        69,
        "stale",
        temp.path().join("_Incoming").join("BIAS").join(name),
    );
    let real = row(74, "real", filed.join(name));
    let mut frames = vec![stale, real];
    let missing = verify_sources(&mut frames, Some(&tree), &mut calibration_file_matches);
    assert!(missing.is_empty(), "{missing:?}");
    assert_eq!(frames.len(), 1, "one file, one input");
    assert_eq!(
        frames[0].frame_uuid, "real",
        "the row recorded at the file wins"
    );
    assert!(frames[0].source_verified);

    // With only the stale row, the moved file is still found and used.
    let mut only_stale = vec![row(
        69,
        "stale",
        temp.path().join("_Incoming").join("BIAS").join(name),
    )];
    assert!(verify_sources(&mut only_stale, Some(&tree), &mut calibration_file_matches).is_empty());
    assert_eq!(only_stale.len(), 1);
    assert_eq!(only_stale[0].source_path, filed.join(name));
}

#[test]
fn stale_source_path_remaps_only_to_a_matching_calibration_file() {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original/bias.fits");
    std::fs::create_dir_all(original.parent().unwrap()).unwrap();
    write_test_fits(&original, "BIAS", 100);
    let original_meta = crate::frame_headers::read_frame_meta(&original);
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &[original_meta], Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    std::fs::remove_file(&original).unwrap();

    let wrong = temp.path().join("FLAT/bias.fits");
    let correct = temp.path().join("BIAS/bias.fits");
    std::fs::create_dir_all(wrong.parent().unwrap()).unwrap();
    std::fs::create_dir_all(correct.parent().unwrap()).unwrap();
    write_test_fits(&wrong, "FLAT", 1_000);
    write_test_fits(&correct, "BIAS", 100);
    let light = temp.path().join("light.fits");
    write_test_fits(&light, "LIGHT", 1_000);
    let tree = crate::directory_tree::DirectoryTree::build(temp.path()).unwrap();

    let light_meta = crate::frame_headers::read_frame_meta(&light);
    let mut selection = select_for_light(&conn, &light_meta).unwrap();
    assert_eq!(remap_missing_sources(&mut selection, Some(&tree)), 0);
    assert_eq!(selection.bias.len(), 1);
    assert_eq!(selection.bias[0].source_path, correct);
    assert!(selection.bias[0].source_verified);
}

// ---------- Tunable checks ----------
