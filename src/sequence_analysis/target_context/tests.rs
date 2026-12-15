use super::*;

#[test]
fn catalog_context_keeps_only_large_emission_regions_in_frame() {
    use crate::astrometry::{
        AstrometrySolutionResponse, CatalogObjectIdentity, OverlayObjectResponse, WcsResponse,
    };

    let object =
        |name: &str, kind: &str, major: f64, minor: f64, x: f64, y: f64| OverlayObjectResponse {
            identity: CatalogObjectIdentity::default(),
            name: name.to_string(),
            common_name: String::new(),
            kind: kind.to_string(),
            mag: None,
            x,
            y,
            semi_major_px: major,
            semi_minor_px: minor,
            angle_deg: None,
            ra_deg: 0.0,
            dec_deg: 0.0,
            prominence: None,
            discovered: None,
            near_capture: None,
            distance_au: None,
            direction_pa_deg: None,
            direction_angle_deg: None,
            outlines: Vec::new(),
        };
    let solution = AstrometrySolutionResponse {
        center_ra_deg: 0.0,
        center_dec_deg: 0.0,
        pixel_scale_arcsec_per_pixel: 1.5,
        matched_stars: 100,
        rms_arcsec: 1.0,
        image_width: 9576,
        image_height: 6388,
        wcs: WcsResponse {
            crval: [0.0, 0.0],
            crpix: [0.0, 0.0],
            cd: [[0.0, 0.0], [0.0, 0.0]],
            ctype: ["RA---TAN".to_string(), "DEC--TAN".to_string()],
            cunit: ["deg".to_string(), "deg".to_string()],
            radesys: "ICRS".to_string(),
            equinox: 2000.0,
        },
        footprint: Vec::new(),
        objects: vec![
            object("NGC 1499", "nebula", 3200.0, 900.0, 5900.0, 3500.0),
            object("small PN", "planetary-nebula", 25.0, 20.0, 4000.0, 3000.0),
            object("LDN 1449", "dark-nebula", 2100.0, 1000.0, 1000.0, 3000.0),
            object("off-frame nebula", "nebula", 1000.0, 800.0, -5000.0, 3000.0),
        ],
        catalog_version: None,
        capture_time: None,
    };

    let regions = cataloged_extended_emission(&solution);
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].name, "NGC 1499");
}

#[test]
fn a_half_turn_is_the_same_framing() {
    assert!((wrap_half_turn(180.0)).abs() < 1e-9);
    assert!((wrap_half_turn(-180.0)).abs() < 1e-9);
    assert!((wrap_half_turn(93.0) - (-87.0)).abs() < 1e-9);
    assert!((wrap_half_turn(-93.0) - 87.0).abs() < 1e-9);
    // Three frames near 10°, one flipped to 190°, one skewed to 16°:
    // the flipped frame is at the center, the skewed one six degrees off.
    let center = half_turn_median(&[10.0, 10.2, 190.1, 9.9, 16.0]);
    assert!(wrap_half_turn(center - 10.0).abs() < 0.3, "center {center}");
    assert!(wrap_half_turn(190.1 - center).abs() < 0.3);
    assert!((wrap_half_turn(16.0 - center) - 6.0).abs() < 0.3);
}

#[test]
fn rotation_runs_split_where_the_angle_moves_and_stay_cheap_on_long_sessions() {
    let runs = rotation_runs(&[0.0, 0.1, -0.1, 5.0, 5.2, 4.9, 0.05], 2.0);
    assert_eq!(runs.len(), 3);
    assert_eq!((runs[0].0, runs[0].1), (0, 2));
    assert_eq!((runs[1].0, runs[1].1), (3, 5));
    assert!((runs[1].2 - 5.0).abs() < 0.3);
    assert_eq!((runs[2].0, runs[2].1), (6, 6));
    // Across the half-turn seam the run holds together.
    let runs = rotation_runs(&[89.5, -89.5, 89.8, -89.9], 2.0);
    assert_eq!(runs.len(), 1);
    // Two thousand steady frames with jitter: one run, in well under a second.
    let steady: Vec<f64> = (0..2000)
        .map(|i| 35.0 + ((i * 7) % 11) as f64 * 0.01)
        .collect();
    let started = std::time::Instant::now();
    let runs = rotation_runs(&steady, 2.0);
    assert_eq!(runs.len(), 1);
    assert!((runs[0].2 - 35.05).abs() < 0.1, "center {}", runs[0].2);
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
}
