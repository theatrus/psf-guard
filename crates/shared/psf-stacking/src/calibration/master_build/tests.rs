//! Tests of building one master: adoption, flat masking and flat-set stability.

use super::*;
use crate::calibration::masters::{resolve_or_build_masters_pinned, CalibrationBuildSettings};
use crate::calibration::tests::*;
use crate::calibration::*;
use crate::test_support::write_test_fits;

#[test]
fn a_pixinsight_master_dark_is_adopted_on_the_right_scale() {
    let _policy = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    configure_external_master_policy(None);
    let temp = tempfile::tempdir().unwrap();
    let master_path = temp.path().join("masterDark_BIN-1_EXPOSURE-300.00s.fits");
    write_pixinsight_master(&master_path, "Master Dark", 0.02, None);
    let light_path = temp.path().join("light.fits");
    write_test_fits(&light_path, "LIGHT", 1_100);

    let meta = crate::frame_headers::read_frame_meta(&master_path);
    assert!(
        meta.processed,
        "IMAGETYP 'Master Dark' marks a processing output"
    );
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        let outcome = import_calibration_frames(&tx, &[meta], Some("profile")).unwrap();
        assert_eq!(outcome.dark, 1);
        tx.commit().unwrap();
    }
    let light = crate::frame_headers::read_frame_meta(&light_path);
    let selection = select_for_light(&conn, &light).unwrap();
    assert_eq!(
        selection.dark.len(),
        1,
        "the master matches despite its missing settings"
    );
    assert!(selection.dark[0].is_master);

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
    assert!(
        !masters.is_empty(),
        "the stack calibrates with the adopted dark"
    );
    let label = applied.dark_master.as_deref().expect("dark master applied");
    assert!(
        label.starts_with("dark-"),
        "adopted into the master cache: {label}"
    );
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("Used masters built by other software")
            && warning.contains("masterDark_BIN-1_EXPOSURE-300.00s.fits")
            && warning.contains("temperature, gain, offset")
            && warning.contains("16-bit scale"),
        "the report says what was used and what it took on trust: {warning}"
    );

    // The cached copy carries the normalized samples on the 16-bit scale:
    // 0.02 of full well is ~1311 ADU, not 0.02 ADU.
    let copy =
        crate::image_io::open_linear_frame(cache.join("calibration-masters").join(label)).unwrap();
    let sample = copy.image.data[0];
    assert!((sample - 0.02 * 65535.0).abs() < 0.5, "got {sample}");
    copy.validate_master_kind("DARK").unwrap();

    // Seiza holds the loaded copy to the same rule: the light records
    // CCD-TEMP and the master does not, which is no disagreement. Before
    // seiza-stacking 0.25 this refused the light, so the stack ran raw.
    let light_frame = crate::image_io::open_linear_frame(&light_path).unwrap();
    masters.validate_light_frame(&light_frame).unwrap();

    // Its provenance is recorded like any master, pointing at the file.
    let recorded: (i64, String) = conn
        .query_row(
            "SELECT source_count, statistics_json FROM psf_guard_calibration_master",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(recorded.0, 1);
    assert!(recorded.1.contains("\"external\":true"));
}

#[test]
fn an_external_xisf_bias_with_a_blank_filter_is_adopted() {
    let _policy = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    configure_external_master_policy(None);
    for filter_value in ["", "   ", "''", "'   '"] {
        let temp = tempfile::tempdir().unwrap();
        let master_path = temp.path().join("masterBias.xisf");
        write_pixinsight_xisf_bias(&master_path, filter_value);
        let expected_filter = if filter_value.starts_with('\'') {
            HeaderValue::String(String::new())
        } else {
            HeaderValue::Raw(String::new())
        };
        assert_external_bias_is_adopted(&master_path, temp.path(), expected_filter);
    }
}

#[test]
fn an_external_fits_bias_with_an_undefined_filter_is_adopted() {
    let _policy = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    configure_external_master_policy(None);
    let temp = tempfile::tempdir().unwrap();
    let master_path = temp.path().join("masterBias.fits");
    write_pixinsight_master(&master_path, "Master Bias", 0.01, None);
    replace_test_fits_filter(
        &master_path,
        "FILTER  =                      / no filter for bias",
    );
    assert_external_bias_is_adopted(&master_path, temp.path(), HeaderValue::Raw(String::new()));
}

fn assert_external_bias_is_adopted(
    master_path: &Path,
    directory: &Path,
    expected_filter: HeaderValue,
) {
    let original_bytes = std::fs::read(master_path).unwrap();
    let source_filter = crate::image_io::open_linear_frame(master_path)
        .unwrap()
        .headers
        .into_iter()
        .find_map(|(key, value)| (key == "FILTER").then_some(value))
        .unwrap();
    assert_eq!(source_filter, expected_filter);
    let light_path = directory.join("light.fits");
    write_test_fits(&light_path, "LIGHT", 1_100);
    let meta = crate::frame_headers::read_frame_meta(master_path);
    assert!(meta.readable);
    assert!(meta.processed);
    assert!(meta
        .filter
        .as_deref()
        .is_none_or(|value| value.trim().is_empty()));
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        let outcome = import_calibration_frames(&tx, &[meta], Some("profile")).unwrap();
        assert_eq!(outcome.bias, 1);
        tx.commit().unwrap();
    }
    let light = crate::frame_headers::read_frame_meta(&light_path);
    let selection = select_for_light(&conn, &light).unwrap();
    assert_eq!(selection.bias.len(), 1);
    assert!(selection.bias[0].is_master);
    let cache = directory.join("cache");
    let (masters, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    let label = applied
        .bias_master
        .as_deref()
        .unwrap_or_else(|| panic!("blank FILTER must not disable bias calibration: {applied:?}"));
    assert_eq!(applied.state, "applied");
    let copy =
        crate::image_io::open_linear_frame(cache.join("calibration-masters").join(label)).unwrap();
    copy.validate_master_kind("BIAS").unwrap();
    assert!(copy
        .image
        .data
        .iter()
        .all(|sample| (*sample - 0.01 * 65_535.0).abs() < 0.001));
    let source_name = master_path.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        copy.headers
            .iter()
            .find_map(|(key, value)| (key == "FILTER").then_some(value)),
        Some(&source_filter)
    );
    assert_eq!(
        copy.headers
            .iter()
            .find_map(|(key, value)| (key == "PSFGSRC").then_some(value)),
        Some(&HeaderValue::String(source_name.to_string()))
    );
    let (source_count, source_uuids, statistics): (i64, String, String) = conn
        .query_row(
            "SELECT source_count, source_frame_uuids, statistics_json
                 FROM psf_guard_calibration_master",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(source_count, 1);
    assert_eq!(
        serde_json::from_str::<Vec<String>>(&source_uuids).unwrap(),
        vec![selection.bias[0].frame_uuid.clone()]
    );
    let statistics: serde_json::Value = serde_json::from_str(&statistics).unwrap();
    assert_eq!(statistics["external"], true);
    assert_eq!(statistics["source"], source_name);

    let mut calibrated = crate::image_io::open_linear_frame(&light_path).unwrap();
    masters
        .apply(
            &mut calibrated.image,
            calibrated.exposure_seconds,
            calibrated.bayer,
        )
        .unwrap();
    let expected = 1_100.0 - 0.01 * 65_535.0;
    assert!(calibrated
        .image
        .data
        .iter()
        .all(|sample| (*sample - expected).abs() < 0.001));
    assert_eq!(std::fs::read(master_path).unwrap(), original_bytes);
}

#[test]
fn raw_bias_frames_with_an_undefined_filter_build_a_master() {
    let temp = tempfile::tempdir().unwrap();
    let mut sources = Vec::new();
    let mut original_bytes = Vec::new();
    let mut metadata = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("bias-{index}.fits"));
        write_test_fits(&path, "BIAS", 100 + index * 2);
        replace_test_fits_filter(&path, "FILTER  =                      / no filter for bias");
        metadata.push(crate::frame_headers::read_frame_meta(&path));
        original_bytes.push(std::fs::read(&path).unwrap());
        sources.push(path);
    }
    let light_path = temp.path().join("light.fits");
    write_test_fits(&light_path, "LIGHT", 1_100);
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        let outcome = import_calibration_frames(&tx, &metadata, Some("profile")).unwrap();
        assert_eq!(outcome.bias, 2);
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
    let label = applied.bias_master.as_deref().unwrap_or_else(|| {
        panic!("blank FILTER must not prevent a bias master build: {applied:?}")
    });
    let copy =
        crate::image_io::open_linear_frame(cache.join("calibration-masters").join(label)).unwrap();
    copy.validate_master_kind("BIAS").unwrap();
    assert!(copy.image.data.iter().all(|sample| *sample == 101.0));
    let mut calibrated = crate::image_io::open_linear_frame(&light_path).unwrap();
    masters
        .apply(
            &mut calibrated.image,
            calibrated.exposure_seconds,
            calibrated.bayer,
        )
        .unwrap();
    assert!(calibrated.image.data.iter().all(|sample| *sample == 999.0));
    for (path, original) in sources.iter().zip(original_bytes) {
        assert_eq!(std::fs::read(path).unwrap(), original);
    }
}

fn replace_test_fits_filter(path: &Path, filter_card: &str) {
    let mut bytes = std::fs::read(path).unwrap();
    let card = bytes[..2880]
        .as_chunks_mut::<80>()
        .0
        .iter_mut()
        .find(|card| card.starts_with(b"FILTER  ="))
        .unwrap();
    card.fill(b' ');
    card[..filter_card.len()].copy_from_slice(filter_card.as_bytes());
    std::fs::write(path, bytes).unwrap();
}

fn write_pixinsight_xisf_bias(path: &Path, filter_value: &str) {
    // Construct the PixInsight-shaped input independently of Seiza's output
    // writer, including undefined values for filterless calibration frames.
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<xisf version="1.0" xmlns="http://www.pixinsight.com/xisf">
<Image geometry="4:4:1" sampleFormat="Float32" bounds="0:1" colorSpace="Gray" pixelStorage="Planar" location="attachment:4096:64">
<FITSKeyword name="IMAGETYP" value="'Master Bias'"/>
<FITSKeyword name="FILTER" value="{filter_value}" comment="Filter name"/>
<FITSKeyword name="EXPTIME" value="0"/>
<FITSKeyword name="XBINNING" value="1"/>
<FITSKeyword name="YBINNING" value="1"/>
<FITSKeyword name="INSTRUME" value="'Camera'"/>
<FITSKeyword name="TELESCOP" value="'Scope'"/>
</Image></xisf>"#
    );
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"XISF0100");
    bytes.extend_from_slice(&(xml.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(xml.as_bytes());
    assert!(bytes.len() <= 4096);
    bytes.resize(4096, 0);
    for _ in 0..16 {
        bytes.extend_from_slice(&0.01_f32.to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn a_dark_used_anyway_goes_into_its_master() {
    // Three steady darks and one that caught dawn. Before grading, the
    // integrator's own screen leaves the bright one out and the master
    // records only the three it combined. Once graded, a person's Use
    // anyway must put it back: no screen overrules that choice.
    let temp = tempfile::tempdir().unwrap();
    let mut meta = Vec::new();
    for (index, value) in [503.0, 503.0, 503.0, 900.0].into_iter().enumerate() {
        let path = temp.path().join(format!("dark-{index}.fits"));
        quality::tests::write_frame(&path, "DARK", (64, 64), "2026-09-10T10:00:00", |x, y| {
            value + 5.0 * quality::tests::noise(x, y, index as u64)
        });
        meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    let light_path = temp.path().join("light.fits");
    quality::tests::write_frame(
        &light_path,
        "LIGHT",
        (64, 64),
        "2026-09-11T03:00:00",
        |_, _| 1_100.0,
    );
    let mut conn = Connection::open(temp.path().join("catalog.sqlite")).unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let uuid_of = |name: &str| -> String {
        conn.query_row(
            "SELECT frame_uuid FROM psf_guard_calibration_frame WHERE source_path LIKE ?1",
            [format!("%{name}")],
            |row| row.get(0),
        )
        .unwrap()
    };
    let leaked = uuid_of("dark-3.fits");
    let mut every: Vec<String> = (0..4)
        .map(|index| uuid_of(&format!("dark-{index}.fits")))
        .collect();
    every.sort();
    let recorded = |master: &str| -> (i64, Vec<String>, usize) {
        let (count, uuids, statistics): (i64, String, String) = conn
            .query_row(
                "SELECT source_count, source_frame_uuids, statistics_json
                     FROM psf_guard_calibration_master WHERE cache_path LIKE ?1",
                [format!("%{master}")],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        let mut uuids: Vec<String> = serde_json::from_str(&uuids).unwrap();
        uuids.sort();
        let statistics: serde_json::Value = serde_json::from_str(&statistics).unwrap();
        let inputs = statistics["input_statistics"].as_array().unwrap().len();
        (count, uuids, inputs)
    };
    let cache = temp.path().join("cache");
    let build = || {
        resolve_or_build_masters(
            &conn,
            &cache,
            std::slice::from_ref(&light_path),
            None,
            None,
            CalibrationMode::Auto,
        )
        .unwrap()
        .1
    };

    let screened = build();
    assert_eq!(screened.dark_frames, 4, "nothing graded keeps any out");
    assert!(
        screened
            .warning
            .as_deref()
            .is_some_and(|warning| warning.contains("caught stray light")),
        "{:?}",
        screened.warning
    );
    let (count, uuids, inputs) = recorded(screened.dark_master.as_deref().unwrap());
    assert_eq!(count, 3, "the record holds what the integrator combined");
    assert_eq!(inputs, 3);
    assert!(!uuids.contains(&leaked));

    let (_, graded) = quality::measure_and_grade(&conn).unwrap();
    assert_eq!(graded.poor, 1);
    assert_eq!(
        quality::set_overrides(
            &conn,
            std::slice::from_ref(&leaked),
            Some(QualityOverride::Use)
        )
        .unwrap(),
        1
    );
    let used = build();
    assert_eq!(used.dark_frames, 4);
    assert!(
        used.warning
            .as_deref()
            .is_none_or(|warning| !warning.contains("stray light")),
        "{:?}",
        used.warning
    );
    let master = used.dark_master.as_deref().unwrap();
    assert_ne!(Some(master), screened.dark_master.as_deref());
    let (count, uuids, inputs) = recorded(master);
    assert_eq!(count, 4, "the dark used anyway is in the master");
    assert_eq!(inputs, 4);
    assert_eq!(uuids, every);
}

#[test]
fn sky_flat_masters_reject_overlapping_stars_and_keep_sensor_response() {
    let temp = tempfile::tempdir().unwrap();
    let (width, height) = (96, 64);
    let response = |x: usize, y: usize| {
        if x < 8 || x >= width - 8 {
            0.8
        } else if (76..88).contains(&x) && (40..52).contains(&y) {
            0.5
        } else {
            1.0
        }
    };
    let mut calibration_meta = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("bias-{index}.fits"));
        write_gradient_fits(&path, "BIAS", width, height, "Camera", 10, |_, _| 100.0);
        calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    for index in 0..8 {
        let path = temp.path().join(format!("sky-flat-{index}.fits"));
        let sky = 1_000.0 + index as f64 * 500.0;
        let star_left = 10 + index * 6;
        write_gradient_fits(&path, "FLAT", width, height, "Camera", 10, |x, y| {
            let star = if (star_left..star_left + 9).contains(&x) && (14..23).contains(&y) {
                1.0
            } else {
                0.0
            };
            100.0 + sky * (response(x, y) + star)
        });
        calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    let light_path = temp.path().join("light.fits");
    write_gradient_fits(&light_path, "LIGHT", width, height, "Camera", 10, |x, y| {
        100.0 + 1_000.0 * response(x, y)
    });
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let cache = temp.path().join("cache");
    let (_, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(applied.flat_master.is_some(), "{:?}", applied.warning);
    let (path, statistics): (String, String) = conn
        .query_row(
            "SELECT cache_path, statistics_json FROM psf_guard_calibration_master WHERE kind = 'flat'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let master = crate::image_io::open_linear_frame(Path::new(&path)).unwrap();
    // Broad overlapping star images survive a pixel-scale impulse filter.
    for (x, y) in [(17, 18), (23, 18), (29, 18), (3, 32), (82, 46), (50, 40)] {
        let actual = master.image.data[y * width + x];
        assert!(
            (f64::from(actual) - response(x, y)).abs() < 0.001,
            "flat response at ({x}, {y}): expected {}, got {actual}",
            response(x, y),
        );
    }
    let statistics: serde_json::Value = serde_json::from_str(&statistics).unwrap();
    assert_eq!(statistics["rejection_method"], "MEDIAN_MAD");
    assert!(statistics["rejected_samples"].as_u64().unwrap() > 0);
    assert_eq!(statistics["fallback_pixels"], 0);
    assert_eq!(
        statistics["accepted_samples"].as_u64().unwrap()
            + statistics["rejected_samples"].as_u64().unwrap(),
        (8 * width * height) as u64,
    );
    let (_, reused) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert_eq!(applied.flat_master, reused.flat_master);
    assert_eq!(applied.masters_signature, reused.masters_signature);
}

fn masked_sky_flat_fixture(root: &Path, positions: &[(usize, usize)]) -> (Connection, PathBuf) {
    let (width, height) = (160, 128);
    let mut metadata = Vec::new();
    for index in 0..2 {
        let path = root.join(format!("bias-{index}.fits"));
        write_gradient_fits(&path, "BIAS", width, height, "Camera", 10, |_, _| 100.0);
        metadata.push(crate::frame_headers::read_frame_meta(&path));
    }
    for (index, &(star_x, star_y)) in positions.iter().enumerate() {
        let path = root.join(format!("flat-{index}.fits"));
        let sky = 10_000.0 + index as f64 * 250.0;
        write_gradient_fits(&path, "FLAT", width, height, "Camera", 10, |x, y| {
            let distance = (x as f64 - star_x as f64).powi(2) + (y as f64 - star_y as f64).powi(2);
            let star = 0.8 * (-distance / 8.0).exp();
            let response = if x < 12 {
                0.8
            } else if (120..140).contains(&x) && (95..110).contains(&y) {
                0.6
            } else {
                1.0
            };
            100.0 + sky * (response + star)
        });
        metadata.push(crate::frame_headers::read_frame_meta(&path));
    }
    let light = root.join("light.fits");
    write_gradient_fits(&light, "LIGHT", width, height, "Camera", 10, |_, _| 1_100.0);
    let mut conn = Connection::open_in_memory().unwrap();
    let tx = conn.transaction().unwrap();
    import_calibration_frames(&tx, &metadata, Some("profile")).unwrap();
    tx.commit().unwrap();
    (conn, light)
}

fn resolve_masked_fixture(
    conn: &Connection,
    cache: &Path,
    light: &Path,
    enabled: bool,
) -> AppliedCalibration {
    resolve_or_build_masters_pinned(
        conn,
        cache,
        &[light.to_path_buf()],
        None,
        None,
        CalibrationMode::Auto,
        CalibrationBuildSettings {
            flat_star_masking: enabled,
            ..Default::default()
        },
    )
    .unwrap()
    .1
}

#[test]
fn native_flat_masks_rekey_masters_remove_majority_stars_and_preserve_response() {
    let temp = tempfile::tempdir().unwrap();
    let mut positions = vec![(40, 45); 6];
    positions.extend([(100, 55); 4]);
    let (conn, light) = masked_sky_flat_fixture(temp.path(), &positions);
    let cache = temp.path().join("cache");
    let unmasked = resolve_masked_fixture(&conn, &cache, &light, false);
    let masked = resolve_masked_fixture(&conn, &cache, &light, true);
    assert!(masked.flat_master.is_some(), "{:?}", masked.warning);
    assert_eq!(masked.bias_master, unmasked.bias_master);
    assert_ne!(masked.flat_master, unmasked.flat_master);
    assert_ne!(masked.fingerprint, unmasked.fingerprint);
    assert_ne!(masked.masters_signature, unmasked.masters_signature);
    let path = cache
        .join("calibration-masters")
        .join(masked.flat_master.as_ref().unwrap());
    let master = crate::image_io::open_linear_frame(&path).unwrap();
    for (x, y, expected) in [(40, 45, 1.0), (100, 55, 1.0), (4, 64, 0.8), (130, 102, 0.6)] {
        assert!(
            (master.image.data[y * 160 + x] - expected).abs() < 0.001,
            "response at {x},{y}: {} != {expected}",
            master.image.data[y * 160 + x],
        );
    }
    let statistics = cached_flat_masking_statistics(&conn, &path)
        .unwrap()
        .unwrap();
    assert!(statistics.masked_samples > 0);
    assert!(statistics.masked_pixels > 0);
    assert!(statistics.minimum_clean_samples >= 2);
    let cached = resolve_masked_fixture(&conn, &cache, &light, true);
    assert_eq!(cached.flat_master, masked.flat_master);
    assert_eq!(cached.warning, masked.warning);
    let restored = resolve_masked_fixture(&conn, &cache, &light, false);
    assert_eq!(restored.flat_master, unmasked.flat_master);
}

#[test]
fn native_flat_mask_coverage_failure_is_visible_and_does_not_record_a_master() {
    let temp = tempfile::tempdir().unwrap();
    let (conn, light) = masked_sky_flat_fixture(temp.path(), &[(40, 45); 6]);
    let cache = temp.path().join("cache");
    let applied = resolve_masked_fixture(&conn, &cache, &light, true);
    assert!(applied.bias_master.is_some());
    assert!(applied.flat_master.is_none());
    let warning = applied
        .warning
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    assert!(warning.contains("coverage"), "{warning}");
    assert!(warning.contains("flat"), "{warning}");
    let recorded: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM psf_guard_calibration_master WHERE kind = 'flat'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded, 0);
    assert!(cache
        .join("calibration-masters")
        .read_dir()
        .unwrap()
        .all(|entry| {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            !name.starts_with("flat-") && !name.starts_with("seiza-flat-")
        }));
}

#[test]
fn native_flat_mask_low_coverage_warning_survives_cache_reuse() {
    let temp = tempfile::tempdir().unwrap();
    let (conn, light) =
        masked_sky_flat_fixture(temp.path(), &[(40, 45), (40, 45), (100, 55), (100, 55)]);
    let cache = temp.path().join("cache");
    let applied = resolve_masked_fixture(&conn, &cache, &light, true);
    assert!(applied.flat_master.is_some(), "{:?}", applied.warning);
    assert!(applied
        .warning
        .as_deref()
        .unwrap_or_default()
        .contains("only two"));
    let reused = resolve_masked_fixture(&conn, &cache, &light, true);
    assert_eq!(reused.warning, applied.warning);
    assert_eq!(reused.flat_master, applied.flat_master);

    for invalid_statistics in ["{}", "not-json"] {
        conn.execute(
            "UPDATE psf_guard_calibration_master SET statistics_json = ?1 WHERE kind = 'flat'",
            [invalid_statistics],
        )
        .unwrap();
        let rebuilt = resolve_masked_fixture(&conn, &cache, &light, true);
        assert_eq!(rebuilt.flat_master, applied.flat_master);
        assert_eq!(rebuilt.warning, applied.warning);
    }
}

#[test]
fn native_flat_mask_diagnostics_distinguish_coverage_from_saturation() {
    let mut statistics = seiza_stacking::FlatStarMaskingStatistics {
        options: seiza_stacking::FlatStarMaskingOptions::default(),
        masked_samples: 20,
        masked_pixels: 10,
        minimum_clean_samples: 4,
        maximum_clean_samples: 10,
        low_coverage_samples: 0,
        unmasked_saturation_samples: 0,
        unknown_saturation_inputs: 0,
    };
    assert!(flat_masking_warning(&statistics).is_none());
    statistics.unmasked_saturation_samples = 8;
    statistics.unknown_saturation_inputs = 3;
    let warning = flat_masking_warning(&statistics).unwrap();
    assert!(warning.contains("8 isolated clipped"), "{warning}");
    assert!(
        warning.contains("3 input(s) had no known clipping ceiling"),
        "{warning}"
    );
    assert!(!warning.contains("only two"), "{warning}");
}

#[test]
fn flat_masters_suppress_a_defective_pixel_the_flats_share() {
    // A hot pixel repeats identically in every flat, survives the
    // across-frame clipping, and would divide every light forever. The
    // spatial pass in the master build must take it out.
    const SIZE: usize = 64;
    let temp = tempfile::tempdir().unwrap();
    let hot = 31 * SIZE + 17;
    let vignette = |x: usize| 0.7 + 0.6 * x as f64 / (SIZE - 1) as f64;
    let mut calibration_meta = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("bias-{index}.fits"));
        write_gradient_fits(&path, "BIAS", SIZE, SIZE, "Camera", 30, |x, y| {
            100.0 + ((x * 31 + y * 17 + index) % 13) as f64 / 13.0
        });
        calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    for index in 0..2 {
        let path = temp.path().join(format!("flat-{index}.fits"));
        write_gradient_fits(&path, "FLAT", SIZE, SIZE, "Camera", 30, move |x, y| {
            if y * SIZE + x == hot {
                30_000.0
            } else {
                100.0 + 20_000.0 * vignette(x) + ((x * 7 + y * 3 + index) % 11) as f64
            }
        });
        calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    let light_path = temp.path().join("light.fits");
    write_gradient_fits(&light_path, "LIGHT", SIZE, SIZE, "Camera", 30, |x, _| {
        400.0 + 100.0 * vignette(x)
    });

    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let cache = temp.path().join("cache");
    let (_, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    let label = applied.flat_master.expect("a flat master");
    let master =
        crate::image_io::open_linear_frame(cache.join("calibration-masters").join(label)).unwrap();
    let value = master.image.data[hot];
    let neighbor = master.image.data[hot + 2];
    assert!(
        (value - neighbor).abs() < 0.05,
        "the defect must sit on the smooth response: {value} vs neighbor {neighbor}"
    );
    assert!(
        applied
            .warning
            .as_deref()
            .is_none_or(|warning| !warning.contains("disagree") && !warning.contains("Left out")),
        "a set that agrees with itself draws no stability note: {:?}",
        applied.warning
    );
}

/// The master's response at the spot relative to the same column outside
/// it, so the vignette cancels.
fn spot_response(cache: &Path, label: &str) -> f32 {
    let master =
        crate::image_io::open_linear_frame(cache.join("calibration-masters").join(label)).unwrap();
    master.image.data[34 * 64 + 24] / master.image.data[45 * 64 + 24]
}

/// Flat masters that can be served: a set-aside one keeps its record
/// as a memo but is not counted.
fn flat_master_count(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT count(*) FROM psf_guard_calibration_master WHERE kind = 'flat'
             AND json_extract(statistics_json, '$.flat_stability.superseded') IS NOT 1",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

/// How many flat sets under `cache` have been read back and checked.
fn stability_checks(cache: &Path) -> usize {
    FLAT_STABILITY_CHECKED
        .lock()
        .unwrap()
        .iter()
        .filter(|path| path.starts_with(cache))
        .count()
}

#[test]
fn stars_left_in_a_sky_flat_master_are_not_dew() {
    // Tracked sky flats: each frame has a star somewhere else, and the
    // master kept one that rejection missed. Only dips are dust or
    // dew; a bright blob the frames do not share must not mark the set
    // unstable.
    let temp = tempfile::tempdir().unwrap();
    let (width, height) = (64usize, 64usize);
    let star = |x: usize, y: usize, cx: usize, cy: usize| {
        let d2 = (x as f64 - cx as f64).powi(2) + (y as f64 - cy as f64).powi(2);
        8_000.0 * (-d2 / 16.0).exp()
    };
    let frames: Vec<CalibrationFrame> = (0..5)
        .map(|index| {
            let path = temp.path().join(format!("sky-{index}.fits"));
            let (cx, cy) = (10 + 10 * index, 50 - 8 * index);
            test_frames::write_frame(
                &path,
                "FLAT",
                (width, height),
                "2026-09-10T14:00:00",
                |x, y| {
                    30_000.0 + star(x, y, cx, cy) + 20.0 * test_frames::noise(x, y, index as u64)
                },
            );
            CalibrationFrame {
                id: index as i64,
                frame_uuid: format!("sky-{index}"),
                rig_uuid: "r".into(),
                kind: CalibrationKind::Flat,
                source_path: path,
                source_fingerprint: "x".into(),
                captured_at: Some(1_000_000_000 + index as i64),
                telescope: None,
                camera: None,
                width: Some(width as i64),
                height: Some(height as i64),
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
                exposure_s: Some(2.0),
                camera_temp: Some(-10.0),
                filter: Some("Ha".into()),
                focal_length_mm: None,
                rotation: None,
                valid_direction: None,
                kept_out: None,
                source_verified: false,
            }
        })
        .collect();
    let master = seiza_stacking::LinearImage {
        width,
        height,
        channels: 1,
        data: (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| (30_000.0 + star(x, y, 54, 54)) as f32)
            .collect(),
    };
    let stability = flat_set_stability(&frames, &[], &master, None, None);
    assert_eq!(stability.feature_pixels, 0);
    assert!(stability.disagreement.iter().all(|&count| count == 0));
}

#[test]
fn an_unstable_flat_set_gives_way_to_the_next_one() {
    // Six flats shot while a droplet dried off the sensor window: the
    // spot reads 10% of its surround in the first frame and 85% in the
    // last. The median keeps a middling copy that matches no frame. With
    // four clean flats from three nights earlier on offer, those must be
    // used instead, and the card must say so.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, light) =
        spotted_flat_library(&temp, 6, |index| 0.10 + 0.15 * index as f64, 4);
    let (_, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    let label = applied.flat_master.expect("a flat master");
    let response = spot_response(&cache, &label);
    assert!(
        (response - 1.0).abs() < 0.05,
        "the master must come from the clean set; spot response {response}"
    );
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("6 Ha flats") && warning.contains("disagree with each other"),
        "the card must say the nearest set was passed over: {warning}"
    );
    assert!(
        warning.contains("used 4 Ha flats") && warning.contains("instead"),
        "the card must say what was used: {warning}"
    );
    assert_eq!(
        flat_master_count(&conn),
        1,
        "the set-aside master must not be served again"
    );
    // The same selection again: the judgement is remembered, so no flat
    // is read back and the same master and note come out.
    let checks = stability_checks(&cache);
    let (_, again) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert_eq!(again.flat_master.as_deref(), Some(label.as_str()));
    assert!(
        again
            .warning
            .as_deref()
            .unwrap_or_default()
            .contains("instead"),
        "the note repeats: {:?}",
        again.warning
    );
    assert_eq!(
        stability_checks(&cache),
        checks,
        "a remembered judgement must not read the flats again"
    );
}

#[test]
fn an_unstable_set_never_gives_way_to_flats_from_across_a_change() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, light) =
        spotted_library_after_a_change(&temp, |index| 0.10 + 0.15 * index as f64);
    let meta = crate::frame_headers::read_frame_meta(&light);
    let selected = select_for_light(&conn, &meta).unwrap();
    // The clean flats stay listed, for the stack's key, but held back.
    assert_eq!(selected.flat.len(), 10, "{:?}", selected.flat_basis);
    assert_eq!(selected.flat_held_back.len(), 4);
    let (_, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    let label = applied.flat_master.expect("a flat master");
    let response = spot_response(&cache, &label);
    assert!(
        response < 0.9,
        "the wet set must serve, not the clean one from before the dust; spot response {response}"
    );
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(!warning.contains("instead"), "{warning}");
}

#[test]
fn a_spot_that_drifts_slowly_still_marks_the_set_unstable() {
    // The spot deepens gently: 60% of its surround in the first frame,
    // 100% in the last. Only the frames at either end sit far from the
    // median; the ones beside it are within a tenth. Judged at half the
    // feature depth they still disagree, so the set is unstable rather
    // than trimmed to a master with a shallow spot.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, light) = spotted_flat_library(&temp, 5, |index| 0.6 + 0.1 * index as f64, 0);
    let (_, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("unstable flat set"),
        "a slow drift must not pass as a trimmed set: {warning}"
    );
}

#[test]
fn a_few_flats_that_disagree_with_the_set_are_left_out() {
    // Four flats share a spot at half response and two show none: the
    // spot appeared or cleared partway through the run. The four that
    // agree make the master, the two are left out, and the card says so.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, light) =
        spotted_flat_library(&temp, 6, |index| if index < 4 { 0.5 } else { 1.0 }, 0);
    let (_, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    let label = applied.flat_master.expect("a flat master");
    let response = spot_response(&cache, &label);
    assert!(
        (response - 0.5).abs() < 0.05,
        "the master must keep the feature the majority shows; spot response {response}"
    );
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("Left out 2 of 6 flats that disagreed"),
        "the card must say which frames were left out: {warning}"
    );
    assert_eq!(
        flat_master_count(&conn),
        1,
        "the first attempt must be set aside"
    );
}

#[test]
fn a_stop_during_a_flat_retry_publishes_nothing_and_leaves_no_file() {
    // The six flats disagree, so the build tries again with the four that
    // agree. A stop that lands in that retry must not fall back to the
    // first master: nothing is recorded and no staged file stays behind.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, light) =
        spotted_flat_library(&temp, 6, |index| if index < 4 { 0.5 } else { 1.0 }, 0);
    let stop = crate::concurrency::Stop::new();
    let watch = MasterBuildWatch {
        report: Some({
            let stop = stop.clone();
            std::sync::Arc::new(move |progress: MasterBuildProgress| {
                if progress.kind == CalibrationKind::Flat && progress.total == 4 {
                    stop.request();
                }
            })
        }),
        stop: Some(stop.clone()),
        ..Default::default()
    };
    let plan = resolve_or_build_master_plan_with_options(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        Some(stop.as_flag()),
        CalibrationPlanOptions {
            mode: CalibrationMode::Auto,
            pinned: &[],
            flat_star_masking: false,
            watch,
        },
    );
    assert!(stop.requested(), "the retry must have started");
    // The flat is the last master, so the plan may come back without it;
    // the stack sees its stop flag next and stops the channel.
    if let Ok(plan) = &plan {
        assert!(plan.applied.flat_master.is_none());
    }
    assert_eq!(flat_master_count(&conn), 0);
    let left = std::fs::read_dir(cache.join("calibration-masters"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("flat-"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "a stopped flat build left {left:?}");
}

#[test]
fn an_older_checks_judgement_is_made_again() {
    // The first generation of the check judged this set and recorded
    // it; that record no longer stands, but the set really is wet. The
    // next selection must judge it again, not serve it as sound.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, light) =
        spotted_flat_library(&temp, 6, |index| 0.10 + 0.15 * index as f64, 0);
    let resolve = || {
        resolve_or_build_masters(
            &conn,
            &cache,
            std::slice::from_ref(&light),
            None,
            None,
            CalibrationMode::Auto,
        )
        .unwrap()
        .1
    };
    assert!(resolve()
        .warning
        .unwrap_or_default()
        .contains("unstable flat set"));
    conn.execute(
        "UPDATE psf_guard_calibration_master
             SET statistics_json = json_set(statistics_json, '$.flat_stability.version', 1)
             WHERE kind = 'flat'",
        [],
    )
    .unwrap();
    let checks = stability_checks(&cache);
    let again = resolve();
    assert!(
        again
            .warning
            .as_deref()
            .unwrap_or_default()
            .contains("unstable flat set"),
        "the set is judged again and keeps its note: {:?}",
        again.warning
    );
    assert!(
        stability_checks(&cache) > checks,
        "the flats were read back again"
    );
    let version: i64 = conn
        .query_row(
            "SELECT json_extract(statistics_json, '$.flat_stability.version')
                 FROM psf_guard_calibration_master WHERE kind = 'flat'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, i64::from(FLAT_STABILITY_VERSION));
}

#[test]
fn an_unstable_flat_set_with_no_alternative_is_kept_and_named() {
    // The same drying droplet, but no other flats to fall back to. Auto
    // mode never hard-fails: the master is used and the card says the set
    // was unstable.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, light) =
        spotted_flat_library(&temp, 6, |index| 0.10 + 0.15 * index as f64, 0);
    let (_, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(applied.flat_master.is_some(), "the master is still used");
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("unstable flat set") && warning.contains("of 6 frames disagree"),
        "the card must name the problem: {warning}"
    );
    // A second selection of the same frames is a cache hit and must
    // repeat the note.
    let checks = stability_checks(&cache);
    let (_, again) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(
        again
            .warning
            .as_deref()
            .unwrap_or_default()
            .contains("unstable flat set"),
        "a cached master repeats its note: {:?}",
        again.warning
    );
    assert_eq!(
        stability_checks(&cache),
        checks,
        "a cache hit must not read the flats again"
    );
}
