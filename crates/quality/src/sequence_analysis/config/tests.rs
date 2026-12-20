use super::*;
use crate::sequence_analysis::tests::*;
use crate::sequence_analysis::*;

#[test]
fn penalty_cap_scales_between_off_default_and_double() {
    // Off: the evidence leaves the score alone.
    assert_eq!(PenaltyScales::scale_cap(0.0, 0.9, 0.3), 0.9);
    // Default: exactly the built-in cap, no float drift.
    assert_eq!(PenaltyScales::scale_cap(1.0, 0.95, 0.30), 0.30);
    // Half: midway between untouched and capped.
    assert!((PenaltyScales::scale_cap(0.5, 0.9, 0.3) - 0.6).abs() < 1e-12);
    // Above 1 the CAP deepens toward zero.
    assert!((PenaltyScales::scale_cap(1.5, 0.9, 0.3) - 0.15).abs() < 1e-12);
    assert_eq!(PenaltyScales::scale_cap(2.0, 0.9, 0.3), 0.0);
    // Nonsense scales fall back to the default; out-of-range clamps.
    assert_eq!(PenaltyScales::scale_cap(f64::NAN, 0.9, 0.3), 0.3);
    assert_eq!(PenaltyScales::scale_cap(9.0, 0.9, 0.3), 0.0);
    // A score already below the cap only ever goes down, never up.
    assert_eq!(PenaltyScales::scale_cap(0.5, 0.2, 0.3), 0.2);
}

#[test]
fn penalty_cap_scaling_never_inverts_frame_ranking() {
    // Among frames sharing a flag, a better composite must never come
    // out below a worse one, at any scale. A linear blend above 1
    // subtracted more from better frames: composite 0.95 landed on 0.0
    // while 0.25 kept 0.15.
    for cap in [0.20, 0.30, 0.35, 0.75] {
        for scale in [0.0, 0.3, 0.7, 1.0, 1.3, 1.7, 2.0] {
            let mut previous = -1.0;
            for step in 0..=20 {
                let score = step as f64 / 20.0;
                let scaled = PenaltyScales::scale_cap(scale, score, cap);
                assert!(
                    scaled + 1e-12 >= previous,
                    "ranking inverted: cap {cap} scale {scale} score {score} \
                         gave {scaled} below {previous}"
                );
                previous = scaled;
            }
        }
    }
}

#[test]
fn hfr_rise_and_star_loss_scales_set_how_hard_a_drop_scores() {
    let mut images: Vec<_> = (0..8)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    // 16% over the reference HFR, and 30% fewer stars.
    images[3].hfr = Some(2.9);
    images[5].star_count = Some(350.0);
    let analyze = |hfr_rise: f64, star_loss: f64| {
        let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig {
            penalty_scales: PenaltyScales {
                hfr_rise,
                star_loss,
                ..Default::default()
            },
            ..Default::default()
        });
        analyzer
            .analyze(&images, psf_stacking::ids::TargetId(1), "target", "L")
            .remove(0)
    };
    let hfr_of = |sequence: &ScoredSequence, index: usize| {
        sequence.images[index].normalized_metrics.hfr.unwrap()
    };
    let stars_of = |sequence: &ScoredSequence, index: usize| {
        sequence.images[index]
            .normalized_metrics
            .star_count
            .unwrap()
    };

    let calibrated = analyze(1.0, 1.0);
    // The calibrated bands: HFR from 5% to 30% over, stars from 10% to
    // 40% under.
    assert!((hfr_of(&calibrated, 3) - (1.0 - 0.11 / 0.25)).abs() < 1e-9);
    assert!((stars_of(&calibrated, 5) - (1.0 - 0.20 / 0.30)).abs() < 1e-9);

    // Half as wide a band at 2: both drops are past the zero point.
    let strict = analyze(2.0, 2.0);
    assert_eq!(hfr_of(&strict, 3), 0.0);
    assert_eq!(stars_of(&strict, 5), 0.0);
    // Twice as wide at 0.5.
    let lenient = analyze(0.5, 0.5);
    assert!((hfr_of(&lenient, 3) - (1.0 - 0.06 / 0.50)).abs() < 1e-9);
    assert!((stars_of(&lenient, 5) - (1.0 - 0.10 / 0.60)).abs() < 1e-9);
    // Off: the drop costs nothing.
    let off = analyze(0.0, 0.0);
    assert_eq!(hfr_of(&off, 3), 1.0);
    assert_eq!(stars_of(&off, 5), 1.0);

    // The score follows the scale, and frames at the reference keep
    // theirs whatever it is.
    for index in [3, 5] {
        let scores: Vec<f64> = [&off, &lenient, &calibrated, &strict]
            .iter()
            .map(|sequence| sequence.images[index].quality_score)
            .collect();
        assert!(
            scores.windows(2).all(|pair| pair[0] >= pair[1]),
            "frame {index} scores {scores:?} must fall as the scale rises"
        );
        assert!(scores[0] > scores[3], "frame {index} scores {scores:?}");
    }
    for sequence in [&off, &lenient, &calibrated, &strict] {
        assert_eq!(hfr_of(sequence, 0), 1.0);
        assert_eq!(stars_of(sequence, 0), 1.0);
    }
}

#[test]
fn hfr_rise_and_star_loss_scales_are_clamped_like_the_others() {
    let scales = PenaltyScales {
        hfr_rise: f64::NAN,
        star_loss: 7.0,
        ..Default::default()
    }
    .normalized();
    assert_eq!(scales.hfr_rise, 1.0);
    assert_eq!(scales.star_loss, 2.0);
    let negative = PenaltyScales {
        hfr_rise: -0.0,
        ..Default::default()
    }
    .normalized();
    assert_eq!(negative.hfr_rise.to_bits(), 0.0_f64.to_bits());
}

#[test]
fn test_custom_weights() {
    let config = SequenceAnalyzerConfig {
        min_sequence_length: 3,
        quality_weights: QualityWeights {
            star_count: 0.5,
            hfr: 0.5,
            eccentricity: 0.0,
            snr: 0.0,
            background: 0.0,
            spatial: 0.0,
            transparency: 0.0,
            pointing: 0.0,
        },
        ..Default::default()
    };

    let analyzer = SequenceAnalyzer::new(config);
    let images: Vec<ImageMetrics> = (0..6)
        .map(|i| {
            make_image(
                i,
                i as i64 * 300,
                300.0 - i as f64 * 30.0,
                2.5 + i as f64 * 0.2,
            )
        })
        .collect();

    let results = analyzer.analyze(&images, psf_stacking::ids::TargetId(1), "test", "L");
    assert_eq!(results.len(), 1);

    // First frame should score better than last (more stars, lower HFR)
    assert!(
        results[0].images[0].quality_score >= results[0].images[5].quality_score,
        "First frame should score >= last: {} vs {}",
        results[0].images[0].quality_score,
        results[0].images[5].quality_score,
    );
}

#[test]
fn test_weight_normalization() {
    let weights = QualityWeights {
        star_count: 2.0,
        hfr: 2.0,
        eccentricity: 1.0,
        snr: 0.0,
        background: 0.0,
        spatial: 0.0,
        transparency: 0.0,
        pointing: 0.0,
    };
    let normalized = weights.normalized();
    let sum = normalized.star_count
        + normalized.hfr
        + normalized.eccentricity
        + normalized.snr
        + normalized.background
        + normalized.spatial
        + normalized.transparency
        + normalized.pointing;
    assert!(
        (sum - 1.0).abs() < 1e-10,
        "Normalized weights should sum to 1.0, got {}",
        sum
    );
    assert!((normalized.star_count - 0.4).abs() < 1e-10);
    assert!((normalized.hfr - 0.4).abs() < 1e-10);
    assert!((normalized.eccentricity - 0.2).abs() < 1e-10);
}

#[test]
fn test_weight_normalization_of_defaults_preserves_ratios() {
    // Defaults sum to 1.20 (the spatial weight is additive so that the
    // relative ratios of the original five metrics are unchanged);
    // normalized() rescales to 1.0.
    let weights = QualityWeights::default();
    let normalized = weights.normalized();
    let sum = normalized.star_count
        + normalized.hfr
        + normalized.eccentricity
        + normalized.snr
        + normalized.background
        + normalized.spatial
        + normalized.transparency
        + normalized.pointing;
    assert!((sum - 1.0).abs() < 1e-10, "sum should be 1.0, got {}", sum);
    // star_count : hfr ratio (0.30 : 0.25) preserved
    assert!((normalized.star_count / normalized.hfr - 0.30 / 0.25).abs() < 1e-10);
}

#[test]
fn test_weight_normalization_all_zero_returns_defaults() {
    let weights = QualityWeights {
        star_count: 0.0,
        hfr: 0.0,
        eccentricity: 0.0,
        snr: 0.0,
        background: 0.0,
        spatial: 0.0,
        transparency: 0.0,
        pointing: 0.0,
    };
    let normalized = weights.normalized();
    let defaults = QualityWeights::default();
    assert!((normalized.star_count - defaults.star_count).abs() < 1e-10);
}
