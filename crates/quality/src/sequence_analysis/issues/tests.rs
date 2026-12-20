use super::*;
use crate::sequence_analysis::tests::*;
use crate::sequence_analysis::*;

#[test]
fn zero_satellite_scale_suppresses_the_reject_recommendation() {
    let analyzer_for = |satellite_scale: f64| {
        let mut config = SequenceAnalyzerConfig::default();
        config.penalty_scales.satellite = satellite_scale;
        SequenceAnalyzer::new(config)
    };
    let mut images: Vec<_> = (0..6)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    images[3].satellite = Some(SatelliteFrameMetrics {
        pixel_aligned_count: 1,
        pixel_aligned_high_risk_count: 1,
        reject_recommended: true,
        ..Default::default()
    });

    let default_run =
        &analyzer_for(1.0).analyze(&images, psf_stacking::ids::TargetId(1), "t", "L")[0].images[3];
    assert!(
        default_run.regrade_reason.is_some(),
        "default scale keeps the recommendation"
    );
    assert!(default_run.quality_score <= 0.35);

    let ignored =
        &analyzer_for(0.0).analyze(&images, psf_stacking::ids::TargetId(1), "t", "L")[0].images[3];
    assert!(
        ignored.regrade_reason.is_none(),
        "scale 0 must not recommend rejecting on ignored evidence"
    );
    assert!(ignored.quality_score > 0.9, "score untouched at scale 0");
    // The trail stays visible as information.
    assert!(ignored
        .flags
        .contains(&IssueCategory::SatelliteTrailDetected));

    // An out-of-range scale is brought into range once, up front, so the
    // score arithmetic and the ignore gate agree. A raw -1 used to leave
    // the score untouched while still writing the reject reason.
    let negative =
        &analyzer_for(-1.0).analyze(&images, psf_stacking::ids::TargetId(1), "t", "L")[0].images[3];
    assert!(
        negative.regrade_reason.is_none(),
        "a negative scale is scale 0 everywhere, gate included"
    );
    assert!(negative.quality_score > 0.9);
    let overshoot = analyzer_for(f64::NAN);
    assert_eq!(overshoot.config.penalty_scales.satellite, 1.0);
    assert_eq!(analyzer_for(7.0).config.penalty_scales.satellite, 2.0);
}

#[test]
fn a_frame_without_stars_anywhere_is_not_called_a_localized_occlusion() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| {
            let mut image = make_image(i, i as i64 * 300, 500.0, 2.5);
            image.dead_cell_fraction = Some(0.02);
            image
        })
        .collect();
    images[3].dead_cell_fraction = Some(1.0);

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let details = sequence.images[3].details.clone().unwrap_or_default();

    assert!(!details.contains("Localized occlusion"), "{details}");
    assert!(
        details.contains("The whole frame lost its stars"),
        "{details}"
    );
}

#[test]
fn test_small_cloud_classified_from_localized_extinction() {
    // A small cloud dims a patch of stars in one frame: star count, HFR
    // and even the composite score stay good - only the photometric
    // extinction map notices.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });
    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| make_photometric_image(i, i as i64 * 300, 1.0, 0.0, 0.0, 0.0))
        .collect();
    images[5] = make_photometric_image(5, 5 * 300, 0.96, 0.10, 0.04, 0.0);
    images[5].spatial_evidence = Some(QualityRegionEvidence {
        grid_cols: 2,
        grid_rows: 2,
        image_width: 2000,
        image_height: 1500,
        extinction_cells: vec![true, false, false, false],
        star_loss_cells: vec![false, true, false, false],
        ..Default::default()
    });

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "R");
    let seq = &results[0];
    assert_eq!(
        seq.images[5].category,
        Some(IssueCategory::LikelyClouds),
        "localized extinction should classify as small cloud: {:?}",
        seq.images[5].details
    );
    let overlay = seq.images[5]
        .spatial_overlay
        .as_ref()
        .expect("localized cloud should retain its measured cells");
    assert_eq!(overlay.extinction_cells, vec![true, false, false, false]);
    assert_eq!(overlay.star_loss_cells, vec![false, true, false, false]);
    assert_eq!(seq.images[4].category, None);
}

#[test]
fn test_dark_patch_corroborates_weak_extinction_as_cloud() {
    // A dark cloud blocks skyglow: localized background FALL plus
    // extinction just below the standalone threshold. The dark patch
    // corroborates it into a cloud classification.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });
    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| make_photometric_image(i, i as i64 * 300, 1.0, 0.0, 0.0, 0.0))
        .collect();
    let mut dark = make_photometric_image(5, 5 * 300, 0.97, 0.04, 0.0, 0.0);
    dark.bg_cell_fall_fraction = Some(0.10);
    images[5] = dark;

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "R");
    let seq = &results[0];
    assert_eq!(
        seq.images[5].category,
        Some(IssueCategory::LikelyClouds),
        "dark patch + weak extinction should classify as cloud: {:?}",
        seq.images[5].details
    );
    // Without the dark patch the same weak extinction stays unclassified.
    let mut images2: Vec<ImageMetrics> = (0..8)
        .map(|i| make_photometric_image(i, i as i64 * 300, 1.0, 0.0, 0.0, 0.0))
        .collect();
    images2[5] = make_photometric_image(5, 5 * 300, 0.97, 0.04, 0.0, 0.0);
    let results2 = analyzer.analyze(&images2, psf_stacking::ids::TargetId(1), "test", "R");
    assert_eq!(results2[0].images[5].category, None);
}

#[test]
fn test_thin_veil_classified_from_transparency() {
    // Uniform 30% dimming: star counts unchanged, no dead cells, no
    // localized extinction - only the global flux ratio drops.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });
    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| make_photometric_image(i, i as i64 * 300, 1.0, 0.0, 0.0, 0.0))
        .collect();
    images[6] = make_photometric_image(6, 6 * 300, 0.70, 0.0, 0.0, 0.0);
    images[6].spatial_evidence = Some(QualityRegionEvidence {
        grid_cols: 2,
        grid_rows: 2,
        image_width: 2000,
        image_height: 1500,
        extinction_cells: vec![true, false, false, false],
        ..Default::default()
    });

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "R");
    let seq = &results[0];
    assert_eq!(
        seq.images[6].category,
        Some(IssueCategory::LikelyClouds),
        "transparency dip should classify as veil: {:?}",
        seq.images[6].details
    );
    // The veiled frame must also score worse than its clean neighbors.
    assert!(seq.images[6].quality_score < seq.images[3].quality_score);
    assert!(
        seq.images[6].spatial_overlay.is_none(),
        "a whole-frame veil must not claim a local boundary"
    );
}

#[test]
fn test_errant_light_classified_from_bg_cell_rise() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });
    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| make_photometric_image(i, i as i64 * 300, 1.0, 0.0, 0.0, 0.0))
        .collect();
    images[4] = make_photometric_image(4, 4 * 300, 1.0, 0.0, 0.0, 0.10);
    images[4].spatial_evidence = Some(QualityRegionEvidence {
        grid_cols: 2,
        grid_rows: 2,
        image_width: 2000,
        image_height: 1500,
        background_rise_cells: vec![false, false, true, false],
        ..Default::default()
    });

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "R");
    let seq = &results[0];
    assert_eq!(
        seq.images[4].category,
        Some(IssueCategory::SkyBrightening),
        "transient localized bg rise should classify as errant light: {:?}",
        seq.images[4].details
    );
    assert_eq!(
        seq.images[4]
            .spatial_overlay
            .as_ref()
            .expect("errant light should retain its measured cells")
            .background_rise_cells,
        vec![false, false, true, false]
    );
}

#[test]
fn test_static_glow_classified_even_when_present_all_session() {
    // Glow present from frame 1 (lit haze at the field edge): temporal
    // detectors see nothing, the within-frame signal still flags it.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });
    let images: Vec<ImageMetrics> = (0..8)
        .map(|i| {
            let mut m = make_photometric_image(i, i as i64 * 300, 1.0, 0.0, 0.0, 0.0);
            m.bg_glow_max = Some(0.045); // static, every frame
            m.spatial_evidence = Some(QualityRegionEvidence {
                grid_cols: 2,
                grid_rows: 2,
                image_width: 2000,
                image_height: 1500,
                glow_cells: vec![false, false, false, true],
                ..Default::default()
            });
            m
        })
        .collect();

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "NGC 6820", "R");
    for r in &results[0].images {
        assert_eq!(
            r.category,
            Some(IssueCategory::SkyBrightening),
            "static glow should classify every affected frame: {:?}",
            r.details
        );
        assert_eq!(
            r.spatial_overlay
                .as_ref()
                .expect("static glow should retain its measured cells")
                .glow_cells,
            vec![false, false, false, true]
        );
    }
}

#[test]
fn solved_extended_emission_explains_static_glow_and_background_rank() {
    // Real California Nebula Ha frames show a stable 16-18% residual in
    // the cells crossed by NGC 1499. The solved catalog context should
    // explain that structure instead of warning on every healthy frame.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });
    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| {
            let mut image = make_full_image(
                i,
                i as i64 * 300,
                700.0,
                2.6,
                420.0 + i as f64 * 8.0,
                20.0,
                0.4,
            );
            image.transparency = Some(1.0);
            image.bg_glow_max = Some(0.17);
            image.spatial_evidence = Some(QualityRegionEvidence {
                grid_cols: 2,
                grid_rows: 2,
                image_width: 2000,
                image_height: 1500,
                glow_cells: vec![false, false, false, true],
                ..Default::default()
            });
            image.astrometry = Some(AstrometryFrameMetrics {
                pixel_solved: true,
                cataloged_extended_emission: vec![CatalogedExtendedEmission {
                    name: "California Nebula".to_string(),
                    kind: "nebula".to_string(),
                    x: 1500.0,
                    y: 1125.0,
                    semi_major_px: 700.0,
                    semi_minor_px: 500.0,
                    angle_deg: Some(0.0),
                }],
                ..Default::default()
            });
            image
        })
        .collect();

    let sequence = &analyzer.analyze(
        &images,
        psf_stacking::ids::TargetId(1),
        "California Nebula",
        "HA",
    )[0];
    for result in &sequence.images {
        assert_eq!(result.category, None, "unexpected: {:?}", result.details);
        assert!(result.normalized_metrics.background.is_none());
        assert!(result.spatial_overlay.is_none());
    }
    assert!(sequence.reference_values.best_background.is_none());

    // A darker frame is not rewarded for its raw background. Independent
    // matched-star dimming still identifies the real loss of signal.
    images[3].background = Some(350.0);
    images[3].transparency = Some(0.70);
    let sequence = &analyzer.analyze(
        &images,
        psf_stacking::ids::TargetId(1),
        "California Nebula",
        "HA",
    )[0];
    assert_eq!(
        sequence.images[3].category,
        Some(IssueCategory::LikelyClouds)
    );
    assert!(sequence.images[3].quality_score < sequence.images[2].quality_score);
}

#[test]
fn solved_emission_does_not_hide_glow_elsewhere_in_frame() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });
    let images: Vec<ImageMetrics> = (0..8)
        .map(|i| {
            let mut image = make_photometric_image(i, i as i64 * 300, 1.0, 0.0, 0.0, 0.0);
            image.bg_glow_max = Some(0.10);
            image.spatial_evidence = Some(QualityRegionEvidence {
                grid_cols: 2,
                grid_rows: 2,
                image_width: 2000,
                image_height: 1500,
                glow_cells: vec![false, false, false, true],
                ..Default::default()
            });
            image.astrometry = Some(AstrometryFrameMetrics {
                pixel_solved: true,
                cataloged_extended_emission: vec![CatalogedExtendedEmission {
                    name: "Cataloged nebula".to_string(),
                    kind: "nebula".to_string(),
                    x: 0.0,
                    y: 0.0,
                    semi_major_px: 200.0,
                    semi_minor_px: 100.0,
                    angle_deg: Some(0.0),
                }],
                ..Default::default()
            });
            image
        })
        .collect();

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "HA")[0];
    for result in &sequence.images {
        assert_eq!(result.category, Some(IssueCategory::SkyBrightening));
        let overlay = result
            .spatial_overlay
            .as_ref()
            .expect("unexplained glow should retain its overlay");
        assert_eq!(overlay.glow_cells, vec![false, false, false, true]);
    }
}

#[test]
fn test_clean_photometric_sequence_has_no_classifications() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });
    // Realistic clean jitter: transparency 0.97-1.03, tiny fractions.
    let images: Vec<ImageMetrics> = (0..15)
        .map(|i| {
            let jitter = (i % 3) as f64;
            make_photometric_image(
                i,
                i as i64 * 300,
                0.97 + jitter * 0.03,
                jitter * 0.01,
                jitter * 0.01,
                jitter * 0.01,
            )
        })
        .collect();

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "R");
    for r in &results[0].images {
        assert_eq!(
            r.category, None,
            "clean frame {} classified: {:?}",
            r.image_id, r.details
        );
    }
}

#[test]
fn test_classify_likely_clouds() {
    let config = SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    };
    let analyzer = SequenceAnalyzer::new(config);

    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| make_full_image(i, i as i64 * 300, 300.0, 2.5, 1200.0, 45.0, 0.35))
        .collect();

    // Frame 6: star drop + background rise = likely clouds
    images[6] = make_full_image(6, 6 * 300, 100.0, 3.5, 1800.0, 15.0, 0.35);

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "L");
    let seq = &results[0];

    let cloud_frame = &seq.images[6];
    assert_eq!(
        cloud_frame.category,
        Some(IssueCategory::LikelyClouds),
        "Should classify as LikelyClouds, got {:?}",
        cloud_frame.category
    );
}

#[test]
fn test_classify_possible_obstruction() {
    let config = SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    };
    let analyzer = SequenceAnalyzer::new(config);

    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| make_full_image(i, i as i64 * 300, 300.0, 2.5, 1200.0, 45.0, 0.35))
        .collect();

    // Frame 6: star drop but stable background = obstruction
    images[6] = make_full_image(6, 6 * 300, 100.0, 2.6, 1200.0, 40.0, 0.35);

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "L");
    let seq = &results[0];

    let obst_frame = &seq.images[6];
    assert_eq!(
        obst_frame.category,
        Some(IssueCategory::PossibleObstruction),
        "Should classify as PossibleObstruction, got {:?}",
        obst_frame.category
    );
}

#[test]
fn pixel_aligned_high_satellite_risk_recommends_reviewed_rejection() {
    let mut images = vec![
        make_image(1, 1000, 100.0, 2.0),
        make_image(2, 1060, 100.0, 2.0),
        make_image(3, 1120, 100.0, 2.0),
    ];
    images[1].satellite = Some(SatelliteFrameMetrics {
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

    let result = SequenceAnalyzer::new(SequenceAnalyzerConfig::default()).analyze(
        &images,
        psf_stacking::ids::TargetId(1),
        "target",
        "L",
    );
    let affected = result
        .iter()
        .flat_map(|sequence| &sequence.images)
        .find(|image| image.image_id == psf_stacking::ids::ImageId(2))
        .unwrap();
    assert!(affected
        .flags
        .contains(&IssueCategory::SatelliteTrailDetected));
    assert!(affected.quality_score <= 0.35);
    assert!(affected
        .regrade_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("Pixel-aligned bright satellite")));
    assert!(affected
        .details
        .as_deref()
        .is_some_and(|details| details.contains("Pixel corridor alignment found 1")));
    assert_eq!(result[0].summary.satellite_trail_count, 1);

    let wire = serde_json::to_value(&result[0]).unwrap();
    assert_eq!(wire["summary"]["satellite_risk_count"], 1);
    assert!(wire["summary"].get("satellite_trail_count").is_none());
    assert!(wire["images"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|image| image["flags"].as_array().unwrap())
        .any(|flag| flag == "satellite_trail_risk"));
}

#[test]
fn prediction_without_pixel_match_does_not_warn_or_change_score() {
    let mut images = vec![
        make_image(1, 1000, 100.0, 2.0),
        make_image(2, 1060, 100.0, 2.0),
        make_image(3, 1120, 100.0, 2.0),
    ];
    images[1].satellite = Some(SatelliteFrameMetrics {
        predicted_tracks: 1,
        potentially_bright_count: 1,
        high_risk_count: 0,
        maximum_bright_trail_risk: 0.42,
        pixel_alignment_attempted: true,
        pixel_aligned_count: 0,
        pixel_aligned_high_risk_count: 0,
        reject_recommended: false,
        association: "predicted_pixel_checked".into(),
    });

    let result = SequenceAnalyzer::new(SequenceAnalyzerConfig::default()).analyze(
        &images,
        psf_stacking::ids::TargetId(1),
        "target",
        "L",
    );
    let affected = result[0]
        .images
        .iter()
        .find(|image| image.image_id == psf_stacking::ids::ImageId(2))
        .unwrap();
    assert!(!affected
        .flags
        .contains(&IssueCategory::SatelliteTrailDetected));
    assert_eq!(affected.quality_score, 1.0);
    assert!(affected.category.is_none());
    assert!(affected.details.is_none());
    assert!(affected.regrade_reason.is_none());
}

#[test]
fn high_satellite_prediction_without_pixel_alignment_does_not_regrade() {
    let mut images = vec![
        make_image(1, 1000, 100.0, 2.0),
        make_image(2, 1060, 100.0, 2.0),
        make_image(3, 1120, 100.0, 2.0),
    ];
    images[1].satellite = Some(SatelliteFrameMetrics {
        predicted_tracks: 2,
        potentially_bright_count: 2,
        high_risk_count: 2,
        maximum_bright_trail_risk: 0.94,
        pixel_alignment_attempted: true,
        pixel_aligned_count: 0,
        pixel_aligned_high_risk_count: 0,
        reject_recommended: false,
        association: "predicted_pixel_checked".into(),
    });

    let result = SequenceAnalyzer::new(SequenceAnalyzerConfig::default()).analyze(
        &images,
        psf_stacking::ids::TargetId(1),
        "target",
        "L",
    );
    let affected = result[0]
        .images
        .iter()
        .find(|image| image.image_id == psf_stacking::ids::ImageId(2))
        .unwrap();
    assert!(!affected
        .flags
        .contains(&IssueCategory::SatelliteTrailDetected));
    assert_eq!(affected.quality_score, 1.0);
    assert!(affected.category.is_none());
    assert!(affected.regrade_reason.is_none());
    assert!(affected.details.is_none());
}

#[test]
fn test_subtle_occlusion_flagged_despite_stable_global_metrics() {
    // Modeled on NGC 6820 2026-06-30 frames 0004-0011: global star count
    // and HFR stay within normal variation while an occluder kills 15% of
    // the frame's grid cells.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });

    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| make_spatial_image(i, i as i64 * 300, 4700.0, 2.55, 0.02, 0.05))
        .collect();
    // Frame 6-7: corner occluded; star count barely moves.
    images[6] = make_spatial_image(6, 6 * 300, 4650.0, 2.60, 0.17, 0.10);
    images[7] = make_spatial_image(7, 7 * 300, 4600.0, 2.58, 0.21, 0.12);
    images[6].spatial_evidence = Some(QualityRegionEvidence {
        grid_cols: 2,
        grid_rows: 2,
        image_width: 2000,
        image_height: 1500,
        low_star_cells: vec![true, false, false, false],
        ..Default::default()
    });

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "NGC 6820", "R");
    let seq = &results[0];

    assert_eq!(
        seq.images[6].category,
        Some(IssueCategory::PossibleObstruction),
        "subtle occlusion should classify as obstruction, got {:?} ({:?})",
        seq.images[6].category,
        seq.images[6].details,
    );
    assert_eq!(
        seq.images[7].category,
        Some(IssueCategory::PossibleObstruction)
    );
    assert_eq!(
        seq.images[6]
            .spatial_overlay
            .as_ref()
            .expect("localized obstruction should retain its measured cells")
            .low_star_cells,
        vec![true, false, false, false]
    );
    assert!(seq.images[7].spatial_overlay.is_none());
    // Clean frames stay unclassified.
    assert_eq!(seq.images[3].category, None);
    // Occluded frames must score below clean frames.
    assert!(seq.images[6].quality_score < seq.images[3].quality_score);
}

#[test]
fn test_progressive_occlusion_does_not_normalize_into_baseline() {
    // "Boiling frog": an occluder drifts across the field over many
    // frames (tree line as the target sets). Every frame is only a bit
    // worse than the previous one; without baseline freezing the EWMA
    // absorbs the trend and late frames stop being flagged.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });

    // 5 clean frames, then dead fraction grows 0.08 per frame while star
    // count decays, mirroring the validated sequences.
    let mut images: Vec<ImageMetrics> = (0..5)
        .map(|i| make_spatial_image(i, i as i64 * 300, 4700.0, 2.55, 0.02, 0.05))
        .collect();
    for j in 0..10 {
        let dead = (0.02 + 0.08 * (j + 1) as f64).min(1.0);
        let stars = 4700.0 * (1.0 - dead * 0.9);
        images.push(make_spatial_image(
            5 + j,
            (5 + j as i64) * 300,
            stars,
            2.6,
            dead,
            0.05 + dead * 0.3,
        ));
    }

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "NGC 6820", "R");
    let seq = &results[0];

    // Every frame from onset (dead >= 0.15) must be classified.
    for r in seq.images.iter().skip(6) {
        assert!(
            r.category.is_some(),
            "progressively occluded frame {} lost its classification (score {:.2})",
            r.image_id,
            r.quality_score
        );
    }
    // Late, heavily occluded frames must score badly even though each
    // step was small.
    let last = seq.images.last().unwrap();
    assert!(
        last.quality_score < 0.3,
        "fully occluded frame should score < 0.3, got {:.2}",
        last.quality_score
    );
}

#[test]
fn test_single_frame_dead_cell_blip_is_not_obstruction() {
    // Regression (code review): a one-frame transient (wind gust, wisp)
    // that nudges the dead-cell fraction past the rise threshold must not
    // classify an otherwise excellent frame - occlusion needs neighbor
    // corroboration.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });

    let mut images: Vec<ImageMetrics> = (0..10)
        .map(|i| make_spatial_image(i, i as i64 * 300, 4700.0, 2.55, 0.02, 0.05))
        .collect();
    // Single-frame blip: 0.02 -> 0.12 -> 0.02.
    images[5] = make_spatial_image(5, 5 * 300, 4650.0, 2.56, 0.12, 0.06);

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "NGC 6820", "R");
    let seq = &results[0];
    assert_ne!(
        seq.images[5].category,
        Some(IssueCategory::PossibleObstruction),
        "single-frame blip must not be classified as obstruction: {:?}",
        seq.images[5].details
    );
}

#[test]
fn test_permanent_condition_change_does_not_flag_rest_of_session() {
    // Regression (code review): a lasting shift (moonrise, light dome)
    // freezes the EWMA baselines at most baseline_freeze_max_frames;
    // after that the new regime is accepted and later frames are neither
    // temporally anomalous nor classified as clouds/obstruction.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });

    let mut images: Vec<ImageMetrics> = (0..5)
        .map(|i| make_image(i, i as i64 * 300, 4000.0, 2.5))
        .collect();
    // Permanent 40% star-count drop for 30 frames (no spatial data -
    // this is the DB-metadata-only path).
    for j in 0..30 {
        images.push(make_image(5 + j, (5 + j as i64) * 300, 2400.0, 2.5));
    }

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "L");
    let seq = &results[0];

    for r in seq.images.iter().skip(25) {
        assert!(
            r.temporal_anomaly_score < 0.15,
            "frame {} after regime re-establishment still anomalous ({:.2})",
            r.image_id,
            r.temporal_anomaly_score
        );
        assert!(
            !matches!(
                r.category,
                Some(IssueCategory::LikelyClouds) | Some(IssueCategory::PossibleObstruction)
            ),
            "frame {} misclassified as {:?} after regime change",
            r.image_id,
            r.category
        );
    }
}

#[test]
fn test_stray_light_gradient_classified_as_sky_brightening() {
    // Modeled on NGC 6820 2026-05-21 frames 0139-0141: background grid
    // spread rises sharply before any stars are lost.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });

    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| make_spatial_image(i, i as i64 * 300, 3600.0, 2.55, 0.00, 0.05))
        .collect();
    images[7] = make_spatial_image(7, 7 * 300, 3550.0, 2.56, 0.00, 0.42);

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "NGC 6820", "G");
    let seq = &results[0];

    assert_eq!(
        seq.images[7].category,
        Some(IssueCategory::SkyBrightening),
        "stray-light gradient should classify as sky brightening, got {:?}",
        seq.images[7].category
    );
}

#[test]
fn test_clean_sequence_with_spatial_metrics_has_no_false_positives() {
    // Clean-frame envelope from four validated nights: dead fraction
    // jitters 0.00-0.04, bg spread 0.02-0.09.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });

    let images: Vec<ImageMetrics> = (0..20)
        .map(|i| {
            let jitter = (i % 3) as f64;
            make_spatial_image(
                i,
                i as i64 * 300,
                4500.0 + jitter * 150.0,
                2.5 + jitter * 0.05,
                jitter * 0.02,
                0.03 + jitter * 0.02,
            )
        })
        .collect();

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "NGC 6820", "R");
    let seq = &results[0];

    for r in &seq.images {
        assert_ne!(
            r.category,
            Some(IssueCategory::PossibleObstruction),
            "clean frame {} misclassified as obstruction ({:?})",
            r.image_id,
            r.details
        );
    }
    let poor = seq.images.iter().filter(|r| r.quality_score < 0.3).count();
    assert_eq!(poor, 0, "clean sequence should have no poor frames");
}

#[test]
fn test_uniform_cloud_event_still_classified_as_clouds() {
    // Clouds veil the frame uniformly: star count collapses everywhere,
    // dead fraction stays low, background rises. Must NOT be classified
    // as obstruction.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        min_sequence_length: 3,
        ..Default::default()
    });

    let mut images: Vec<ImageMetrics> = (0..8)
        .map(|i| {
            let mut m = make_full_image(i, i as i64 * 300, 300.0, 2.5, 1200.0, 45.0, 0.35);
            m.dead_cell_fraction = Some(0.02);
            m.bg_cell_spread = Some(0.05);
            m
        })
        .collect();
    let mut cloud = make_full_image(6, 6 * 300, 100.0, 3.5, 1800.0, 15.0, 0.35);
    cloud.dead_cell_fraction = Some(0.06); // uniform loss, few dead cells
    cloud.bg_cell_spread = Some(0.08);
    images[6] = cloud;

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "L");
    let seq = &results[0];

    assert_eq!(
        seq.images[6].category,
        Some(IssueCategory::LikelyClouds),
        "uniform veiling should classify as clouds, got {:?}",
        seq.images[6].category
    );
}
