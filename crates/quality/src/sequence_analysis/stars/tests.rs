use super::*;
use crate::sequence_analysis::tests::*;
use crate::sequence_analysis::*;

#[test]
fn a_failed_scan_or_a_frame_awaiting_its_scan_keeps_the_set_on_the_scan_scale() {
    let mut images = two_scale_nights();
    // One scan failed (found none where N.I.N.A. counted 260) ...
    images[1].scan_stars = Some(StarMeasure::default());
    // ... and one frame arrived and has not been scanned yet.
    images[7].scan_stars = None;

    let chosen = choose_star_source(&images, StarSource::Scan);

    assert_eq!(chosen[0].star_count, Some(600.0));
    assert_eq!(chosen[1].star_count, None);
    assert_eq!(chosen[7].star_count, None);
    // Each keeps its own best measurement for limits.
    assert_eq!(chosen[1].own_stars.unwrap().star_count, Some(260.0));
    assert_eq!(chosen[7].own_stars.unwrap().star_count, Some(1100.0));
    assert_all_good(&images);
}

#[test]
fn a_frame_hocusfocus_measured_where_fast_found_none_scores_poor_and_says_so() {
    let mut images = two_scale_nights();
    // Fast found no stars; HocusFocus found 68. The count scores; the
    // HFR is on HocusFocus's scale and is only shown.
    images[4] = scanned(images[4].clone(), Some(68.0), None);
    images[4].fallback_stars = Some(StarMeasure {
        star_count: Some(68.0),
        hfr: Some(1.4),
    });
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "Ha")[0];
    let poor = sequence
        .images
        .iter()
        .find(|r| r.image_id == psf_stacking::ids::ImageId(4))
        .unwrap();
    assert!(poor.quality_score < 0.5, "scored {}", poor.quality_score);
    // Poor, not starless: no zero-star verdict.
    assert!(!poor.flags.contains(&IssueCategory::NoStarsDetected));
    assert!(poor.details.as_deref().is_some_and(|d| d.contains(
        "N.I.N.A. Fast found no stars; HocusFocus found 68 at HFR 1.40 on its own scale, used instead."
    )));
    // Its HFR stays out of the set's reference.
    assert_eq!(sequence.reference_values.best_hfr, Some(3.2));
    for result in sequence
        .images
        .iter()
        .filter(|r| r.image_id != psf_stacking::ids::ImageId(4))
    {
        assert!(
            result.quality_score > 0.9,
            "frame {} scored {}",
            result.image_id,
            result.quality_score
        );
    }
}

#[test]
fn the_stand_in_note_needs_the_scan_count_to_have_been_used() {
    let mut images = two_scale_nights();
    images[4] = scanned(images[4].clone(), Some(68.0), None);
    images[4].fallback_stars = Some(StarMeasure {
        star_count: Some(68.0),
        hfr: Some(1.4),
    });
    // Scoring on N.I.N.A.'s values: HocusFocus's stand-in decided
    // nothing, so the frame does not say it was used.
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
        star_source: StarSource::Capture,
        ..Default::default()
    });
    let sequence = &analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "target", "Ha")[0];
    let frame = sequence
        .images
        .iter()
        .find(|r| r.image_id == psf_stacking::ids::ImageId(4))
        .unwrap();
    assert_eq!(
        frame.stars.and_then(|stars| stars.star_count_source),
        Some(StarSource::Capture)
    );
    assert!(
        !frame
            .details
            .as_deref()
            .is_some_and(|details| details.contains("used instead")),
        "{:?}",
        frame.details
    );
}

#[test]
fn a_set_whose_every_scan_failed_is_scored_on_the_catalog() {
    let mut images = two_scale_nights();
    for image in &mut images {
        image.scan_stars = Some(StarMeasure::default());
    }

    let chosen = choose_star_source(&images, StarSource::Scan);

    assert_eq!(chosen[0].star_count, Some(260.0));
    assert_eq!(chosen[9].star_count, Some(1100.0));
}

#[test]
fn a_mostly_unscanned_set_keeps_the_catalog_counts_for_every_frame() {
    let mut images: Vec<_> = (0..4)
        .map(|i| make_image(i, i as i64 * 300, 1100.0, 1.5))
        .collect();
    images[0] = scanned(images[0].clone(), Some(600.0), Some(3.2));

    let chosen = choose_star_source(&images, StarSource::Scan);

    assert!(chosen.iter().all(|image| image.star_count == Some(1100.0)));
    assert_eq!(chosen[0].own_stars.unwrap().star_count, Some(600.0));
    assert!(chosen.iter().all(|image| image.scan_stars.is_none()));
    // Choosing again changes nothing.
    let again = choose_star_source(&chosen, StarSource::Scan);
    assert_eq!(
        again
            .iter()
            .map(|image| image.star_count)
            .collect::<Vec<_>>(),
        chosen
            .iter()
            .map(|image| image.star_count)
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_preferred_source_scores_the_set_and_both_stay_visible() {
    for (prefer, stars, hfr) in [
        (StarSource::Scan, 934.0, 3.457553288787262),
        (StarSource::Capture, 4516.0, 1.43),
    ] {
        let chosen = choose_star_source(&two_detector_frames(), prefer);
        for image in &chosen {
            assert_eq!(image.star_count, Some(stars));
            assert_eq!(image.hfr, Some(hfr));
            let sources = image.stars.unwrap();
            assert_eq!(
                sources.compared_on,
                ComparedOn {
                    star_count: prefer,
                    hfr: prefer
                }
            );
            assert_eq!(sources.star_count_source, Some(prefer));
            assert_eq!(sources.hfr_source, Some(prefer));
            assert_eq!(sources.capture.unwrap().hfr, Some(1.43));
            assert_eq!(sources.scan.unwrap().star_count, Some(934.0));
        }
    }
}

#[test]
fn a_frame_missing_the_preferred_value_is_judged_on_the_other() {
    let mut images = two_detector_frames();
    // An import's own HFR was never recorded.
    images[0].hfr = None;
    let chosen = choose_star_source(&images, StarSource::Capture);
    let sources = chosen[0].stars.unwrap();
    assert_eq!(sources.star_count_source, Some(StarSource::Capture));
    assert_eq!(sources.hfr_source, Some(StarSource::Scan));
    assert_eq!(chosen[0].own_stars.unwrap().hfr, Some(3.457553288787262));
    // The set still compares HFR on one source: the frame without it is
    // left unmeasured.
    assert_eq!(chosen[0].hfr, None);
}

#[test]
fn a_set_mostly_measured_by_the_other_source_is_compared_on_that_one() {
    let mut images = two_detector_frames();
    for image in images.iter_mut().skip(1) {
        image.star_count = None;
        image.hfr = None;
    }
    let chosen = choose_star_source(&images, StarSource::Capture);
    assert!(chosen
        .iter()
        .all(|image| image.stars.unwrap().compared_on.star_count == StarSource::Scan));
    assert!(chosen.iter().all(|image| image.star_count == Some(934.0)));
    // The frame N.I.N.A. measured is still judged on N.I.N.A.'s values.
    assert_eq!(chosen[0].own_stars.unwrap().star_count, Some(4516.0));
}

#[test]
fn count_and_hfr_each_pick_the_source_that_has_them() {
    // An import: the header gave N.I.N.A.'s HFR, the scan wrote back a
    // count and no HFR.
    let images: Vec<_> = two_detector_frames()
        .into_iter()
        .map(|mut image| {
            image.star_count = None;
            image.scan_stars = Some(StarMeasure {
                star_count: Some(934.0),
                hfr: None,
            });
            image
        })
        .collect();
    let chosen = choose_star_source(&images, StarSource::Capture);
    for image in &chosen {
        let compared = image.stars.unwrap().compared_on;
        assert_eq!(compared.star_count, StarSource::Scan);
        assert_eq!(compared.hfr, StarSource::Capture);
        assert_eq!(image.star_count, Some(934.0));
        assert_eq!(image.hfr, Some(1.43));
    }
}

#[test]
fn a_recorded_hfr_of_zero_is_no_measurement() {
    let mut images = two_detector_frames();
    images[0].hfr = Some(0.0);
    let chosen = choose_star_source(&images, StarSource::Capture);
    let sources = chosen[0].stars.unwrap();
    assert_eq!(sources.capture.unwrap().hfr, None);
    assert_eq!(sources.hfr_source, Some(StarSource::Scan));
    assert_eq!(chosen[0].own_stars.unwrap().hfr, Some(3.457553288787262));
}

#[test]
fn values_the_scan_wrote_back_count_as_the_scans() {
    let metadata = r#"{"DetectedStars":612,"HFR":3.1,
            "PsfGuardQualitySource":"file:abc","PsfGuardQualityFields":["DetectedStars","HFR"]}"#;
    let image = extract_metrics_from_metadata(psf_stacking::ids::ImageId(1), metadata, None);
    assert_eq!(image.star_count, None);
    assert_eq!(
        image.scan_stars,
        Some(StarMeasure {
            star_count: Some(612.0),
            hfr: Some(3.1)
        })
    );
    let native = extract_metrics_from_metadata(
        psf_stacking::ids::ImageId(1),
        r#"{"DetectedStars":260,"HFR":1.9}"#,
        None,
    );
    assert_eq!(native.star_count, Some(260.0));
    assert_eq!(native.scan_stars, None);
}
