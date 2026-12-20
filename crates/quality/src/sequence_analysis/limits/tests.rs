use super::*;
use crate::sequence_analysis::tests::*;
use crate::sequence_analysis::*;

#[test]
fn a_night_far_softer_than_the_targets_best_scores_low_however_its_own_night_looked() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    // A sharp night sets the best at 2.0 px. A whole night at 4.4 px
    // looks normal against itself, and one at 3.2 px is merely soft.
    let mut images = night(0..10, 1, 2.0);
    images.extend(night(10..15, 2, 4.4));
    images.extend(night(15..20, 3, 3.2));
    let (sessions, rollup) = analyzer.analyze_with_target_filter_rollup(
        &images,
        psf_stacking::ids::TargetId(1),
        "target",
        "L",
    );
    let session_score = |id: i32| {
        sessions
            .iter()
            .flat_map(|session| &session.images)
            .find(|result| result.image_id == psf_stacking::ids::ImageId(id))
            .unwrap()
            .clone()
    };
    let rollup = rollup.expect("three nights roll up");
    let rollup_score = |id: i32| {
        rollup
            .sequence
            .images
            .iter()
            .find(|result| result.image_id == psf_stacking::ids::ImageId(id))
            .unwrap()
            .clone()
    };

    let sharp = session_score(3);
    assert!(sharp.quality_score > 0.9 && !sharp.flags.contains(&IssueCategory::SoftStars));

    // 2.2x the best: down at the operator-limit ceiling, recommended for
    // rejection, in the session and in the rollup alike.
    for result in [session_score(12), rollup_score(12)] {
        assert!(
            result.quality_score <= ABSOLUTE_LIMIT_SCORE_CAP + 1e-9,
            "{}",
            result.quality_score
        );
        assert!(result.flags.contains(&IssueCategory::SoftStars));
        let reason = result.regrade_reason.as_deref().unwrap_or_default();
        assert!(
            reason.contains("Soft stars") && reason.contains("2.2×"),
            "{reason}"
        );
    }

    // 1.6x: the score drops part way and the frame stays in stacks.
    let soft = session_score(17);
    assert!(soft.flags.contains(&IssueCategory::SoftStars));
    assert!(
        soft.quality_score <= 0.85 + 1e-9 && soft.quality_score > 0.8,
        "{}",
        soft.quality_score
    );
    assert!(soft.regrade_reason.is_none());
}

#[test]
fn soft_stars_need_enough_frames_to_trust_the_best() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images = night(0..4, 1, 2.0);
    images.extend(night(4..8, 2, 4.4));
    assert!(analyzer
        .analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")
        .iter()
        .flat_map(|session| &session.images)
        .all(|result| !result.flags.contains(&IssueCategory::SoftStars)));
    assert_eq!(soft_stars_cap(1.5), None);
    assert!((soft_stars_cap(1.75).unwrap() - 0.625).abs() < 1e-9);
    assert!((soft_stars_cap(3.0).unwrap() - ABSOLUTE_LIMIT_SCORE_CAP).abs() < 1e-9);
}

#[test]
fn zero_star_frame_is_capped_even_alone() {
    // A lone frame otherwise self-normalizes to a perfect score; zero
    // measured stars is absolute evidence and must cap it anyway.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut image = make_image(1, 0, 0.0, 0.0);
    image.hfr = None; // no stars → no HFR measurement
    let sequence = &analyzer.analyze(&[image], psf_stacking::ids::TargetId(1), "target", "L")[0];
    let result = &sequence.images[0];
    assert!(
        result.quality_score <= ZERO_STAR_SCORE_CAP,
        "score {} must be capped",
        result.quality_score
    );
    assert_eq!(result.category, Some(IssueCategory::NoStarsDetected));
    assert!(result.flags.contains(&IssueCategory::NoStarsDetected));
    assert!(result
        .details
        .as_deref()
        .is_some_and(|d| d.contains("No stars detected")));
}

#[test]
fn limits_judge_each_frame_on_its_own_measurement_whatever_its_peers() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        hfr_reject_above: Some(2.5),
        ..Default::default()
    });
    let over = |images: &[ImageMetrics]| -> Vec<bool> {
        analyzer.analyze(images, psf_stacking::ids::TargetId(1), "target", "Ha")[0]
            .images
            .iter()
            .map(|result| result.flags.contains(&IssueCategory::HfrAboveLimit))
            .collect()
    };
    // Scanned at 3.2 px, recorded at 2.0 px by the capture software.
    let mut images = two_scale_nights();
    let before = over(&images);
    // Most frames lose their scan, so the set scores on the catalog...
    for image in images.iter_mut().skip(2) {
        image.scan_stars = None;
    }
    let after = over(&images);
    // ...but the two still scanned keep their own verdict.
    assert!(before.iter().all(|flagged| *flagged));
    assert_eq!(&after[..2], &[true, true]);
    assert!(after[2..].iter().all(|flagged| !flagged));
}

#[test]
fn limits_judge_the_preferred_source_and_say_which_it_was() {
    let reasons = |prefer: StarSource| -> Vec<Option<String>> {
        let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
            hfr_reject_above: Some(2.0),
            star_count_reject_below: Some(1000.0),
            star_source: prefer,
            ..Default::default()
        });
        analyzer.analyze(
            &two_detector_frames(),
            psf_stacking::ids::TargetId(1),
            "target",
            "O",
        )[0]
        .images
        .iter()
        .map(|result| result.regrade_reason.clone())
        .collect()
    };
    for reason in reasons(StarSource::Scan) {
        let reason = reason.unwrap();
        assert!(
            reason.contains("[Auto] Max HFR - 3.46 px (PSF Guard) over limit 2"),
            "{reason}"
        );
        assert!(
            reason.contains("[Auto] Min stars - 934 (PSF Guard) under limit 1000"),
            "{reason}"
        );
    }
    assert!(reasons(StarSource::Capture).iter().all(Option::is_none));
}

#[test]
fn a_value_past_a_limit_never_reads_the_same_as_the_limit() {
    assert_eq!(past_limit_text(3.457553288787262, 2.0), "3.46");
    assert_eq!(past_limit_text(2.55041, 2.5504), "2.55041");
    assert_eq!(past_limit_text(2.556, 2.55), "2.56");
}

#[test]
fn a_scan_zero_still_caps_a_frame_nothing_else_measured() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| {
            let mut image = make_image(i, i as i64 * 300, 0.0, 0.0);
            image.star_count = None;
            image.hfr = None;
            scanned(image, Some(500.0), Some(2.5))
        })
        .collect();
    images[2].scan_stars = Some(StarMeasure {
        star_count: Some(0.0),
        hfr: None,
    });

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];

    assert!(sequence.images[2].quality_score <= ZERO_STAR_SCORE_CAP);
    assert!(sequence.images[0].quality_score > 0.5);
}

#[test]
fn missing_star_measurement_is_not_capped() {
    // No measurement at all is missing evidence, not zero stars: the
    // scan may simply not have run. Grading must not punish that.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut image = make_image(1, 0, 0.0, 2.5);
    image.star_count = None;
    let sequence = &analyzer.analyze(&[image], psf_stacking::ids::TargetId(1), "target", "L")[0];
    let result = &sequence.images[0];
    assert!(result.quality_score > 0.9, "got {}", result.quality_score);
    assert!(!result.flags.contains(&IssueCategory::NoStarsDetected));
}

#[test]
fn zero_star_frame_capped_among_good_frames_without_touching_them() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    images[3].star_count = Some(0.0);
    images[3].hfr = None;

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let ruined = &sequence.images[3];
    assert!(ruined.quality_score <= ZERO_STAR_SCORE_CAP);
    assert!(ruined.flags.contains(&IssueCategory::NoStarsDetected));
    // A more specific classification (a detected cloud event, say) may
    // own the category; the cap only fills it when nothing else did.
    assert!(ruined.category.is_some());
    for (index, result) in sequence.images.iter().enumerate() {
        if index != 3 {
            assert!(
                result.quality_score > 0.5,
                "good frame {index} dragged to {}",
                result.quality_score
            );
            assert!(!result.flags.contains(&IssueCategory::NoStarsDetected));
        }
    }
}

#[test]
fn hfr_over_limit_is_rejected_and_capped() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        hfr_reject_above: Some(3.5),
        ..Default::default()
    });
    let mut images: Vec<_> = (0..6)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    images[3].hfr = Some(4.2);

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let soft = &sequence.images[3];
    assert!(
        soft.quality_score <= ABSOLUTE_LIMIT_SCORE_CAP,
        "score {} must be capped",
        soft.quality_score
    );
    assert!(soft.flags.contains(&IssueCategory::HfrAboveLimit));
    // A more specific classification (focus drift, say) may own the
    // category; the limit only fills it when nothing else did.
    assert!(soft.category.is_some());
    assert!(soft
        .regrade_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("[Auto] Max HFR")));
    for (index, result) in sequence.images.iter().enumerate() {
        if index != 3 {
            assert!(!result.flags.contains(&IssueCategory::HfrAboveLimit));
            assert!(result.regrade_reason.is_none(), "frame {index} rejected");
        }
    }
}

#[test]
fn star_count_under_limit_is_rejected_and_capped() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        star_count_reject_below: Some(50.0),
        ..Default::default()
    });
    let mut images: Vec<_> = (0..6)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    images[2].star_count = Some(20.0);

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let sparse = &sequence.images[2];
    assert!(sparse.quality_score <= ABSOLUTE_LIMIT_SCORE_CAP);
    assert!(sparse.flags.contains(&IssueCategory::StarCountBelowLimit));
    assert!(sparse
        .regrade_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("[Auto] Min stars")));
    for (index, result) in sequence.images.iter().enumerate() {
        if index != 2 {
            assert!(!result.flags.contains(&IssueCategory::StarCountBelowLimit));
            assert!(result.regrade_reason.is_none(), "frame {index} rejected");
        }
    }
}

#[test]
fn absolute_limits_exempt_missing_measurements() {
    // No measurement is missing evidence, not a violation: the scan may
    // simply not have run. Grading must not punish that.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        hfr_reject_above: Some(3.5),
        star_count_reject_below: Some(50.0),
        ..Default::default()
    });
    let mut images: Vec<_> = (0..6)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    images[3].hfr = None;
    images[3].star_count = None;

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let unmeasured = &sequence.images[3];
    assert!(!unmeasured.flags.contains(&IssueCategory::HfrAboveLimit));
    assert!(!unmeasured
        .flags
        .contains(&IssueCategory::StarCountBelowLimit));
    assert!(unmeasured.regrade_reason.is_none());
}

#[test]
fn absolute_limits_are_off_by_default() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    images[3].hfr = Some(9.0);
    images[3].star_count = Some(5.0);

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let soft = &sequence.images[3];
    assert!(!soft.flags.contains(&IssueCategory::HfrAboveLimit));
    assert!(!soft.flags.contains(&IssueCategory::StarCountBelowLimit));
}

#[test]
fn non_positive_limits_mean_off() {
    // The UI clears a limit by writing 0; the analyzer must read that
    // (and any negative value) as "off", not as "reject everything".
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        hfr_reject_above: Some(0.0),
        star_count_reject_below: Some(-5.0),
        ..Default::default()
    });
    let images: Vec<_> = (0..6)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    for result in &sequence.images {
        assert!(result.regrade_reason.is_none());
        assert!(!result.flags.contains(&IssueCategory::HfrAboveLimit));
        assert!(!result.flags.contains(&IssueCategory::StarCountBelowLimit));
    }
}

#[test]
fn non_finite_limits_mean_off() {
    for limit in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
            hfr_reject_above: Some(limit),
            star_count_reject_below: Some(limit),
            ..Default::default()
        });
        assert!(analyzer.config.hfr_reject_above.is_none());
        assert!(analyzer.config.star_count_reject_below.is_none());
    }
}

fn warm_and_cold(temps: &[f64], set_point: Option<f64>) -> Vec<ImageMetrics> {
    temps
        .iter()
        .enumerate()
        .map(|(i, temp)| {
            let mut image = make_image(i as i32, i as i64 * 300, 500.0, 2.5);
            image.camera_temp = Some(*temp);
            image.camera_target_temp = set_point;
            image
        })
        .collect()
}

#[test]
fn a_cooler_dropout_inside_a_session_condemns_only_the_warm_frames() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    // The NGC 7023 night: -6 °C holding a -10 set point, then the
    // cooler drops out and the last frames run at +27 to +31.
    let temps = [
        -6.3, -6.1, -6.1, -5.9, -6.0, -6.2, -6.3, -6.1, 26.6, 30.1, 31.1, 31.1,
    ];
    let images = warm_and_cold(&temps, Some(-10.0));
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "G")[0];
    for (index, result) in sequence.images.iter().enumerate() {
        let warm = temps[index] > 0.0;
        assert_eq!(
            result.flags.contains(&IssueCategory::SensorTemperature),
            warm,
            "frame {index} at {} °C",
            temps[index]
        );
        if warm {
            assert!(result.quality_score <= ABSOLUTE_LIMIT_SCORE_CAP);
            assert!(result
                .regrade_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("[Auto] Sensor warm")));
            assert!(result
                .details
                .as_deref()
                .is_some_and(|details| details.contains("warmer than the session's")));
        } else {
            assert!(result.regrade_reason.is_none(), "frame {index} rejected");
        }
    }
}

#[test]
fn a_session_shot_with_the_cooler_off_fails_against_its_set_point() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let images = warm_and_cold(&[30.9, 31.0, 31.1, 31.1, 30.8, 31.0], Some(-10.0));
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "G")[0];
    for result in &sequence.images {
        assert!(result.flags.contains(&IssueCategory::SensorTemperature));
        assert!(result.quality_score <= ABSOLUTE_LIMIT_SCORE_CAP);
        assert!(result
            .regrade_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("vs its set point of -10.0 °C")));
    }
    // Without a recorded set point the session is its own reference,
    // and a uniformly warm night cannot be told from a warm camera.
    let unknown = warm_and_cold(&[30.9, 31.0, 31.1, 31.1, 30.8, 31.0], None);
    let sequence = &analyzer.analyze(&unknown, psf_stacking::ids::TargetId(1), "target", "G")[0];
    assert!(sequence
        .images
        .iter()
        .all(|result| !result.flags.contains(&IssueCategory::SensorTemperature)));
}

#[test]
fn a_healthy_cooler_a_cold_frame_and_a_missing_reading_never_flag() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    // Summer: the cooler holds 4 to 9 °C above its -10 set point.
    let mut images = warm_and_cold(&[-1.5, -2.0, -3.0, -4.0, -5.0, -6.0], Some(-10.0));
    // One frame colder than the rest, one with no reading at all.
    images[2].camera_temp = Some(-12.0);
    images[4].camera_temp = None;
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "R")[0];
    for result in &sequence.images {
        assert!(!result.flags.contains(&IssueCategory::SensorTemperature));
        assert!(result.regrade_reason.is_none());
    }
}

#[test]
fn sensor_temperature_tolerance_is_configurable_and_sanitized() {
    let strict = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        sensor_temp_tolerance_c: 3.0,
        ..Default::default()
    });
    let images = warm_and_cold(&[-6.0, -6.0, -6.0, -6.0, -6.0, -1.0], Some(-10.0));
    let sequence = &strict.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    assert!(sequence.images[5]
        .flags
        .contains(&IssueCategory::SensorTemperature));
    let nonsense = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        sensor_temp_tolerance_c: -4.0,
        ..Default::default()
    });
    assert_eq!(nonsense.config.sensor_temp_tolerance_c, 10.0);
    assert_eq!(median_camera_temp(&[]), None);
    assert_eq!(
        median_camera_temp(&warm_and_cold(&[3.0, 1.0, 2.0, 40.0], None)),
        Some(2.5)
    );
}

#[test]
fn near_threshold_hfr_reason_preserves_the_comparison() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        hfr_reject_above: Some(2.5504),
        ..Default::default()
    });
    let mut image = make_image(1, 0, 500.0, 2.55041);
    image.hfr = Some(2.55041);

    let violations = analyzer.absolute_limit_violations(&image, None);
    assert_eq!(violations.len(), 1);
    assert!(violations[0]
        .1
        .contains("HFR 2.55041 px is over the Max HFR limit of 2.5504"));
    assert_eq!(
        violations[0].2,
        "[Auto] Max HFR - 2.55041 px over limit 2.5504"
    );
}

#[test]
fn lone_frame_still_trips_absolute_limits() {
    // Sequences below the minimum length skip relative scoring, but an
    // operator's absolute limit is meaningful for a single frame.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        hfr_reject_above: Some(3.0),
        ..Default::default()
    });
    let image = make_image(1, 0, 400.0, 5.0);

    let sequence = &analyzer.analyze(&[image], psf_stacking::ids::TargetId(1), "target", "L")[0];
    let result = &sequence.images[0];
    assert!(result.quality_score <= ABSOLUTE_LIMIT_SCORE_CAP);
    assert!(result.flags.contains(&IssueCategory::HfrAboveLimit));
    assert!(result
        .regrade_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("[Auto] Max HFR")));
}

#[test]
fn target_filter_rollup_preserves_absolute_limit_cap() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        hfr_reject_above: Some(3.5),
        ..Default::default()
    });
    let mut images: Vec<ImageMetrics> = (0..5)
        .map(|i| make_image(i, 1000 + i as i64 * 60, 1000.0, 2.5))
        .collect();
    images.extend((5..10).map(|i| make_image(i, 10_000 + (i as i64 - 5) * 60, 1000.0, 2.5)));
    for image in &mut images {
        image.capture_profile = Some("exposure=300|gain=100|binning=1x1|readout=0".into());
    }
    images[7].hfr = Some(4.2);

    let (_, rollup) = analyzer.analyze_with_target_filter_rollup(
        &images,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    let rollup = rollup.expect("two comparable sessions should produce a rollup");
    let capped = &rollup.sequence.images[7];
    assert!(
        capped.quality_score <= ABSOLUTE_LIMIT_SCORE_CAP,
        "rollup rescoring must not undo the limit cap, got {}",
        capped.quality_score
    );
    assert!(capped
        .regrade_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("[Auto] Max HFR")));
}
