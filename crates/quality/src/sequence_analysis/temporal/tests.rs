use super::*;
use crate::sequence_analysis::tests::*;
use crate::sequence_analysis::*;

#[test]
fn temporal_penalty_scale_tunes_the_anomaly_hit() {
    // A mid-sequence outlier draws a temporal anomaly penalty; scaling
    // it to zero removes exactly that component.
    let mut config = SequenceAnalyzerConfig::default();
    config.penalty_scales.temporal = 0.0;
    let relaxed = SequenceAnalyzer::new(config);
    let strict = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());

    let mut images: Vec<_> = (0..8)
        .map(|i| make_image(i, i as i64 * 300, 500.0, 2.5))
        .collect();
    // A sudden one-frame star-count dip mid-sequence.
    images[4].star_count = Some(250.0);

    let strict_score = strict.analyze(&images, psf_stacking::ids::TargetId(1), "t", "L")[0].images
        [4]
    .quality_score;
    let relaxed_score = relaxed.analyze(&images, psf_stacking::ids::TargetId(1), "t", "L")[0]
        .images[4]
        .quality_score;
    assert!(
        relaxed_score >= strict_score,
        "relaxed {relaxed_score} vs strict {strict_score}"
    );
}

#[test]
fn test_ewma_temporal_scores_stable() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let images: Vec<ImageMetrics> = (0..10)
        .map(|i| make_image(i, i as i64 * 300, 300.0, 2.5))
        .collect();

    let scores = analyzer.compute_temporal_scores(&images);
    // All frames are identical, so temporal scores should be 0
    for s in &scores {
        assert!(
            *s < 0.01,
            "Stable sequence should have near-zero temporal score: {}",
            s
        );
    }
}

#[test]
fn test_ewma_temporal_scores_cloud_event() {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let mut images: Vec<ImageMetrics> = (0..10)
        .map(|i| make_image(i, i as i64 * 300, 300.0, 2.5))
        .collect();

    // Simulate cloud event at frame 7: star count drops 50%, HFR rises 30%
    images[7].star_count = Some(150.0);
    images[7].hfr = Some(3.25);

    let scores = analyzer.compute_temporal_scores(&images);
    // Frame 7 should have a significantly higher temporal score
    assert!(
        scores[7] > scores[5],
        "Cloud event frame should have higher temporal score: {} vs {}",
        scores[7],
        scores[5]
    );
    assert!(
        scores[7] > 0.1,
        "Cloud event should produce notable temporal score: {}",
        scores[7]
    );
}
