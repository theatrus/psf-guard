use super::*;
use crate::sequence_analysis::*;

#[test]
fn source_only_and_hfr_only_write_backs_do_not_mix_scales() {
    let early = extract_metrics_from_metadata(
        psf_stacking::ids::ImageId(1),
        r#"{"DetectedStars":612,"HFR":3.1,"PsfGuardQualitySource":"file:abc"}"#,
        None,
    );
    assert_eq!(early.star_count, None);
    assert_eq!(early.scan_stars.unwrap().star_count, Some(612.0));
    let hfr_only = extract_metrics_from_metadata(
        psf_stacking::ids::ImageId(1),
        r#"{"DetectedStars":260,"HFR":3.1,"PsfGuardQualitySource":"file:abc","PsfGuardQualityFields":["HFR"]}"#,
        None,
    );
    assert_eq!(hfr_only.star_count, Some(260.0));
    assert_eq!(hfr_only.hfr, None);
}

/// A catalog row captured at 300 s, gain 100, with the capture software's
/// stars and HFR, under Target Scheduler profile `profile`.
fn light_row(
    id: i32,
    at: i64,
    stars: i32,
    hfr: f64,
    profile: Option<&str>,
) -> psf_stacking::models::AcquiredImage {
    psf_stacking::models::AcquiredImage {
        id: psf_stacking::ids::ImageId(id),
        project_id: psf_stacking::ids::ProjectId(1),
        target_id: psf_stacking::ids::TargetId(1),
        acquired_date: Some(at),
        filter_name: "Ha".into(),
        grading_status: 0,
        metadata: serde_json::json!({
            "ExposureDuration": 300, "Gain": 100, "Offset": 10, "Binning": "1x1",
            "ReadoutMode": 0, "ROI": 100, "DetectedStars": stars, "HFR": hfr,
        })
        .to_string(),
        reject_reason: None,
        profile_id: profile.map(str::to_string),
        guid: None,
    }
}

fn scores(sequences: &[ScoredSequence]) -> Vec<(psf_stacking::ids::ImageId, f64)> {
    let mut scores: Vec<(psf_stacking::ids::ImageId, f64)> = sequences
        .iter()
        .flat_map(|sequence| sequence.images.iter())
        .map(|image| (image.image_id, image.quality_score))
        .collect();
    scores.sort_by_key(|(id, _)| *id);
    scores
}

/// Two rigs merged into one catalog, shooting one target at once with
/// the same settings: the Askar sees twice the stars at a tighter HFR.
fn two_rigs() -> Vec<psf_stacking::models::AcquiredImage> {
    (0..16)
        .map(|i| {
            let at = 1_000_000 + i as i64 * 150;
            if i % 2 == 0 {
                light_row(i, at, 1_000 + i * 7, 2.0 + i as f64 * 0.01, Some("askar"))
            } else {
                light_row(i, at, 450 + i * 3, 3.2 + i as f64 * 0.01, Some("esprit"))
            }
        })
        .collect()
}

#[test]
fn two_instruments_with_identical_settings_are_scored_apart() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let rows = two_rigs();
    let merged: Vec<ImageMetrics> = rows.iter().map(extract_light_metrics).collect();
    let settled = settle_instruments(&merged);
    assert_ne!(settled[0].capture_profile, settled[1].capture_profile);

    let (sequences, _) = analyzer.analyze_with_target_filter_rollup(
        &merged,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    // One session per rig, not one frame each as the rigs alternate.
    assert_eq!(sequences.len(), 2);
    for sequence in &sequences {
        let rigs: std::collections::HashSet<i32> = sequence
            .images
            .iter()
            .map(|image| image.image_id.get() % 2)
            .collect();
        assert_eq!(rigs.len(), 1, "a session mixes rigs");
        assert_eq!(sequence.images.len(), 8);
    }
    // Each rig scores exactly as it would in a catalog of its own.
    for rig in ["askar", "esprit"] {
        let alone: Vec<ImageMetrics> = rows
            .iter()
            .filter(|row| row.profile_id.as_deref() == Some(rig))
            .map(extract_light_metrics)
            .collect();
        let (own, _) = analyzer.analyze_with_target_filter_rollup(
            &alone,
            psf_stacking::ids::TargetId(1),
            "M42",
            "Ha",
        );
        let own = scores(&own);
        let in_merged: Vec<(psf_stacking::ids::ImageId, f64)> = scores(&sequences)
            .into_iter()
            .filter(|(id, _)| own.iter().any(|(own_id, _)| own_id == id))
            .collect();
        assert_eq!(in_merged, own, "{rig}");
    }
}

#[test]
fn a_single_instrument_catalog_scores_as_it_did_before() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    // Two nights of one rig, with a soft patch on the second.
    let rows: Vec<_> = (0..24)
        .map(|i| {
            let night = i64::from(i / 12) * 86_400;
            let hfr = if i == 18 {
                3.4
            } else {
                2.0 + (i % 5) as f64 * 0.03
            };
            light_row(
                i,
                1_000_000 + night + i as i64 * 300,
                900 + (i % 4) * 20,
                hfr,
                Some("Askar"),
            )
        })
        .collect();
    let before: Vec<ImageMetrics> = rows
        .iter()
        .map(|row| extract_metrics_from_metadata(row.id, &row.metadata, row.acquired_date))
        .collect();
    let after: Vec<ImageMetrics> = rows.iter().map(extract_light_metrics).collect();
    assert!(after
        .iter()
        .all(|image| image.instrument.as_deref() == Some("askar")));

    let (old_sessions, old_rollup) = analyzer.analyze_with_target_filter_rollup(
        &before,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    let (new_sessions, new_rollup) = analyzer.analyze_with_target_filter_rollup(
        &after,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    assert_eq!(new_sessions.len(), old_sessions.len());
    assert_eq!(scores(&new_sessions), scores(&old_sessions));
    let rollup_scores = |rollup: Option<TargetFilterRollup>| {
        scores(&[rollup.expect("two nights support a rollup").sequence])
    };
    assert_eq!(rollup_scores(new_rollup), rollup_scores(old_rollup));
}

#[test]
fn a_missing_profile_id_keeps_the_capture_profile_it_had() {
    for profile in [None, Some(""), Some("  ")] {
        let row = light_row(1, 1_000, 900, 2.0, profile);
        let light = extract_light_metrics(&row);
        let plain = extract_metrics_from_metadata(row.id, &row.metadata, row.acquired_date);
        assert_eq!(light.capture_profile, plain.capture_profile, "{profile:?}");
        assert_eq!(light.instrument, None, "{profile:?}");
    }
    // A frame with no capture settings gains no profile from its rig,
    // even among two rigs.
    let mut bare = extract_metrics_from_metadata(psf_stacking::ids::ImageId(1), "{}", Some(1_000));
    bare.instrument = Some("askar".into());
    let mut other = bare.clone();
    other.instrument = Some("esprit".into());
    let settled = settle_instruments(&[bare, other]);
    assert_eq!(settled[0].capture_profile, None);
    assert_eq!(settled[0].instrument.as_deref(), Some("askar"));
}

#[test]
fn rows_without_a_profile_score_with_the_catalogs_only_profile() {
    // Target Scheduler added profileId without a backfill, so one rig's
    // project holds a night of rows with none and three nights with its
    // profile. They are one rig and score as they always did.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let rows: Vec<_> = (0..48)
        .map(|i| {
            let night = i / 12;
            let at = 1_000_000 + i64::from(night) * 86_400 + i64::from(i % 12) * 300;
            if night == 0 {
                light_row(i, at, 900, 2.6, None)
            } else {
                light_row(i, at, 900, 2.0, Some("Askar"))
            }
        })
        .collect();
    let before: Vec<ImageMetrics> = rows
        .iter()
        .map(|row| extract_metrics_from_metadata(row.id, &row.metadata, row.acquired_date))
        .collect();
    let after: Vec<ImageMetrics> = rows.iter().map(extract_light_metrics).collect();

    let (old_sessions, old_rollup) = analyzer.analyze_with_target_filter_rollup(
        &before,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    let (new_sessions, new_rollup) = analyzer.analyze_with_target_filter_rollup(
        &after,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    assert_eq!(new_sessions.len(), old_sessions.len());
    assert_eq!(scores(&new_sessions), scores(&old_sessions));
    let old_rollup = scores(&[old_rollup.expect("four nights support a rollup").sequence]);
    let new_rollup = scores(&[new_rollup.expect("four nights support a rollup").sequence]);
    assert_eq!(new_rollup.len(), 48, "every night is in the rollup");
    assert_eq!(new_rollup, old_rollup);
    // The soft first night scores as it did, against the three sharp ones.
    let first_night = new_rollup
        .iter()
        .find(|(id, _)| *id == psf_stacking::ids::ImageId(0))
        .unwrap()
        .1;
    assert!((first_night - 0.545).abs() < 0.0005, "{first_night}");
}

#[test]
fn one_rig_under_two_profiles_scores_each_profile_apart() {
    // The catalog cannot tell one rig with two N.I.N.A. profiles from two
    // rigs, so the profiles are compared apart: two sessions where one
    // run of frames used to be one.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let rows: Vec<_> = (0..12)
        .map(|i| {
            let profile = if i < 6 { "summer" } else { "winter" };
            light_row(i, 1_000_000 + i as i64 * 300, 900, 2.0, Some(profile))
        })
        .collect();
    let profiled: Vec<ImageMetrics> = rows.iter().map(extract_light_metrics).collect();
    let plain: Vec<ImageMetrics> = rows
        .iter()
        .map(|row| extract_metrics_from_metadata(row.id, &row.metadata, row.acquired_date))
        .collect();
    assert_eq!(
        analyzer
            .analyze(&plain, psf_stacking::ids::TargetId(1), "M42", "Ha")
            .len(),
        1
    );
    let sessions = analyzer.analyze(&profiled, psf_stacking::ids::TargetId(1), "M42", "Ha");
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|session| session.images.len() == 6));
}

#[test]
fn test_extract_metrics_from_metadata() {
    let json = r#"{
            "FileName": "test.fits",
            "FilterName": "Ha",
            "HFR": 2.5,
            "DetectedStars": 342,
            "ExposureDuration": 60.0,
            "Gain": 100,
            "Offset": 10,
            "Binning": "1x1",
            "ReadoutMode": 0,
            "ROI": 100,
            "SessionId": 5,
            "ExposureStartTime": "2024-01-15T22:00:00Z"
        }"#;

    let metrics = extract_metrics_from_metadata(psf_stacking::ids::ImageId(1), json, None);
    assert_eq!(metrics.image_id, psf_stacking::ids::ImageId(1));
    assert_eq!(metrics.star_count, Some(342.0));
    assert_eq!(metrics.hfr, Some(2.5));
    assert_eq!(metrics.session_id.as_deref(), Some("5"));
    assert_eq!(metrics.camera_temp, None);
    assert_eq!(metrics.camera_target_temp, None);

    let scheduler = extract_metrics_from_metadata(
        psf_stacking::ids::ImageId(2),
        r#"{"CameraTemp": 31.1, "CameraTargetTemp": -10.0}"#,
        None,
    );
    assert_eq!(scheduler.camera_temp, Some(31.1));
    assert_eq!(scheduler.camera_target_temp, Some(-10.0));
    let backfilled = extract_metrics_from_metadata(
        psf_stacking::ids::ImageId(3),
        r#"{"Temperature": -5.5}"#,
        None,
    );
    assert_eq!(backfilled.camera_temp, Some(-5.5));
    assert_eq!(backfilled.camera_target_temp, None);
    assert_eq!(
        metrics.capture_profile.as_deref(),
        Some("exposure=60|gain=100|offset=10|binning=1x1|readout=0|roi=100")
    );
    assert!(metrics.timestamp.is_some());
    assert!(metrics.eccentricity.is_none());
    assert!(metrics.snr.is_none());
    assert!(metrics.background.is_none());

    // A named readout mode (import's `ReadoutModeName`) stands in when
    // the numeric one is unknown, so two modes of one camera are two
    // capture profiles rather than one comparable set.
    let named = extract_metrics_from_metadata(
        psf_stacking::ids::ImageId(2),
        r#"{"ExposureDuration": 60.0, "Gain": 16, "ReadoutModeName": "Extend Fullwell 2CMS"}"#,
        None,
    );
    assert_eq!(
        named.capture_profile.as_deref(),
        Some("exposure=60|gain=16|offset=?|binning=?|readout=extend fullwell 2cms|roi=?")
    );
}

#[test]
fn capture_profile_normalizes_equivalent_json_values() {
    let integer = extract_metrics_from_metadata(
        psf_stacking::ids::ImageId(1),
        r#"{"ExposureDuration":60,"Gain":"100.0","Binning":1,"ROI":100}"#,
        None,
    );
    let decimal = extract_metrics_from_metadata(
        psf_stacking::ids::ImageId(2),
        r#"{"ExposureTime":60.0,"Gain":100,"Binning":"1 x 1","ROI":100.0}"#,
        None,
    );
    assert_eq!(integer.capture_profile, decimal.capture_profile);
}

#[test]
fn test_extract_metrics_acquireddate_preferred_over_exposure_start() {
    // When both acquireddate and ExposureStartTime exist, acquireddate takes priority
    let json = r#"{
            "FileName": "test.fits",
            "ExposureStartTime": "2024-01-15T22:00:00Z"
        }"#;
    let acquired_ts = 1705400000_i64; // Different from ExposureStartTime
    let metrics =
        extract_metrics_from_metadata(psf_stacking::ids::ImageId(1), json, Some(acquired_ts));
    assert_eq!(metrics.timestamp, Some(acquired_ts));
}

#[test]
fn test_extract_metrics_fallback_to_exposure_start_time() {
    // When acquireddate is NULL, fall back to ExposureStartTime
    let json = r#"{
            "FileName": "test.fits",
            "ExposureStartTime": "2024-01-15T22:00:00Z"
        }"#;
    let metrics = extract_metrics_from_metadata(psf_stacking::ids::ImageId(1), json, None);
    assert!(metrics.timestamp.is_some());
}

#[test]
fn test_extract_metrics_no_timestamp_sources() {
    let json = r#"{"FileName": "test.fits", "FilterName": "Ha"}"#;
    let metrics = extract_metrics_from_metadata(psf_stacking::ids::ImageId(1), json, None);
    assert_eq!(metrics.timestamp, None);
}

#[test]
fn test_extract_metrics_invalid_json() {
    let metrics =
        extract_metrics_from_metadata(psf_stacking::ids::ImageId(1), "not json", Some(123));
    assert_eq!(metrics.image_id, psf_stacking::ids::ImageId(1));
    assert_eq!(metrics.timestamp, Some(123));
    assert!(metrics.star_count.is_none());
    assert!(metrics.hfr.is_none());
}
