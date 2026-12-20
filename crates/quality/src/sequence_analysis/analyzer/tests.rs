use super::*;
use crate::sequence_analysis::tests::*;
use crate::sequence_analysis::*;

#[test]
fn calibrated_frames_are_scored_only_against_calibrated_frames() {
    // A night where every other frame is a calibrated copy (its raw is
    // gone): calibrated pixels have the pedestal and dark removed and
    // are flat-divided, so their background, flux and star count sit
    // far from the raw frames' for the same sky. Mixed into one cohort
    // they would read as outliers; apart, every frame is good.
    let images: Vec<ImageMetrics> = (0..20)
        .map(|index| {
            let calibrated = index % 2 == 1;
            let mut image = make_full_image(
                index,
                1_000 + i64::from(index) * 300,
                if calibrated { 900.0 } else { 600.0 },
                if calibrated { 2.1 } else { 2.6 },
                if calibrated { 120.0 } else { 1_800.0 },
                if calibrated { 60.0 } else { 25.0 },
                0.3,
            );
            if calibrated {
                image.pixel_domain = PixelDomain::Calibrated;
            }
            image
        })
        .collect();
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let (sequences, rollup) = analyzer.analyze_with_target_filter_rollup(
        &images,
        psf_stacking::ids::TargetId(1),
        "M31",
        "Ha",
    );

    assert_eq!(sequences.len(), 2, "one session per domain");
    for sequence in &sequences {
        let ids: Vec<psf_stacking::ids::ImageId> =
            sequence.images.iter().map(|image| image.image_id).collect();
        let parity = ids[0].get() % 2;
        assert!(
            ids.iter().all(|id| id.get() % 2 == parity),
            "{ids:?} mixes domains"
        );
        assert_eq!(ids.len(), 10);
    }
    let scored: Vec<&ImageQualityResult> = sequences
        .iter()
        .flat_map(|sequence| &sequence.images)
        .collect();
    assert!(
        scored.iter().all(|image| image.quality_score > 0.8),
        "{:?}",
        scored
            .iter()
            .map(|image| (image.image_id, image.quality_score))
            .collect::<Vec<_>>()
    );
    // The target rollup keeps the domains apart too.
    if let Some(rollup) = rollup {
        assert!(rollup
            .sequence
            .images
            .iter()
            .all(|image| image.quality_score > 0.8));
    }

    // The same frames in one domain: the calibrated half stands out.
    let mixed: Vec<ImageMetrics> = images
        .iter()
        .cloned()
        .map(|mut image| {
            image.pixel_domain = PixelDomain::Raw;
            image
        })
        .collect();
    let together = analyzer.analyze(&mixed, psf_stacking::ids::TargetId(1), "M31", "Ha");
    assert_eq!(together.len(), 1);
    let worst = together[0]
        .images
        .iter()
        .map(|image| image.quality_score)
        .fold(f64::INFINITY, f64::min);
    assert!(
        worst < 0.8,
        "mixing domains should mislead the score: {worst}"
    );
}

#[test]
fn test_sequence_splitting_single_session() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let images: Vec<ImageMetrics> = (0..10)
        .map(|i| make_image(i, 1000 + i as i64 * 300, 300.0, 2.5)) // 5-min gaps
        .collect();

    let sequences = analyzer.split_into_sequences(&images);
    assert_eq!(sequences.len(), 1, "Should be a single session");
    assert_eq!(sequences[0].len(), 10);
}

#[test]
fn test_sequence_splitting_capture_profile_change() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<ImageMetrics> = (0..6)
        .map(|i| make_image(i, 1000 + i as i64 * 60, 300.0, 2.5))
        .collect();
    for image in &mut images[..3] {
        image.capture_profile = Some("exposure=60|gain=100|binning=1x1|readout=0".into());
    }
    for image in &mut images[3..] {
        image.capture_profile = Some("exposure=120|gain=100|binning=1x1|readout=0".into());
    }

    let sequences = analyzer.split_into_sequences(&images);
    assert_eq!(sequences.len(), 2);
    assert_eq!(sequences[0].len(), 3);
    assert_eq!(sequences[1].len(), 3);
}

#[test]
fn missing_profile_does_not_bridge_different_capture_settings() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<ImageMetrics> = (0..5)
        .map(|i| make_image(i, 1000 + i as i64 * 60, 300.0, 2.5))
        .collect();
    images[0].capture_profile = Some("exposure=60".into());
    images[1].capture_profile = None;
    images[2].capture_profile = Some("exposure=120".into());
    images[3].capture_profile = Some("exposure=120".into());
    images[4].capture_profile = Some("exposure=120".into());

    let sequences = analyzer.split_into_sequences(&images);
    assert_eq!(sequences.len(), 2);
    assert_eq!(sequences[0].len(), 2);
    assert_eq!(sequences[1].len(), 3);
}

#[test]
fn test_sequence_splitting_two_sessions() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<ImageMetrics> = (0..5)
        .map(|i| make_image(i, 1000 + i as i64 * 300, 300.0, 2.5))
        .collect();

    // Second session 2 hours later
    for i in 5..10 {
        images.push(make_image(
            i,
            1000 + 5 * 300 + 7200 + (i as i64 - 5) * 300,
            300.0,
            2.5,
        ));
    }

    let sequences = analyzer.split_into_sequences(&images);
    assert_eq!(sequences.len(), 2, "Should split into two sessions");
    assert_eq!(sequences[0].len(), 5);
    assert_eq!(sequences[1].len(), 5);
}

#[test]
fn test_scoring_good_sequence() {
    let config = SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    };
    let analyzer = SequenceAnalyzer::new(config);

    // All good frames clustered tightly around the same values
    let images: Vec<ImageMetrics> = (0..10)
        .map(|i| {
            // Small oscillation around center values
            let offset = if i % 2 == 0 { 1.0 } else { -1.0 };
            make_full_image(
                i,
                i as i64 * 300,
                300.0 + offset * 3.0,  // Tight star count variation
                2.5 + offset * 0.02,   // Tight HFR variation
                1200.0 + offset * 5.0, // Tight background variation
                45.0 + offset * 0.3,   // Tight SNR variation
                0.35,                  // Constant eccentricity
            )
        })
        .collect();

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "M42", "L");
    assert_eq!(results.len(), 1);
    let seq = &results[0];
    assert_eq!(seq.image_count, 10);

    // All frames should score reasonably since they're all similar
    // With tight clustering, even after normalization scores should not be extremely low
    let above_fair = seq.images.iter().filter(|r| r.quality_score >= 0.3).count();
    assert!(
        above_fair >= 8,
        "Most frames in a tight sequence should score above fair: {} out of 10",
        above_fair
    );
}

#[test]
fn realistic_catalog_variation_does_not_claim_degradation() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let images: Vec<ImageMetrics> = (0..30)
        .map(|i| {
            let progress = i as f64 / 29.0;
            make_full_image(
                i,
                i as i64 * 68,
                6852.0 - progress * 1325.0,
                1.739 + progress * 0.128,
                1590.0,
                45.0,
                0.313 + progress * 0.119,
            )
        })
        .collect();

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "Sh2 230", "B")[0];
    let last = sequence.images.last().unwrap();
    assert!(
        last.quality_score >= 0.5,
        "normal catalog variation scored too low: {:.2}",
        last.quality_score,
    );
    assert_eq!(last.category, None);
    assert!(last.details.is_none());
}

#[test]
fn target_filter_rollup_finds_a_weak_session_for_stack_review() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<ImageMetrics> = (0..5)
        .map(|i| make_image(i, 1000 + i as i64 * 60, 1000.0, 2.5))
        .collect();
    images.extend((5..10).map(|i| make_image(i, 10_000 + (i as i64 - 5) * 60, 600.0, 2.5)));
    for image in &mut images {
        image.capture_profile = Some("exposure=300|gain=100|binning=1x1|readout=0".into());
    }

    let (sessions, rollup) = analyzer.analyze_with_target_filter_rollup(
        &images,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    let rollup = rollup.expect("two comparable sessions should produce a rollup");
    let rollup = rollup.sequence;
    assert_eq!(sessions.len(), 2);
    assert!(sessions
        .iter()
        .all(|session| session.images.iter().all(|image| image.quality_score > 0.9)));
    assert!(rollup.images[..5]
        .iter()
        .all(|image| image.quality_score > 0.9));
    assert!(rollup.images[5..]
        .iter()
        .all(|image| image.quality_score < 0.5));
    assert!(rollup.images[5].details.as_deref().is_some_and(|details| {
        details.contains("all target/filter stack candidates with matching capture settings")
    }));
    assert_eq!(rollup.images[5].category, None);
}

#[test]
fn target_filter_rollup_does_not_compare_different_capture_profiles() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<ImageMetrics> = (0..5)
        .map(|i| make_image(i, 1000 + i as i64 * 60, 1000.0, 2.5))
        .collect();
    images.extend((5..10).map(|i| make_image(i, 10_000 + (i as i64 - 5) * 60, 600.0, 2.5)));
    for image in &mut images[..5] {
        image.capture_profile = Some("exposure=300|gain=100|binning=1x1|readout=0".into());
    }
    for image in &mut images[5..] {
        image.capture_profile = Some("exposure=60|gain=100|binning=1x1|readout=0".into());
    }

    let (_, rollup) = analyzer.analyze_with_target_filter_rollup(
        &images,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    assert!(
        rollup.is_none(),
        "different capture profiles must not produce a cross-session score"
    );
}

#[test]
fn target_filter_rollup_omits_profiles_without_enough_frames() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images = vec![
        make_image(1, 1_000, 1000.0, 2.5),
        make_image(2, 10_000, 600.0, 2.5),
    ];
    for image in &mut images {
        image.capture_profile = Some("exposure=300|gain=100".into());
    }

    let (sessions, rollup) = analyzer.analyze_with_target_filter_rollup(
        &images,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    assert_eq!(sessions.len(), 2);
    assert!(rollup.is_none(), "two frames cannot support a rollup score");
}

#[test]
fn target_filter_rollup_requires_a_profile_to_span_sessions() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<ImageMetrics> = (0..6)
        .map(|i| make_image(i, 1_000 + i as i64 * 60, 300.0, 2.5))
        .collect();
    for image in &mut images[..3] {
        image.capture_profile = Some("exposure=60|gain=100".into());
    }
    for image in &mut images[3..] {
        image.capture_profile = Some("exposure=120|gain=100".into());
    }

    let (sessions, rollup) = analyzer.analyze_with_target_filter_rollup(
        &images,
        psf_stacking::ids::TargetId(1),
        "M42",
        "Ha",
    );
    assert_eq!(
        sessions.len(),
        2,
        "the capture profile change splits the session"
    );
    assert!(
        rollup.is_none(),
        "neither capture profile has frames in more than one session"
    );
}

#[test]
fn test_scoring_with_cloud_event() {
    let config = SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    };
    let analyzer = SequenceAnalyzer::new(config);

    let mut images: Vec<ImageMetrics> = (0..10)
        .map(|i| make_full_image(i, i as i64 * 300, 300.0, 2.5, 1200.0, 45.0, 0.35))
        .collect();

    // Cloud event at frame 7
    images[7] = make_full_image(7, 7 * 300, 100.0, 4.0, 1800.0, 15.0, 0.35);
    // Another cloud frame
    images[8] = make_full_image(8, 8 * 300, 80.0, 4.5, 2000.0, 10.0, 0.35);

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "M42", "L");
    assert_eq!(results.len(), 1);
    let seq = &results[0];

    // Cloud-affected frames should score worse than good frames
    let good_score = seq.images[3].quality_score;
    let cloud_score = seq.images[7].quality_score;
    assert!(
        cloud_score < good_score,
        "Cloud frame should score worse: {} vs {}",
        cloud_score,
        good_score
    );

    // Cloud frame should be classified
    assert!(
        seq.images[7].category.is_some(),
        "Cloud frame should have a category"
    );
}

#[test]
fn test_short_sequence_returns_perfect_scores() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    // 2 images is below min_sequence_length of 3
    let images: Vec<ImageMetrics> = (0..2)
        .map(|i| make_image(i, i as i64 * 300, 300.0, 2.5))
        .collect();

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "L");
    assert_eq!(results.len(), 1);

    for img in &results[0].images {
        assert_eq!(
            img.quality_score, 1.0,
            "Short sequence images should get 1.0"
        );
    }
}

#[test]
fn test_empty_input() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let images: Vec<ImageMetrics> = vec![];
    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "L");
    assert!(results.is_empty());
}

#[test]
fn test_summary_counts() {
    let results = vec![
        ImageQualityResult {
            image_id: psf_stacking::ids::ImageId(1),
            quality_score: 0.95,
            temporal_anomaly_score: 0.0,
            category: None,
            flags: vec![],
            normalized_metrics: NormalizedMetrics {
                star_count: Some(1.0),
                hfr: Some(1.0),
                eccentricity: None,
                snr: None,
                background: None,
                spatial_coverage: None,
                transparency: None,
                pointing: None,
            },
            pointing: None,
            satellite: None,
            regrade_reason: None,
            spatial_overlay: None,
            stars: None,
            details: None,
        },
        ImageQualityResult {
            image_id: psf_stacking::ids::ImageId(2),
            quality_score: 0.75,
            temporal_anomaly_score: 0.0,
            category: None,
            flags: vec![],
            normalized_metrics: NormalizedMetrics {
                star_count: Some(0.8),
                hfr: Some(0.7),
                eccentricity: None,
                snr: None,
                background: None,
                spatial_coverage: None,
                transparency: None,
                pointing: None,
            },
            pointing: None,
            satellite: None,
            regrade_reason: None,
            spatial_overlay: None,
            stars: None,
            details: None,
        },
        ImageQualityResult {
            image_id: psf_stacking::ids::ImageId(3),
            quality_score: 0.25,
            temporal_anomaly_score: 0.4,
            category: Some(IssueCategory::LikelyClouds),
            flags: vec![IssueCategory::LikelyClouds],
            normalized_metrics: NormalizedMetrics {
                star_count: Some(0.1),
                hfr: Some(0.3),
                eccentricity: None,
                snr: None,
                background: None,
                spatial_coverage: None,
                transparency: None,
                pointing: None,
            },
            pointing: None,
            satellite: None,
            regrade_reason: None,
            spatial_overlay: None,
            stars: None,
            details: Some("Cloud".to_string()),
        },
    ];

    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let summary = analyzer.build_summary(&results);

    assert_eq!(summary.excellent_count, 1);
    assert_eq!(summary.good_count, 1);
    assert_eq!(summary.bad_count, 1);
    assert_eq!(summary.cloud_events_detected, 1);
}

#[test]
fn target_filter_rollup_preserves_satellite_score_cap() {
    let mut images = vec![
        make_image(1, 1000, 100.0, 2.0),
        make_image(2, 1060, 100.0, 2.0),
        make_image(3, 1120, 100.0, 2.0),
        make_image(4, 10_000, 100.0, 2.0),
        make_image(5, 10_060, 100.0, 2.0),
        make_image(6, 10_120, 100.0, 2.0),
    ];
    for image in &mut images {
        image.capture_profile = Some("exposure=60|gain=100".into());
    }
    images[4].satellite = Some(SatelliteFrameMetrics {
        predicted_tracks: 2,
        potentially_bright_count: 1,
        high_risk_count: 1,
        maximum_bright_trail_risk: 0.82,
        pixel_alignment_attempted: true,
        pixel_aligned_count: 1,
        pixel_aligned_high_risk_count: 1,
        reject_recommended: true,
        association: "predicted_with_pixel_alignment".into(),
    });

    let (_, rollup) = SequenceAnalyzer::new(SequenceAnalyzerConfig::default())
        .analyze_with_target_filter_rollup(&images, psf_stacking::ids::TargetId(1), "target", "L");
    let affected = rollup
        .expect("two sessions should produce a rollup")
        .sequence
        .images
        .into_iter()
        .find(|image| image.image_id == psf_stacking::ids::ImageId(5))
        .unwrap();
    assert!(affected.quality_score <= 0.35);
    assert!(affected.regrade_reason.is_some());
}
