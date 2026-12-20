use super::*;
use crate::sequence_analysis::tests::*;
use crate::sequence_analysis::*;

fn solved_astrometry(
    east: f64,
    north: f64,
    field: f64,
    target_in_frame: bool,
) -> AstrometryFrameMetrics {
    AstrometryFrameMetrics {
        pixel_solved: true,
        solve_failed: false,
        image_quality_evidence: true,
        solved_center_ra_deg: None,
        solved_center_dec_deg: None,
        east_offset_arcsec: Some(east),
        north_offset_arcsec: Some(north),
        separation_arcsec: Some(east.hypot(north)),
        target_in_frame: Some(target_in_frame),
        field_short_axis_arcsec: Some(field),
        matched_stars: Some(30),
        rms_arcsec: Some(0.8),
        field_rotation_deg: None,
        field_mirrored: None,
        planned_rotation_deg: None,
        rotator_position_deg: None,
        cataloged_extended_emission: Vec::new(),
        error: None,
    }
}

fn failed_astrometry() -> AstrometryFrameMetrics {
    AstrometryFrameMetrics {
        solve_failed: true,
        image_quality_evidence: true,
        error: Some("no matching field".to_string()),
        ..Default::default()
    }
}

fn relative_solved_astrometry(ra_deg: f64, dec_deg: f64, field: f64) -> AstrometryFrameMetrics {
    AstrometryFrameMetrics {
        pixel_solved: true,
        image_quality_evidence: true,
        solved_center_ra_deg: Some(ra_deg),
        solved_center_dec_deg: Some(dec_deg),
        field_short_axis_arcsec: Some(field),
        matched_stars: Some(30),
        rms_arcsec: Some(0.8),
        ..Default::default()
    }
}

#[test]
fn out_of_target_solution_reduces_score_and_recommends_regrade() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for image in &mut images {
        image.astrometry = Some(solved_astrometry(10.0, 5.0, 2000.0, true));
    }
    images[3].astrometry = Some(solved_astrometry(600.0, 0.0, 2000.0, false));

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let result = &sequence.images[3];
    assert!(result.quality_score <= 0.20);
    assert_eq!(result.category, Some(IssueCategory::OffTarget));
    assert!(result.flags.contains(&IssueCategory::OffTarget));
    assert!(result
        .regrade_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("Off target")));
    assert_eq!(sequence.summary.out_of_target_count, 1);
}

#[test]
fn opposite_hemisphere_solution_remains_off_target_without_plane_offsets() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for image in &mut images {
        image.astrometry = Some(solved_astrometry(10.0, 5.0, 2000.0, true));
    }
    let mut far = solved_astrometry(0.0, 0.0, 2000.0, false);
    far.east_offset_arcsec = None;
    far.north_offset_arcsec = None;
    far.separation_arcsec = Some(648_000.0);
    images[3].astrometry = Some(far);

    let result =
        &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0].images[3];
    assert!(result.flags.contains(&IssueCategory::OffTarget));
    assert!(result.regrade_reason.is_some());
    assert!(result.quality_score <= 0.20);
}

#[test]
fn isolated_solve_failure_warns_without_automatic_regrade() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for image in &mut images {
        image.astrometry = Some(solved_astrometry(10.0, 5.0, 2000.0, true));
    }
    images[3].astrometry = Some(failed_astrometry());

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let result = &sequence.images[3];
    assert_eq!(result.category, Some(IssueCategory::PlateSolveFailed));
    assert!(result.regrade_reason.is_none());
    assert!(result.quality_score > 0.30);
}

#[test]
fn solve_failure_plus_cloud_is_regradeable() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_photometric_image(i, i as i64 * 300, 1.0, 0.0, 0.0, 0.0))
        .collect();
    for image in &mut images {
        image.astrometry = Some(solved_astrometry(10.0, 5.0, 2000.0, true));
    }
    images[3].extinction_cell_fraction = Some(0.12);
    images[3].astrometry = Some(failed_astrometry());

    let result =
        &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0].images[3];
    assert!(result.flags.contains(&IssueCategory::LikelyClouds));
    assert!(result.flags.contains(&IssueCategory::PlateSolveFailed));
    assert!(result
        .regrade_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("Plate solve failed")));
    assert!(result.quality_score <= 0.30);
}

#[test]
fn relative_solved_centers_detect_tracking_jump_without_target_coordinates() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    let centers = [359.990, 359.991, 0.200, 359.992, 359.991, 359.990];
    for (image, ra) in images.iter_mut().zip(centers) {
        image.astrometry = Some(relative_solved_astrometry(ra, 0.0, 2000.0));
    }

    let result =
        &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0].images[2];
    assert!(!result.pointing.as_ref().unwrap().expected_target);
    assert!(result.flags.contains(&IssueCategory::PointingJump));
    assert!(result
        .regrade_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("Tracking lost")));
    assert!(result.quality_score <= 0.30);
}

#[test]
fn detrended_scatter_does_not_hide_progressive_tracking_drift() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 600, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for (i, image) in images.iter_mut().enumerate() {
        image.astrometry = Some(relative_solved_astrometry(
            120.0 + i as f64 * 0.02,
            10.0,
            2000.0,
        ));
    }

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let affected = sequence
        .images
        .iter()
        .filter(|result| result.flags.contains(&IssueCategory::PointingDrift))
        .collect::<Vec<_>>();
    assert!(!affected.is_empty());
    assert!(affected.iter().all(|result| result.quality_score <= 0.30));
    assert!(affected
        .iter()
        .all(|result| result.regrade_reason.is_some()));
}

#[test]
fn stable_framing_offset_warns_without_regrade_or_score_cap() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    // Deliberate framing: every frame is 25% of the field from the target,
    // target still in frame, and the whole segment agrees.
    for image in &mut images {
        image.astrometry = Some(solved_astrometry(500.0, 0.0, 2000.0, true));
    }

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    for result in &sequence.images {
        assert!(result.flags.contains(&IssueCategory::StableOffset));
        assert!(!result.flags.contains(&IssueCategory::OffTarget));
        assert!(
            result.regrade_reason.is_none(),
            "stable offsets must never auto-reject"
        );
        assert!(result.quality_score > 0.30);
    }
    assert_eq!(sequence.summary.out_of_target_count, 0);
}

#[test]
fn deliberate_mid_session_reframing_forms_two_stable_clusters() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for image in &mut images[..3] {
        image.astrometry = Some(solved_astrometry(10.0, 0.0, 2000.0, true));
    }
    // A deliberate second composition, 25% of the field from target.
    for image in &mut images[3..] {
        image.astrometry = Some(solved_astrometry(500.0, 0.0, 2000.0, true));
    }

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    for result in &sequence.images[3..] {
        assert!(result.flags.contains(&IssueCategory::StableOffset));
        assert!(!result.flags.contains(&IssueCategory::OffTarget));
        assert!(!result.flags.contains(&IssueCategory::PointingDrift));
        assert!(result.regrade_reason.is_none());
        assert!(result.quality_score > 0.30);
    }
    assert_eq!(sequence.summary.out_of_target_count, 0);
}

#[test]
fn departure_from_a_stably_offset_segment_is_off_target() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for image in &mut images {
        image.astrometry = Some(solved_astrometry(500.0, 0.0, 2000.0, true));
    }
    images[3].astrometry = Some(solved_astrometry(1100.0, 0.0, 2000.0, true));

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let excursion = &sequence.images[3];
    assert_eq!(excursion.category, Some(IssueCategory::OffTarget));
    assert!(excursion.regrade_reason.is_some());
    assert!(excursion.quality_score <= 0.20);
    assert!(sequence.images[1].regrade_reason.is_none());
}

fn rotated_astrometry(rotation_deg: f64) -> AstrometryFrameMetrics {
    AstrometryFrameMetrics {
        field_rotation_deg: Some(rotation_deg),
        field_mirrored: Some(false),
        ..solved_astrometry(0.0, 0.0, 2000.0, true)
    }
}

#[test]
fn a_frame_rotated_away_from_its_segment_is_skew_and_a_meridian_flip_is_not() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..8)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    // The rotator holds 35° with a little jitter; frame 3 was shot 5°
    // off, and the second half of the night follows a meridian flip.
    let rotations = [35.0, 35.1, 34.9, 40.0, 215.0, 215.1, 214.9, 35.05];
    for (image, rotation) in images.iter_mut().zip(rotations) {
        image.astrometry = Some(rotated_astrometry(rotation));
    }
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let skewed = &sequence.images[3];
    assert!(
        skewed.flags.contains(&IssueCategory::RotationSkew),
        "{:?}",
        skewed.flags
    );
    assert_eq!(skewed.category, Some(IssueCategory::RotationSkew));
    assert!(skewed.quality_score <= 0.30);
    let reason = skewed.regrade_reason.as_deref().unwrap_or_default();
    assert!(
        reason.contains("Rotation skew") && reason.contains("+5.0°"),
        "{reason}"
    );
    let pointing = skewed.pointing.as_ref().unwrap();
    assert!((pointing.rotation_skew_deg.unwrap() - 5.0).abs() < 0.2);
    assert_eq!(pointing.field_rotation_deg, Some(40.0));
    for (index, result) in sequence.images.iter().enumerate() {
        if index == 3 {
            continue;
        }
        assert!(
            !result.flags.contains(&IssueCategory::RotationSkew),
            "frame {index} at {}° is the same framing",
            rotations[index]
        );
        assert!(result.regrade_reason.is_none(), "frame {index}");
        let skew = result.pointing.as_ref().unwrap().rotation_skew_deg.unwrap();
        assert!(skew.abs() < 0.3, "frame {index} skew {skew}");
    }
    assert_eq!(sequence.summary.rotation_skew_count, 1);
}

#[test]
fn rotation_skew_needs_a_segment_to_compare_with_and_respects_the_tolerance() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..2)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    images[0].astrometry = Some(rotated_astrometry(0.0));
    images[1].astrometry = Some(rotated_astrometry(30.0));
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    assert!(sequence
        .images
        .iter()
        .all(|result| !result.flags.contains(&IssueCategory::RotationSkew)));

    // Within the tolerance nothing is flagged; a wider tolerance passes
    // a wider skew.
    let mut images: Vec<_> = (0..5)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for (image, rotation) in images.iter_mut().zip([0.0, 0.1, -0.1, 1.5, 0.0]) {
        image.astrometry = Some(rotated_astrometry(rotation));
    }
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    assert!(!sequence.images[3]
        .flags
        .contains(&IssueCategory::RotationSkew));
    images[3].astrometry = Some(rotated_astrometry(3.0));
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    assert!(sequence.images[3]
        .flags
        .contains(&IssueCategory::RotationSkew));
    let lenient = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        rotation_skew_tolerance_deg: 5.0,
        ..Default::default()
    });
    let sequence = &lenient.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    assert!(!sequence.images[3]
        .flags
        .contains(&IssueCategory::RotationSkew));
    let nonsense = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        rotation_skew_tolerance_deg: -1.0,
        ..Default::default()
    });
    assert_eq!(nonsense.config.rotation_skew_tolerance_deg, 2.0);
}

#[test]
fn a_deliberate_re_rotation_held_for_three_frames_is_framing_not_skew() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..9)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    // Five frames at 0°, a re-rotation to 90° held for three, then one
    // stray frame at 45° at the end.
    let rotations = [0.0, 0.1, -0.1, 0.0, 0.05, 90.0, 90.1, 89.9, 45.0];
    for (image, rotation) in images.iter_mut().zip(rotations) {
        image.astrometry = Some(rotated_astrometry(rotation));
    }
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    for (index, (result, rotation)) in sequence.images.iter().zip(rotations).take(8).enumerate() {
        assert!(
            !result.flags.contains(&IssueCategory::RotationSkew),
            "frame {index} at {rotation}° is held framing"
        );
    }
    let stray = &sequence.images[8];
    assert!(stray.flags.contains(&IssueCategory::RotationSkew));
    // Measured against the nearest held framing, the 90° run.
    let skew = stray.pointing.as_ref().unwrap().rotation_skew_deg.unwrap();
    assert!((skew - (-45.0)).abs() < 0.2, "skew {skew}");
}

/// Twelve frames of one night: eight at 0° and four turned to 11°, with
/// the rotator reporting `reported` for each.
fn rotator_night(reported: [f64; 12]) -> Vec<ImageQualityResult> {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let rotations = [
        0.0, 0.1, -0.1, 0.0, 0.05, 0.0, 0.1, -0.05, 11.0, 11.1, 10.9, 11.0,
    ];
    let mut images: Vec<_> = (0..12)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for ((image, rotation), reported) in images.iter_mut().zip(rotations).zip(reported) {
        image.astrometry = Some(AstrometryFrameMetrics {
            rotator_position_deg: Some(reported),
            ..rotated_astrometry(rotation)
        });
    }
    analyzer
        .analyze(&images, psf_stacking::ids::TargetId(1), "target", "SII")
        .remove(0)
        .images
}

#[test]
fn a_held_turn_the_rotator_never_reported_is_a_slip() {
    // The rotator claimed 180° all night while the last four frames
    // turned 11°: held for four frames, the run looks like framing, but
    // nobody turned the rotator.
    let results = rotator_night([180.0; 12]);
    for result in &results[..8] {
        assert!(!result.flags.contains(&IssueCategory::RotationSkew));
    }
    for result in &results[8..] {
        assert!(
            result.flags.contains(&IssueCategory::RotationSkew),
            "{:?}",
            result.flags
        );
        assert!(result.quality_score <= 0.30);
        let skew = result.pointing.as_ref().unwrap().rotator_skew_deg.unwrap();
        assert!((skew - 11.0).abs() < 0.3, "skew {skew}");
        let reason = result.regrade_reason.as_deref().unwrap_or_default();
        assert!(reason.contains("Rotator slip"), "{reason}");
    }
}

#[test]
fn a_turn_the_rotator_reported_is_framing_and_a_drifting_reading_alone_is_nothing() {
    // The rotator moved 11° with the field: someone chose that framing.
    let mut reported = [180.0; 12];
    reported[8..].fill(191.0);
    assert!(rotator_night(reported)
        .iter()
        .all(|result| !result.flags.contains(&IssueCategory::RotationSkew)));

    // The reading jumped while the field held still: nothing turned in
    // the pixels, so nothing is wrong with these frames.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..12)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for (index, image) in images.iter_mut().enumerate() {
        image.astrometry = Some(AstrometryFrameMetrics {
            rotator_position_deg: Some(if index < 8 { 180.0 } else { 237.0 }),
            ..rotated_astrometry(0.0)
        });
    }
    let results = analyzer
        .analyze(&images, psf_stacking::ids::TargetId(1), "target", "SII")
        .remove(0)
        .images;
    assert!(results.iter().all(|result| {
        !result.flags.contains(&IssueCategory::RotationSkew)
            && result.pointing.as_ref().unwrap().rotator_skew_deg.is_none()
    }));
}

#[test]
fn a_rotation_excursion_that_returns_is_skew_however_long_it_lasted() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..24)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    // Ten frames at 0°, a bumped rotator at 7° for four frames, then
    // corrected back to 0° for ten.
    let rotations: Vec<f64> = (0..24)
        .map(|i| if (10..14).contains(&i) { 7.0 } else { 0.0 })
        .collect();
    for (image, rotation) in images.iter_mut().zip(&rotations) {
        image.astrometry = Some(rotated_astrometry(*rotation));
    }
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    for (index, result) in sequence.images.iter().enumerate() {
        let flagged = result.flags.contains(&IssueCategory::RotationSkew);
        assert_eq!(flagged, (10..14).contains(&index), "frame {index}");
    }
    let bumped = sequence.images[11].pointing.as_ref().unwrap();
    assert!((bumped.rotation_skew_deg.unwrap() - 7.0).abs() < 0.2);
}

#[test]
fn planned_rotation_zero_means_unplanned_and_a_mirrored_field_turns_the_other_way() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..3)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for image in &mut images {
        image.astrometry = Some(AstrometryFrameMetrics {
            planned_rotation_deg: Some(0.0),
            ..rotated_astrometry(47.0)
        });
    }
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let pointing = sequence.images[0].pointing.as_ref().unwrap();
    assert_eq!(pointing.planned_rotation_deg, None);
    assert_eq!(pointing.planned_rotation_offset_deg, None);

    for image in &mut images {
        image.astrometry = Some(AstrometryFrameMetrics {
            planned_rotation_deg: Some(30.0),
            field_mirrored: Some(true),
            ..rotated_astrometry(-30.0)
        });
    }
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let pointing = sequence.images[0].pointing.as_ref().unwrap();
    assert!(pointing.planned_rotation_offset_deg.unwrap().abs() < 1e-9);
}

#[test]
fn planned_rotation_offset_wraps_a_half_turn() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..3)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    for image in &mut images {
        image.astrometry = Some(AstrometryFrameMetrics {
            planned_rotation_deg: Some(30.0),
            ..rotated_astrometry(212.0)
        });
    }
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    let pointing = sequence.images[0].pointing.as_ref().unwrap();
    assert_eq!(pointing.planned_rotation_deg, Some(30.0));
    assert!((pointing.planned_rotation_offset_deg.unwrap() - 2.0).abs() < 1e-9);
    assert!(!pointing.rotation_off_plan);
    assert!(!sequence.images[0]
        .flags
        .contains(&IssueCategory::RotationSkew));
}

/// Frames of one target, each solved at its rotation, planned at `planned`.
fn planned_frames(planned: f64, rotations: &[f64]) -> Vec<ImageMetrics> {
    rotations
        .iter()
        .enumerate()
        .map(|(i, rotation)| {
            let mut image =
                make_full_image(i as i32, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4);
            image.astrometry = Some(AstrometryFrameMetrics {
                planned_rotation_deg: Some(planned),
                ..rotated_astrometry(*rotation)
            });
            image
        })
        .collect()
}

#[test]
fn a_target_shot_entirely_off_its_planned_rotation_is_flagged() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    // Every frame agrees with the others, so no frame is skew against its
    // segment, but the whole night sits 45° from the plan.
    let images = planned_frames(30.0, &[75.0, 75.1, 74.9, 75.0, 75.05, 74.95]);
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    for result in &sequence.images {
        let pointing = result.pointing.as_ref().unwrap();
        assert!(pointing.rotation_off_plan, "frame {}", result.image_id);
        assert!(result.flags.contains(&IssueCategory::RotationSkew));
        assert_eq!(result.category, Some(IssueCategory::RotationSkew));
        assert!(result.quality_score <= 0.30);
        let reason = result.regrade_reason.as_deref().unwrap_or_default();
        assert!(
            reason.contains("Rotation off plan") && reason.contains("from the planned 30.0°"),
            "{reason}"
        );
    }
    let detail = sequence.images[0].details.as_deref().unwrap_or_default();
    assert!(detail.contains("+45.0°"), "{detail}");
}

#[test]
fn a_meridian_flip_matches_the_planned_rotation() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    // Planned at 45°: the field reads 225° after the flip, a half turn on.
    let images = planned_frames(45.0, &[45.2, 44.9, 45.0, 225.1, 224.8, 225.3]);
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    for result in &sequence.images {
        assert!(!result.pointing.as_ref().unwrap().rotation_off_plan);
        assert!(
            !result.flags.contains(&IssueCategory::RotationSkew),
            "frame {}: {:?}",
            result.image_id,
            result.flags
        );
    }
}

#[test]
fn a_frame_is_off_plan_only_beyond_five_degrees() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let near = planned_frames(30.0, &[34.0, 34.0, 34.0]);
    let sequence = &analyzer.analyze(&near, psf_stacking::ids::TargetId(1), "target", "L")[0];
    assert!(sequence
        .images
        .iter()
        .all(|result| !result.flags.contains(&IssueCategory::RotationSkew)));

    let off = planned_frames(30.0, &[24.5, 24.5, 24.5]);
    let sequence = &analyzer.analyze(&off, psf_stacking::ids::TargetId(1), "target", "L")[0];
    assert!(sequence.images.iter().all(|result| result
        .pointing
        .as_ref()
        .unwrap()
        .rotation_off_plan));
}

#[test]
fn a_mirrored_field_is_compared_with_the_plan_in_sky_handedness() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mirrored = |rotation: f64| {
        let mut images = planned_frames(30.0, &[rotation, rotation, rotation]);
        for image in &mut images {
            image.astrometry.as_mut().unwrap().field_mirrored = Some(true);
        }
        images
    };
    // A mirrored field at -30° is the planned 30° on the sky.
    let sequence = &analyzer.analyze(
        &mirrored(-30.0),
        psf_stacking::ids::TargetId(1),
        "target",
        "L",
    )[0];
    assert!(
        !sequence.images[0]
            .pointing
            .as_ref()
            .unwrap()
            .rotation_off_plan
    );
    // At +30° it sits 60° from the plan.
    let sequence = &analyzer.analyze(
        &mirrored(30.0),
        psf_stacking::ids::TargetId(1),
        "target",
        "L",
    )[0];
    assert!(
        sequence.images[0]
            .pointing
            .as_ref()
            .unwrap()
            .rotation_off_plan
    );
}

#[test]
fn a_planned_rotation_of_zero_flags_nothing() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let images = planned_frames(0.0, &[47.0, 47.0, 47.0]);
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    assert!(sequence
        .images
        .iter()
        .all(|result| !result.flags.contains(&IssueCategory::RotationSkew)));
}

#[test]
fn multi_frame_excursion_that_returns_is_flagged_as_a_jump() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<_> = (0..6)
        .map(|i| make_full_image(i, i as i64 * 300, 500.0, 2.5, 1000.0, 20.0, 0.4))
        .collect();
    let centers = [120.00, 120.00, 120.05, 120.05, 120.00, 120.00];
    for (image, ra) in images.iter_mut().zip(centers) {
        image.astrometry = Some(relative_solved_astrometry(ra, 0.0, 2000.0));
    }

    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")[0];
    for idx in [2, 3] {
        let result = &sequence.images[idx];
        assert!(
            result.flags.contains(&IssueCategory::PointingJump),
            "frame {idx} should be part of the jump run"
        );
        assert!(result.regrade_reason.is_some());
        assert!(result.quality_score <= 0.30);
    }
    assert!(!sequence.images[1]
        .flags
        .contains(&IssueCategory::PointingJump));
}

#[test]
fn tangent_plane_offsets_cross_ra_zero_in_the_short_direction() {
    let (east, north) = tangent_plane_offset_arcsec((359.99, 0.0), (0.01, 0.0)).unwrap();
    assert!((east - 72.0).abs() < 0.1, "east offset was {east}");
    assert!(north.abs() < 1e-6);
}
