//! Tests of resolving and planning masters for lights.

use super::*;
use crate::calibration::tests::*;
use crate::calibration::*;
use crate::test_support::{fits_card, write_test_fits, write_test_fits_with_gain};
use rusqlite::Connection;
use std::collections::BTreeMap;

#[test]
fn a_master_build_reports_each_frame_read_and_stops_inside_the_build() {
    let _policy = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let mut metadata = Vec::new();
    for index in 0..3 {
        let path = temp.path().join(format!("bias-{index}.fits"));
        write_test_fits(&path, "BIAS", 100 + index * 2);
        metadata.push(crate::frame_headers::read_frame_meta(&path));
    }
    let light_path = temp.path().join("light.fits");
    write_test_fits(&light_path, "LIGHT", 1_100);
    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &metadata, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let build = |cache: &Path, stop_at: Option<usize>| {
        let reports = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let stop = crate::concurrency::Stop::new();
        let watch = MasterBuildWatch {
            report: Some({
                let reports = std::sync::Arc::clone(&reports);
                let stop = stop.clone();
                std::sync::Arc::new(move |progress: MasterBuildProgress| {
                    let mut reports = reports.lock().unwrap();
                    reports.push(progress);
                    if Some(reports.len()) == stop_at {
                        stop.request();
                    }
                })
            }),
            stop: Some(stop.clone()),
            ..Default::default()
        };
        let plan = resolve_or_build_master_plan_with_options(
            &conn,
            cache,
            std::slice::from_ref(&light_path),
            None,
            Some(stop.as_flag()),
            CalibrationPlanOptions {
                mode: CalibrationMode::Auto,
                pinned: &[],
                flat_star_masking: false,
                watch,
            },
        );
        let reports = reports.lock().unwrap().clone();
        (plan, reports)
    };

    // A bias reads its three frames twice; Seiza reports before each
    // read and as each stage ends, and the bar only moves forward.
    let (plan, reports) = build(&temp.path().join("cache"), None);
    assert!(plan.unwrap().applied.bias_master.is_some());
    let steps = reports
        .iter()
        .map(|progress| (progress.kind, progress.stage, progress.done, progress.total))
        .collect::<Vec<_>>();
    let expected = [MasterBuildStage::Read, MasterBuildStage::Integrate]
        .into_iter()
        .flat_map(|stage| (0..=3).map(move |done| (CalibrationKind::Bias, stage, done, 3)))
        .collect::<Vec<_>>();
    assert_eq!(steps, expected);
    assert!(reports
        .windows(2)
        .all(|pair| pair[0].fraction <= pair[1].fraction));
    assert_eq!(reports[3].fraction, 0.5);
    assert_eq!(reports.last().unwrap().fraction, 1.0);

    // A stop asked for during the second read ends the build there.
    let stopped_cache = temp.path().join("stopped");
    let (plan, reports) = build(&stopped_cache, Some(2));
    assert!(plan.is_err());
    assert_eq!(reports.len(), 2);
    let written = std::fs::read_dir(stopped_cache.join("calibration-masters"))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".fits"))
                .count()
        })
        .unwrap_or(0);
    assert_eq!(written, 0);
}

fn file_backed_bias_library(temp: &tempfile::TempDir) -> (PathBuf, PathBuf, PathBuf) {
    let mut calibration_meta = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("bias-{index}.fits"));
        write_test_fits(&path, "BIAS", 100 + index);
        calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    let light_path = temp.path().join("light.fits");
    write_test_fits(&light_path, "LIGHT", 1_100);

    let database_path = temp.path().join("catalog.sqlite");
    let mut conn = Connection::open(&database_path).unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    drop(conn);

    (database_path, temp.path().join("cache"), light_path)
}

#[test]
fn multi_night_group_keeps_identical_selections_and_builds_one_flat_master() {
    // Two nights of lights with per-night flats more than a day apart:
    // selection must stay identical across the group (the group path
    // refuses mixed selections outright), and the master must build
    // from one coherent session rather than failing on the mix.
    let temp = tempfile::tempdir().unwrap();
    let day = 24 * 60 * 60;
    let mut calibration_meta = Vec::new();
    for (night, offset) in [(1, 0i64), (2, 3 * day)] {
        for index in 0..2 {
            let path = temp.path().join(format!("flat-n{night}-{index}.fits"));
            write_test_fits(&path, "FLAT", 1_000 + index);
            let mut meta = crate::frame_headers::read_frame_meta(&path);
            meta.timestamp = Some(1_000_000_000 + offset + index as i64 * 60);
            calibration_meta.push(meta);
        }
    }
    for index in 0..2 {
        let path = temp.path().join(format!("bias-{index}.fits"));
        write_test_fits(&path, "BIAS", 100 + index);
        calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
    }
    let light_a = temp.path().join("light-a.fits");
    let light_b = temp.path().join("light-b.fits");
    write_test_fits(&light_a, "LIGHT", 1_100);
    write_test_fits(&light_b, "LIGHT", 1_100);

    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let cache = temp.path().join("cache");
    let (masters, applied) = resolve_or_build_masters_for_group(
        &conn,
        &cache,
        &[light_a, light_b],
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(
        applied.flat_master.is_some(),
        "one coherent session must build: {:?}",
        applied.warning
    );
    assert!(!masters.is_empty());
    assert!(!applied.masters_signature.is_empty());
}

#[test]
fn moving_the_cache_directory_re_records_masters_instead_of_erroring() {
    // The master row is keyed by master_uuid; a new cache directory
    // rebuilds the same master at a new path. That upsert used to hit
    // the UNIQUE(master_uuid) constraint and fail the build.
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for (kind, stem, value) in [("BIAS", "bias", 100), ("FLAT", "flat", 1_000)] {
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
    let (_, first) = resolve_or_build_masters(
        &conn,
        &temp.path().join("cache-a"),
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(first.flat_master.is_some());

    let (_, second) = resolve_or_build_masters(
        &conn,
        &temp.path().join("cache-b"),
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(
        second.flat_master.is_some(),
        "same masters in a new cache dir must re-record cleanly: {:?}",
        second.warning
    );
    assert!(second.warning.is_none(), "no failure: {:?}", second.warning);
}

#[test]
fn flat_only_library_stacks_without_the_flat_and_says_why() {
    // Dividing a flat into a light that keeps its pedestal amplifies
    // that pedestal by 1/vignette at the edges: the stack comes out
    // with the vignette inverted (bright edges). A library holding
    // only flats must therefore stack without the flat, and the
    // warning must say what to import.
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("flat-{index}.fits"));
        write_test_fits(&path, "FLAT", 1_000 + index);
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
        applied.flat_master.is_none(),
        "a flat must not divide an unsubtracted light"
    );
    assert!(masters.is_empty());
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("brightens vignetted edges")
            && warning.contains("import bias or dark frames"),
        "warning must explain the inversion and the remedy: {warning}"
    );
}

#[test]
fn a_reread_dark_never_moves_the_bar_back() {
    let reports = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let watch = MasterBuildWatch {
        report: Some({
            let reports = std::sync::Arc::clone(&reports);
            std::sync::Arc::new(move |progress: MasterBuildProgress| {
                reports.lock().unwrap().push(progress.fraction);
            })
        }),
        ..Default::default()
    };
    let (_, progress) = watch.hooks(CalibrationKind::Dark, None);
    let progress = progress.unwrap();
    // Ten darks read, three set aside for stray light, the seven kept
    // read again, then integrated.
    let steps = [
        (seiza_stacking::MasterBuildStage::Read, 10),
        (seiza_stacking::MasterBuildStage::Reread, 7),
        (seiza_stacking::MasterBuildStage::Integrate, 7),
    ];
    for (stage, total) in steps {
        for done in 0..=total {
            progress.report(seiza_stacking::MasterBuildProgress { stage, done, total });
        }
    }
    let fractions = reports.lock().unwrap().clone();
    assert!(
        fractions.windows(2).all(|pair| pair[0] <= pair[1]),
        "{fractions:?}"
    );
    assert_eq!(fractions[10], 0.5);
    assert!((fractions[18] - 0.7).abs() < 1e-9, "the reread ends at 0.7");
    assert_eq!(*fractions.last().unwrap(), 1.0);
}

#[test]
fn auto_flat_only_fits_the_pedestal_and_applies_the_flat() {
    // The lights carry a 300 ADU pedestal over a vignetted sky. The fit
    // must recover it, the flat must apply through a synthesized bias,
    // and the signature must record the estimate. The ZWO offset header
    // (30 -> ~300 ADU) corroborates.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, lights) = vignetted_flat_only_library(&temp, "ZWO ASI2600MM Pro", 30, 300.0);
    let (masters, applied) =
        resolve_or_build_masters(&conn, &cache, &lights, None, None, CalibrationMode::Auto)
            .unwrap();

    assert!(applied.flat_master.is_some(), "{:?}", applied.warning);
    assert!(!masters.is_empty());
    assert_eq!(applied.state, "applied");
    let pedestal = applied.estimated_pedestal_adu.expect("a fitted pedestal");
    assert!(
        (pedestal - 300.0).abs() < 15.0,
        "fitted {pedestal} ADU, expected ~300"
    );
    assert!(
        applied.masters_signature.contains(";pedestal=estimated-"),
        "signature must record the estimate: {}",
        applied.masters_signature
    );
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("fitted from the lights")
            && warning.contains("consistent with the camera's recorded offset"),
        "warning must explain the estimate: {warning}"
    );
}

#[test]
fn pedestal_fit_that_contradicts_the_camera_offset_withholds_the_flat() {
    // Same pixels, but the header claims an offset near 20000 ADU. A fit
    // of ~300 contradicting the driver's own record by this much is more
    // likely a gradient artifact, so the flat must stay withheld.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, lights) =
        vignetted_flat_only_library(&temp, "ZWO ASI2600MM Pro", 2_000, 300.0);
    let (masters, applied) =
        resolve_or_build_masters(&conn, &cache, &lights, None, None, CalibrationMode::Auto)
            .unwrap();

    assert!(applied.flat_master.is_none());
    assert!(masters.is_empty());
    assert!(applied.estimated_pedestal_adu.is_none());
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("no reliable pedestal could be fitted"),
        "warning must say why the flat stayed withheld: {warning}"
    );
}

#[test]
fn pedestal_fit_works_without_a_camera_offset_mapping() {
    // An unknown camera family has no header hint; the fit stands on
    // its own and the warning does not claim corroboration.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, lights) = vignetted_flat_only_library(&temp, "Camera", 30, 300.0);
    let (_, applied) =
        resolve_or_build_masters(&conn, &cache, &lights, None, None, CalibrationMode::Auto)
            .unwrap();

    assert!(applied.flat_master.is_some(), "{:?}", applied.warning);
    let pedestal = applied.estimated_pedestal_adu.expect("a fitted pedestal");
    assert!((pedestal - 300.0).abs() < 15.0);
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        !warning.contains("consistent with the camera's recorded offset"),
        "no hint exists, so the warning must not claim one: {warning}"
    );
}

#[test]
fn forced_calibration_applies_a_flat_only_library_and_says_what_to_expect() {
    // `On` overrides the flat-only refusal: the caller accepts the
    // pedestal amplification. The flat must apply, and the warning must
    // still say what the result may look like.
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("flat-{index}.fits"));
        write_test_fits(&path, "FLAT", 1_000 + index);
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
    let cache = temp.path().join("cache");
    let (masters, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::On,
    )
    .unwrap();

    assert!(
        applied.flat_master.is_some(),
        "forced-on must apply the flat"
    );
    assert!(!masters.is_empty());
    assert_eq!(applied.mode, CalibrationMode::On);
    assert_eq!(applied.state, "applied");
    assert!(
        applied.masters_signature.contains(";flat=flat-"),
        "signature must record the forced flat: {}",
        applied.masters_signature
    );
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("forced on") && warning.contains("vignetted edges may brighten"),
        "warning must say what forcing the flat can do: {warning}"
    );
}

#[test]
fn the_auto_fallback_plan_cannot_be_mistaken_for_off_or_resumed_into() {
    // When the real plan cannot be built, auto mode stacks raw rather
    // than failing — the edict is that calibration problems warn, never
    // kill. The fallback must still be honest about what it is: mode
    // auto (the user did not choose off), a state that says calibration
    // was unavailable, and a fingerprint distinct from both "off" and
    // any real selection, so a later run whose plan builds again does
    // not resume an accumulator whose frames went in uncalibrated.
    let plan = CalibrationPlan::without_calibration(3);
    assert_eq!(plan.assignments, vec![0, 0, 0]);
    assert_eq!(plan.applied.mode, CalibrationMode::Auto);
    assert_eq!(plan.applied.state, "unavailable");
    assert_ne!(plan.applied.fingerprint, "off");
    assert_ne!(plan.applied.fingerprint, "none");
    assert!(plan.sessions[0].masters.is_empty());
}

#[test]
fn calibration_off_skips_matching_and_cannot_collide_with_a_real_selection() {
    // `Off` must not read the library at all, and its fingerprint must
    // differ from both a real selection and the empty-selection "none"
    // state, so resume checkpoints and searches never mix the two.
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for index in 0..2 {
        let path = temp.path().join(format!("flat-{index}.fits"));
        write_test_fits(&path, "FLAT", 1_000 + index);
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
    let cache = temp.path().join("cache");
    let (masters, applied) = resolve_or_build_masters_for_group(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Off,
    )
    .unwrap();

    assert!(masters.is_empty());
    assert_eq!(applied.mode, CalibrationMode::Off);
    assert_eq!(applied.state, "off");
    assert_eq!(applied.fingerprint, "off");
    assert!(applied.warning.is_none());
    let (_, auto_applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert_ne!(applied.fingerprint, auto_applied.fingerprint);
}

#[test]
fn failed_bias_skips_dependent_masters_instead_of_building_without_them() {
    // A flat built without its failed bias bakes the bias pedestal into
    // the flat's normalization — actively miscorrecting every light.
    // The dependents must be skipped, with the reason recorded.
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for (kind, stem, value) in [("BIAS", "bias", 100), ("FLAT", "flat", 1_000)] {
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

    // Rewrite one bias with an incompatible sensor temperature so the
    // bias master build fails after verification passes.
    let mut hot = Vec::new();
    fits_card(&mut hot, "SIMPLE  =                    T");
    fits_card(&mut hot, "BITPIX  =                   16");
    fits_card(&mut hot, "NAXIS   =                    2");
    fits_card(&mut hot, "NAXIS1  =                    4");
    fits_card(&mut hot, "NAXIS2  =                    4");
    fits_card(&mut hot, "IMAGETYP= 'BIAS'");
    fits_card(&mut hot, "FILTER  = 'Ha'");
    fits_card(&mut hot, "EXPTIME =                300.0");
    fits_card(&mut hot, "GAIN    =                  100");
    fits_card(&mut hot, "OFFSET  =                   20");
    fits_card(&mut hot, "XBINNING=                    1");
    fits_card(&mut hot, "YBINNING=                    1");
    fits_card(&mut hot, "CCD-TEMP=                 39.5");
    fits_card(&mut hot, "TELESCOP= 'Scope'");
    fits_card(&mut hot, "INSTRUME= 'Camera'");
    fits_card(&mut hot, "END");
    hot.resize(hot.len().div_ceil(2880) * 2880, b' ');
    let mut payload = Vec::new();
    for _ in 0..16 {
        payload.extend(101_i16.to_be_bytes());
    }
    payload.resize(2880, 0);
    hot.extend(payload);
    std::fs::write(temp.path().join("bias-1.fits"), hot).unwrap();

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

    assert!(applied.bias_master.is_none(), "bias build fails");
    assert!(
        applied.flat_master.is_none(),
        "the flat must not build without its failed bias"
    );
    assert!(masters.is_empty());
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("skipped because the bias master failed"),
        "warning must say why the flat was skipped: {warning}"
    );
    assert_eq!(applied.state, "incomplete");
}

#[test]
fn failed_master_build_degrades_to_a_warning_not_an_error() {
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for (kind, stem, value) in [("BIAS", "bias", 100), ("FLAT", "flat", 1_000)] {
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

    // The flat file is rewritten after import with a wildly different
    // sensor temperature — headers still verify (temperature is not a
    // hard identity field), the DB rows still agree, but seiza's
    // frame-for-frame validation refuses to mix +39.5° with −10°.
    // The master build fails, and the stack must proceed without a
    // flat instead of dying with no result at all.
    let mut header = Vec::new();
    fits_card(&mut header, "SIMPLE  =                    T");
    fits_card(&mut header, "BITPIX  =                   16");
    fits_card(&mut header, "NAXIS   =                    2");
    fits_card(&mut header, "NAXIS1  =                    4");
    fits_card(&mut header, "NAXIS2  =                    4");
    fits_card(&mut header, "IMAGETYP= 'FLAT'");
    fits_card(&mut header, "FILTER  = 'Ha'");
    fits_card(&mut header, "EXPTIME =                300.0");
    fits_card(&mut header, "GAIN    =                  100");
    fits_card(&mut header, "OFFSET  =                   20");
    fits_card(&mut header, "XBINNING=                    1");
    fits_card(&mut header, "YBINNING=                    1");
    fits_card(&mut header, "CCD-TEMP=                 39.5");
    fits_card(&mut header, "TELESCOP= 'Scope'");
    fits_card(&mut header, "INSTRUME= 'Camera'");
    fits_card(&mut header, "END");
    header.resize(header.len().div_ceil(2880) * 2880, b' ');
    let mut payload = Vec::new();
    for _ in 0..16 {
        payload.extend(1_001_i16.to_be_bytes());
    }
    payload.resize(2880, 0);
    let mut hot_flat = header;
    hot_flat.extend(payload);
    std::fs::write(temp.path().join("flat-1.fits"), hot_flat).unwrap();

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

    assert!(applied.bias_master.is_some(), "bias still builds");
    assert!(applied.flat_master.is_none(), "flat cannot build");
    assert!(!masters.is_empty(), "the surviving masters still apply");
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("failed to build") && warning.contains("flat"),
        "warning must name the failed master and why: {warning}"
    );
    assert_eq!(applied.state, "applied");
}

#[test]
fn read_only_catalog_reuses_a_recorded_cached_master() {
    let temp = tempfile::tempdir().unwrap();
    let (database_path, cache, light_path) = file_backed_bias_library(&temp);

    let writable = Connection::open(&database_path).unwrap();
    let (built, first) = resolve_or_build_masters(
        &writable,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(!built.is_empty());
    assert!(first.bias_master.is_some());
    drop(writable);

    let read_only =
        Connection::open_with_flags(&database_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert!(read_only.is_readonly(rusqlite::MAIN_DB).unwrap());
    let (reused, applied) = resolve_or_build_masters(
        &read_only,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();

    assert!(!reused.is_empty());
    assert_eq!(applied.state, "applied");
    assert_eq!(applied.bias_master, first.bias_master);
}

#[test]
fn read_only_catalog_skips_an_uncached_master_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let (database_path, cache, light_path) = file_backed_bias_library(&temp);
    let read_only =
        Connection::open_with_flags(&database_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();

    let (masters, applied) = resolve_or_build_masters(
        &read_only,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();

    assert!(masters.is_empty());
    assert!(applied.bias_master.is_none());
    assert_eq!(applied.state, "incomplete");
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(
        warning.contains("catalog is read-only; no recorded cached bias master exists"),
        "{warning}"
    );
    let master_root = cache.join("calibration-masters");
    assert!(master_root.is_dir());
    assert!(
        std::fs::read_dir(master_root).unwrap().next().is_none(),
        "a read-only catalog must not leave an unrecorded cache file"
    );
}

#[test]
fn newer_catalog_reuses_a_recorded_cached_master() {
    let temp = tempfile::tempdir().unwrap();
    let (database_path, cache, light_path) = file_backed_bias_library(&temp);
    let conn = Connection::open(&database_path).unwrap();
    let (_, first) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    conn.execute(
        "UPDATE psf_guard_calibration_schema SET version = ?1 WHERE singleton = 1",
        [CALIBRATION_SCHEMA_VERSION + 1],
    )
    .unwrap();

    let (reused, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();

    assert!(!reused.is_empty());
    assert_eq!(applied.state, "applied");
    assert_eq!(applied.bias_master, first.bias_master);
}

#[test]
fn a_master_from_an_older_generation_is_a_miss_not_a_hit() {
    // What let masters without optics metadata survive for a week: reuse
    // compared only the path and the file's kind, so bumping
    // MASTER_CACHE_VERSION invalidated nothing. The version is part of
    // what the cache promises — an older generation's file is not the
    // artifact this build would produce from the same sources.
    let temp = tempfile::tempdir().unwrap();
    let (database_path, cache, light_path) = file_backed_bias_library(&temp);
    let conn = Connection::open(&database_path).unwrap();
    resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    conn.execute(
        "UPDATE psf_guard_calibration_master SET cache_version = ?1",
        [i64::from(MASTER_CACHE_VERSION) - 1],
    )
    .unwrap();

    let (rebuilt, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(!rebuilt.is_empty());
    assert_eq!(applied.state, "applied");
    let version: i64 = conn
        .query_row(
            "SELECT cache_version FROM psf_guard_calibration_master LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        version,
        i64::from(MASTER_CACHE_VERSION),
        "the stale master was rebuilt at the current generation"
    );
}

#[test]
fn a_blocked_recorder_still_serves_an_older_generation_master() {
    // A read-only flow cannot rebuild, and an old master under today's
    // validation still beats no master at all.
    let temp = tempfile::tempdir().unwrap();
    let (database_path, cache, light_path) = file_backed_bias_library(&temp);
    let conn = Connection::open(&database_path).unwrap();
    let (_, first) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    conn.execute(
        "UPDATE psf_guard_calibration_master SET cache_version = ?1",
        [i64::from(MASTER_CACHE_VERSION) - 1],
    )
    .unwrap();
    drop(conn);

    let read_only =
        Connection::open_with_flags(&database_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let (masters, applied) = resolve_or_build_masters(
        &read_only,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();
    assert!(!masters.is_empty());
    assert_eq!(applied.bias_master, first.bias_master);
}

#[test]
fn newer_catalog_is_not_changed_to_record_an_uncached_master() {
    let temp = tempfile::tempdir().unwrap();
    let (database_path, cache, light_path) = file_backed_bias_library(&temp);
    let conn = Connection::open(&database_path).unwrap();
    conn.execute_batch(&format!(
        "DROP TABLE psf_guard_calibration_master;
             UPDATE psf_guard_calibration_schema
             SET version = {} WHERE singleton = 1;",
        CALIBRATION_SCHEMA_VERSION + 1
    ))
    .unwrap();

    let (masters, applied) = resolve_or_build_masters(
        &conn,
        &cache,
        std::slice::from_ref(&light_path),
        None,
        None,
        CalibrationMode::Auto,
    )
    .unwrap();

    assert!(masters.is_empty());
    assert_eq!(applied.state, "incomplete");
    let warning = applied.warning.as_deref().unwrap_or_default();
    assert!(warning.contains("newer than this build"), "{warning}");
    let master_table_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name = 'psf_guard_calibration_master'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(master_table_count, 0, "a newer schema must not be changed");
    let master_root = cache.join("calibration-masters");
    assert!(master_root.is_dir());
    assert!(
        std::fs::read_dir(master_root).unwrap().next().is_none(),
        "a future schema must not leave an unrecorded cache file"
    );
}

#[test]
fn a_rig_overscan_setting_builds_trimmed_masters_under_new_keys() {
    let _settings = POLICY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for (kind, stem, value) in [("BIAS", "bias", 100), ("FLAT", "flat", 1_000)] {
        for index in 0..2 {
            let path = temp.path().join(format!("{stem}-{index}.fits"));
            write_test_fits(&path, kind, value + index);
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
    let master_width = |name: &str| {
        let path = [
            cache.join(name),
            cache.join("calibration-masters").join(name),
        ]
        .into_iter()
        .find(|path| path.is_file())
        .unwrap();
        crate::image_io::open_linear_frame(&path)
            .unwrap()
            .image
            .width
    };
    let whole = build();
    assert_eq!(master_width(whole.bias_master.as_deref().unwrap()), 4);

    // The camera reads one overscan column; keep the other three.
    overscan::set_test_settings(Some(BTreeMap::from([(
        "rig".to_string(),
        overscan::RigOverscan {
            name: None,
            camera: Some("Camera".into()),
            width: 4,
            height: 4,
            binning_x: 1,
            binning_y: 1,
            image: overscan::SensorRegion {
                x: 1,
                y: 0,
                width: 3,
                height: 4,
            },
            bias: Vec::new(),
            level: overscan::OverscanLevel::Frame,
            hide_in_viewer: false,
        },
    )])));
    let trimmed = build();
    overscan::set_test_settings(None);
    assert_ne!(trimmed.fingerprint, whole.fingerprint);
    assert_ne!(trimmed.bias_master, whole.bias_master);
    assert_ne!(trimmed.flat_master, whole.flat_master);
    assert_eq!(master_width(trimmed.bias_master.as_deref().unwrap()), 3);
    assert_eq!(master_width(trimmed.flat_master.as_deref().unwrap()), 3);
}

#[test]
fn group_with_different_calibration_sets_partitions_into_sessions() {
    // Two lights whose selections differ (different gains here; per-night
    // flats in the field) used to force the whole group to stack
    // uncalibrated. They now partition: each light calibrates in its own
    // session with its own masters, and the group summary composes both.
    let temp = tempfile::tempdir().unwrap();
    let mut calibration_meta = Vec::new();
    for gain in [100, 200] {
        for index in 0..2 {
            let path = temp.path().join(format!("bias-{gain}-{index}.fits"));
            write_test_fits_with_gain(&path, "BIAS", 100 + index, gain);
            calibration_meta.push(crate::frame_headers::read_frame_meta(&path));
        }
    }
    let first = temp.path().join("light-100.fits");
    let second = temp.path().join("light-200.fits");
    write_test_fits_with_gain(&first, "LIGHT", 1_000, 100);
    write_test_fits_with_gain(&second, "LIGHT", 1_000, 200);

    let mut conn = Connection::open_in_memory().unwrap();
    {
        let tx = conn.transaction().unwrap();
        import_calibration_frames(&tx, &calibration_meta, Some("profile")).unwrap();
        tx.commit().unwrap();
    }
    let plan = resolve_or_build_master_plan(
        &conn,
        &temp.path().join("cache"),
        &[first.clone(), second.clone()],
        None,
        None,
        CalibrationMode::Auto,
        &[],
    )
    .unwrap();
    assert_eq!(plan.sessions.len(), 2);
    assert_eq!(plan.assignments, vec![0, 1]);
    for session in &plan.sessions {
        assert_eq!(session.applied.state, "applied");
        assert!(session.applied.bias_master.is_some());
        assert!(!session.masters.is_empty());
    }
    assert_ne!(
        plan.sessions[0].applied.fingerprint,
        plan.sessions[1].applied.fingerprint
    );
    assert_eq!(plan.applied.sessions, 2);
    assert_eq!(plan.applied.state, "applied");
    assert_eq!(plan.applied.session_details.len(), 2);
    assert!(plan.applied.masters_signature.contains("||"));

    // The composite identity must not depend on the caller's light
    // order, or a reorder would force a restack.
    let reversed = resolve_or_build_master_plan(
        &conn,
        &temp.path().join("cache"),
        &[second, first],
        None,
        None,
        CalibrationMode::Auto,
        &[],
    )
    .unwrap();
    assert_eq!(reversed.applied.fingerprint, plan.applied.fingerprint);
    assert_eq!(
        reversed.applied.masters_signature,
        plan.applied.masters_signature
    );
    assert_eq!(reversed.assignments, vec![0, 1]);
}

#[test]
fn a_pinned_session_pedestal_is_reused_instead_of_refitted() {
    // The source-frame search reproduces a stack's calibration from the
    // accepted frames only. With a flats-only library the pedestal was
    // fitted from the build's lights; the search must reuse the recorded
    // value, not fit its own from a different sample.
    let temp = tempfile::tempdir().unwrap();
    let (conn, cache, lights) = vignetted_flat_only_library(&temp, "ZWO ASI2600MM Pro", 30, 300.0);
    let plan = resolve_or_build_master_plan(
        &conn,
        &cache,
        &lights,
        None,
        None,
        CalibrationMode::Auto,
        &[],
    )
    .unwrap();
    let fitted = plan
        .applied
        .estimated_pedestal_adu
        .expect("a fitted pedestal");
    assert_eq!(plan.applied.sessions, 1);

    // Reproduce from a subset with an artificial pin: the pinned value
    // must land verbatim, so the signature matches the stack's.
    let mut pinned = plan.applied.session_details.clone();
    pinned[0].estimated_pedestal_adu = Some(123.0);
    let reproduced = resolve_or_build_master_plan(
        &conn,
        &cache,
        std::slice::from_ref(&lights[0]),
        None,
        None,
        CalibrationMode::Auto,
        &pinned,
    )
    .unwrap();
    assert_eq!(reproduced.applied.estimated_pedestal_adu, Some(123.0));
    assert!((fitted - 300.0).abs() < 15.0);
}
