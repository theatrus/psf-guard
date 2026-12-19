//! Helpers the sequence analysis tests share, and tests of what the module itself holds.

use super::*;

pub(super) fn make_image(id: i32, ts: i64, stars: f64, hfr: f64) -> ImageMetrics {
    ImageMetrics {
        pixel_domain: PixelDomain::Raw,
        image_id: psf_stacking::ids::ImageId(id),
        timestamp: Some(ts),
        session_id: None,
        capture_profile: None,
        instrument: None,
        star_count: Some(stars),
        hfr: Some(hfr),
        eccentricity: None,
        snr: None,
        background: None,
        camera_temp: None,
        camera_target_temp: None,
        dead_cell_fraction: None,
        bg_cell_spread: None,
        transparency: None,
        extinction_cell_fraction: None,
        star_cell_drop_fraction: None,
        bg_cell_rise_fraction: None,
        bg_cell_fall_fraction: None,
        bg_glow_max: None,
        astrometry: None,
        satellite: None,
        spatial_evidence: None,
        scan_stars: None,
        own_stars: None,
        stars: None,
        fallback_stars: None,
    }
}

/// Frames `ids` of one night starting at `day`, every frame at `hfr`.
pub(super) fn night(ids: std::ops::Range<i32>, day: i64, hfr: f64) -> Vec<ImageMetrics> {
    ids.map(|id| make_image(id, day * 86_400 + id as i64 * 300, 500.0, hfr))
        .collect()
}

pub(super) fn make_full_image(
    id: i32,
    ts: i64,
    stars: f64,
    hfr: f64,
    bg: f64,
    snr: f64,
    ecc: f64,
) -> ImageMetrics {
    ImageMetrics {
        pixel_domain: PixelDomain::Raw,
        image_id: psf_stacking::ids::ImageId(id),
        timestamp: Some(ts),
        session_id: None,
        capture_profile: None,
        instrument: None,
        star_count: Some(stars),
        hfr: Some(hfr),
        eccentricity: Some(ecc),
        snr: Some(snr),
        background: Some(bg),
        camera_temp: None,
        camera_target_temp: None,
        dead_cell_fraction: None,
        bg_cell_spread: None,
        transparency: None,
        extinction_cell_fraction: None,
        star_cell_drop_fraction: None,
        bg_cell_rise_fraction: None,
        bg_cell_fall_fraction: None,
        bg_glow_max: None,
        astrometry: None,
        satellite: None,
        spatial_evidence: None,
        scan_stars: None,
        own_stars: None,
        stars: None,
        fallback_stars: None,
    }
}

pub(super) fn make_spatial_image(
    id: i32,
    ts: i64,
    stars: f64,
    hfr: f64,
    dead: f64,
    bg_spread: f64,
) -> ImageMetrics {
    ImageMetrics {
        pixel_domain: PixelDomain::Raw,
        image_id: psf_stacking::ids::ImageId(id),
        timestamp: Some(ts),
        session_id: None,
        capture_profile: None,
        instrument: None,
        star_count: Some(stars),
        hfr: Some(hfr),
        eccentricity: None,
        snr: None,
        background: None,
        camera_temp: None,
        camera_target_temp: None,
        dead_cell_fraction: Some(dead),
        bg_cell_spread: Some(bg_spread),
        transparency: None,
        extinction_cell_fraction: None,
        star_cell_drop_fraction: None,
        bg_cell_rise_fraction: None,
        bg_cell_fall_fraction: None,
        bg_glow_max: None,
        astrometry: None,
        satellite: None,
        spatial_evidence: None,
        scan_stars: None,
        own_stars: None,
        stars: None,
        fallback_stars: None,
    }
}

/// Clean spatial frame with photometric signals attached.
pub(super) fn make_photometric_image(
    id: i32,
    ts: i64,
    transparency: f64,
    extinction: f64,
    star_cell_drop: f64,
    bg_cell_rise: f64,
) -> ImageMetrics {
    let mut m = make_spatial_image(id, ts, 4700.0, 2.55, 0.02, 0.05);
    m.transparency = Some(transparency);
    m.extinction_cell_fraction = Some(extinction);
    m.star_cell_drop_fraction = Some(star_cell_drop);
    m.bg_cell_rise_fraction = Some(bg_cell_rise);
    m.bg_cell_fall_fraction = Some(0.0);
    m
}

pub(super) fn scanned(
    mut image: ImageMetrics,
    stars: Option<f64>,
    hfr: Option<f64>,
) -> ImageMetrics {
    image.scan_stars = Some(StarMeasure {
        star_count: stars,
        hfr,
    });
    image
}

/// Ten Ha frames as the Teddy Bear rig records them: the capture software
/// changed scale between nights (about 260 stars, then about 1100) while
/// the scan counted about 600 throughout.
pub(super) fn two_scale_nights() -> Vec<ImageMetrics> {
    (0..10)
        .map(|i| {
            let catalog = if i < 5 { 260.0 } else { 1100.0 };
            scanned(
                make_image(i, i as i64 * 300, catalog, 2.0),
                Some(600.0 + i as f64),
                Some(3.2),
            )
        })
        .collect()
}

pub(super) fn assert_all_good(images: &[ImageMetrics]) {
    let analyzer = SequenceAnalyzer::new(SequenceAnalyzerConfig::default());
    let sequence = &analyzer.analyze(images, psf_stacking::ids::TargetId(1), "target", "Ha")[0];
    for result in &sequence.images {
        assert!(
            result.quality_score > 0.9,
            "frame {} scored {}",
            result.image_id,
            result.quality_score
        );
    }
}

#[test]
fn a_scanned_set_is_scored_on_the_scan_counts_whatever_the_catalog_says() {
    assert_all_good(&two_scale_nights());
}

/// Six frames as issue #1052 reported them: N.I.N.A. (Hocus Focus)
/// recorded about 4500 stars at HFR 1.43; the scan counted about 930 at
/// HFR 3.46.
pub(super) fn two_detector_frames() -> Vec<ImageMetrics> {
    (0..6)
        .map(|i| {
            let image = make_image(i, i as i64 * 300, 4516.0, 1.43);
            scanned(image, Some(934.0), Some(3.457553288787262))
        })
        .collect()
}
