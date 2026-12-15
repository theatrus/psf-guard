use super::*;
use crate::sequence_analysis::tests::*;
use crate::sequence_analysis::*;

#[test]
fn satellite_penalty_scale_tunes_the_trail_hit() {
    let satellite = SatelliteFrameMetrics {
        pixel_aligned_count: 1,
        pixel_aligned_high_risk_count: 1,
        reject_recommended: true,
        ..Default::default()
    };
    // Built-in cap is 0.35; scaling moves the hit around it.
    assert_eq!(apply_satellite_score(0.95, Some(&satellite), 1.0), 0.35);
    assert_eq!(apply_satellite_score(0.95, Some(&satellite), 0.0), 0.95);
    let half = apply_satellite_score(0.95, Some(&satellite), 0.5);
    assert!((half - 0.65).abs() < 1e-12, "got {half}");
    // Prediction-only evidence is never penalized, whatever the scale.
    let prediction_only = SatelliteFrameMetrics {
        pixel_aligned_count: 0,
        ..Default::default()
    };
    assert_eq!(
        apply_satellite_score(0.95, Some(&prediction_only), 2.0),
        0.95
    );
}

#[test]
fn test_percentile_interpolates() {
    let values: Vec<f64> = (1..=100).map(|x| x as f64).collect();
    assert_eq!(percentile(&values, 0.0), Some(1.0));
    assert_eq!(percentile(&values, 1.0), Some(100.0));
    assert_eq!(percentile(&values, 0.5), Some(50.5));
}

#[test]
fn test_percentile_identical() {
    let values = vec![5.0, 5.0, 5.0, 5.0];
    assert_eq!(percentile(&values, 0.1), Some(5.0));
    assert_eq!(percentile(&values, 0.9), Some(5.0));
}

#[test]
fn test_percentile_empty() {
    let values: Vec<f64> = vec![];
    assert_eq!(percentile(&values, 0.5), None);
}

#[test]
fn test_normalize_higher_better() {
    let values = vec![
        Some(100.0),
        Some(200.0),
        Some(300.0),
        Some(400.0),
        Some(500.0),
    ];
    let normalized =
        score_relative_higher_better(&values, RelativeMetricTolerance::new(0.10, 0.40));

    // 500 should be the best (1.0), 100 the worst (0.0)
    assert!(normalized[4].unwrap() > normalized[0].unwrap());
    // The best value should be close to 1.0
    assert!(normalized[4].unwrap() >= 0.9);
}

#[test]
fn test_normalize_lower_better() {
    let values = vec![Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)];
    let normalized = score_relative_lower_better(&values, RelativeMetricTolerance::new(0.05, 0.30));

    // 1.0 should be the best (close to 1.0), 5.0 the worst (close to 0.0)
    assert!(normalized[0].unwrap() > normalized[4].unwrap());
    assert!(normalized[0].unwrap() >= 0.9);
}

#[test]
fn test_normalize_all_identical() {
    let values = vec![Some(3.0), Some(3.0), Some(3.0)];
    let normalized =
        score_relative_higher_better(&values, RelativeMetricTolerance::new(0.10, 0.40));
    for v in &normalized {
        assert_eq!(v.unwrap(), 1.0);
    }
}

#[test]
fn test_normalize_with_nones() {
    let values = vec![Some(100.0), None, Some(300.0), None, Some(500.0)];
    let normalized =
        score_relative_higher_better(&values, RelativeMetricTolerance::new(0.10, 0.40));

    assert!(normalized[0].is_some());
    assert!(normalized[1].is_none());
    assert!(normalized[2].is_some());
    assert!(normalized[3].is_none());
    assert!(normalized[4].is_some());
}

#[test]
fn test_weighted_sum_available() {
    let items = [
        (Some(0.8), 0.3),
        (None, 0.25),
        (Some(0.6), 0.10),
        (None, 0.25),
        (Some(0.9), 0.10),
    ];
    let (sum, weight) = weighted_sum_available(&items);
    let expected_sum = 0.8 * 0.3 + 0.6 * 0.10 + 0.9 * 0.10;
    let expected_weight = 0.3 + 0.10 + 0.10;
    assert!((sum - expected_sum).abs() < 1e-10);
    assert!((weight - expected_weight).abs() < 1e-10);
}

#[test]
fn test_weight_redistribution_with_missing_metrics() {
    // When some metrics are None, weighted_sum_available divides by total
    // available weight, effectively redistributing proportionally
    let items_all = [
        (Some(0.8), 0.3),
        (Some(0.7), 0.25),
        (Some(0.6), 0.10),
        (Some(0.9), 0.25),
        (Some(0.5), 0.10),
    ];
    let (sum_all, weight_all) = weighted_sum_available(&items_all);
    let score_all = sum_all / weight_all;

    // With two metrics missing
    let items_partial = [
        (Some(0.8), 0.3),
        (Some(0.7), 0.25),
        (None, 0.10),
        (None, 0.25),
        (Some(0.5), 0.10),
    ];
    let (sum_partial, weight_partial) = weighted_sum_available(&items_partial);
    let score_partial = sum_partial / weight_partial;

    // Both should produce a score between 0.0 and 1.0
    assert!((0.0..=1.0).contains(&score_all));
    assert!((0.0..=1.0).contains(&score_partial));
    // Weight redistribution means remaining weights are scaled up proportionally
    assert!(
        (weight_partial - 0.65).abs() < 1e-10,
        "Available weight should be 0.3+0.25+0.10=0.65, got {}",
        weight_partial
    );
}

#[test]
fn test_best_value_higher_better() {
    let images = vec![
        make_image(1, 100, 200.0, 2.5),
        make_image(2, 200, 350.0, 2.3),
        make_image(3, 300, 100.0, 2.8),
    ];
    let best = best_value(&images, |i| i.star_count, true);
    assert_eq!(best, Some(350.0));
}

#[test]
fn test_best_value_lower_better() {
    let images = vec![
        make_image(1, 100, 200.0, 2.5),
        make_image(2, 200, 350.0, 2.3),
        make_image(3, 300, 100.0, 2.8),
    ];
    let best = best_value(&images, |i| i.hfr, false);
    assert_eq!(best, Some(2.3));
}
