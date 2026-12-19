//! Tests of checking a request and resolving a composition's processing.

use super::*;
use crate::server::stack_preview::color::tests::*;
use crate::server::stack_preview::color::*;
use psf_stacking::stacking::StackSkyOrientation;
use seiza_background::{BackgroundConfig, CorrectionMode};

#[test]
fn color_rc_astro_validation_rejects_foreign_roles() {
    let request: StackColorRequest = serde_json::from_value(serde_json::json!({
        "target_id":1,"kind":"rgb","processing":{"input_rc_astro":{"ha":{"steps":[{"tool":"bxt"}]}}}
    }))
    .unwrap();
    assert!(validate_request(&request).is_err());
}

#[test]
fn a_refused_rc_astro_step_from_a_card_says_which_card() {
    let message = |follows_cards| match refused_rc_astro_steps(
        StackColorRole::Oiii,
        follows_cards,
        "no schema for RC-Astro tool \"sxt\"".into(),
    ) {
        AppError::BadRequest(message) => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        message(true),
        "The OIII channel card's RC-Astro steps cannot run: no schema for RC-Astro tool \"sxt\""
    );
    assert_eq!(message(false), "no schema for RC-Astro tool \"sxt\"");
}

fn background_solution(
    outlines: Vec<psf_guard_quality::astrometry::OverlayOutlineResponse>,
) -> psf_guard_quality::astrometry::AstrometrySolutionResponse {
    use psf_guard_quality::astrometry::{
        AstrometrySolutionResponse, CatalogObjectIdentity, OverlayObjectResponse, WcsResponse,
    };
    AstrometrySolutionResponse {
        center_ra_deg: 0.0,
        center_dec_deg: 0.0,
        pixel_scale_arcsec_per_pixel: 1.0,
        matched_stars: 30,
        rms_arcsec: 0.5,
        image_width: 101,
        image_height: 101,
        wcs: WcsResponse {
            crval: [0.0, 0.0],
            crpix: [50.0, 50.0],
            cd: [[0.0, 0.0], [0.0, 0.0]],
            ctype: ["RA---TAN".into(), "DEC--TAN".into()],
            cunit: ["deg".into(), "deg".into()],
            radesys: "ICRS".into(),
            equinox: 2000.0,
        },
        footprint: Vec::new(),
        objects: vec![OverlayObjectResponse {
            identity: CatalogObjectIdentity::default(),
            name: "NGC 1499".into(),
            common_name: "California Nebula".into(),
            kind: "nebula".into(),
            mag: None,
            x: 50.0,
            y: 50.0,
            semi_major_px: 30.0,
            semi_minor_px: 18.0,
            angle_deg: Some(12.0),
            ra_deg: 0.0,
            dec_deg: 0.0,
            prominence: None,
            discovered: None,
            near_capture: None,
            distance_au: None,
            direction_pa_deg: None,
            direction_angle_deg: None,
            outlines,
        }],
        catalog_version: Some("openngc-test".into()),
        capture_time: None,
    }
}

#[test]
fn star_removal_is_refused_on_the_color_channels() {
    let request = |tool: &str| -> StackColorRequest {
        serde_json::from_value(serde_json::json!({
            "target_id": 1, "kind": "rgb",
            "processing": {"color_rc_astro": {"steps": [{"tool": tool}]}}
        }))
        .unwrap()
    };
    assert!(validate_request(&request("bxt")).is_ok());
    assert!(validate_request(&request("nxt")).is_ok());
    let AppError::BadRequest(message) = validate_request(&request("sxt")).unwrap_err() else {
        panic!("expected a bad request");
    };
    assert!(message.contains("Star removal"), "{message}");
}

#[test]
fn mosaic_rgb_lrgb_and_rgb_star_plans_use_the_artifact_solve() {
    let root = tempfile::tempdir().unwrap();
    let mut ctx = crate::server::database_context::DatabaseContext::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    );
    ctx.use_storage_for_test(root.path());
    let gaia_path = root.path().join("stars-gaia-photometry.bin");
    seiza::catalog::PhotometryCatalogBuilder::new(90, 2016.0, "test")
        .write_to(&gaia_path)
        .unwrap();
    let astrometry = psf_guard_quality::astrometry::AstrometryContext::new(
        psf_guard_quality::astrometry::AstrometryConfig {
            gaia_photometry: Some(gaia_path.display().to_string()),
            ..Default::default()
        },
    );
    let job = "a".repeat(64);
    let path = crate::server::stack_preview::fits_path(root.path(), &job, 0);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let image = LinearImage::new(1000, 800, 1, vec![100.0; 800_000]).unwrap();
    write_processed_image_fits_f32(&path, &image, &[], &[]).unwrap();
    for (kind, role) in [
        (StackColorKind::Rgb, StackColorRole::Red),
        (StackColorKind::Lrgb, StackColorRole::Luminance),
        (StackColorKind::Narrowband, StackColorRole::Ha),
    ] {
        let mut source = channel(role, "reference", &job, false);
        source.sky_orientation = Some(StackSkyOrientation::source_frame(
            1000,
            800,
            "mosaic canvas",
        ));
        let before = plan_color_calibration(
            &ctx,
            &astrometry,
            kind,
            &[source.clone()],
            StackColorCalibration::default(),
        );
        if crate::server::stack_preview::canvas_astrometry::solution(&path).is_none() {
            assert_eq!(
                before.placement.unwrap_err().reason,
                color_calibration::StackColorCalibrationSkipReason::NoMosaicSolve
            );
            crate::server::stack_preview::canvas_astrometry::tests::save_pixel_solution(&path);
        }
        let plan = plan_color_calibration(
            &ctx,
            &astrometry,
            kind,
            &[source],
            StackColorCalibration::default(),
        );
        assert!(plan.placement.is_ok());
        assert!(plan.basis.mosaic_canvas);
        assert!(plan.basis.solution_fingerprint.is_some());
        assert_eq!(plan.basis.reference_image_id, None);
    }
}

fn rc_astro_chain() -> crate::server::stack_preview::rc_astro::RcAstroProcessing {
    serde_json::from_value(serde_json::json!({
        "steps": [{"tool": "bxt", "parameters": {"sharpen_stars": 0.25}}]
    }))
    .unwrap()
}

#[test]
fn following_the_cards_replaces_each_inputs_own_tools() {
    use StackColorRole::{Blue, Green, Red};
    let mut processing = StackColorProcessing {
        input_processing: ColorInputProcessing::Channels,
        input_deconvolutions: BTreeMap::from([(Blue, deconvolution(4.0))]),
        input_rc_astro: BTreeMap::from([(Red, rc_astro_chain())]),
        ..defaults()
    };
    let followed = BTreeMap::from([
        (
            Red,
            FollowedChannelProcessing {
                deconvolution: Some(deconvolution(2.5)),
                rc_astro: None,
            },
        ),
        (
            Green,
            FollowedChannelProcessing {
                deconvolution: None,
                rc_astro: Some(rc_astro_chain()),
            },
        ),
        (Blue, FollowedChannelProcessing::default()),
    ]);
    follow_channel_cards(&mut processing, &followed);
    assert_eq!(
        processing.input_deconvolutions,
        BTreeMap::from([(Red, deconvolution(2.5))]),
        "Blue's card applied nothing, so its own deconvolution goes too"
    );
    assert_eq!(
        processing.input_rc_astro,
        BTreeMap::from([(Green, rc_astro_chain())]),
        "Red's card has no RC-Astro steps, so its own chain goes"
    );
}

#[test]
fn catalog_outline_is_preferred_for_background_protection() {
    use psf_guard_quality::astrometry::{OverlayContourResponse, OverlayOutlineResponse};
    let solution = background_solution(vec![OverlayOutlineResponse {
        geometry_id: "outline".into(),
        source_record_id: "ngc1499".into(),
        role: "catalog-extent".into(),
        quality: "catalog".into(),
        level: None,
        contours: vec![OverlayContourResponse {
            closed: true,
            points: vec![[10.0, 20.0], [90.0, 20.0], [50.0, 80.0]],
        }],
    }]);

    let orientation = stack_orientation(101, 101, seiza_stacking::AffineTransform::IDENTITY);
    let (regions, names) = background_regions_from_solution(&solution, &orientation);

    assert_eq!(names, ["California Nebula"]);
    assert!(matches!(
        regions.as_slice(),
        [ProtectedRegion::Polygon { .. }]
    ));
}

#[test]
fn background_protection_follows_the_sky_orientation_transform() {
    use psf_guard_quality::astrometry::{OverlayContourResponse, OverlayOutlineResponse};
    let solution = background_solution(vec![OverlayOutlineResponse {
        geometry_id: "outline".into(),
        source_record_id: "ngc1499".into(),
        role: "catalog-extent".into(),
        quality: "catalog".into(),
        level: None,
        contours: vec![OverlayContourResponse {
            closed: true,
            points: vec![[10.0, 20.0], [90.0, 20.0], [50.0, 80.0]],
        }],
    }]);
    let orientation = stack_orientation(
        101,
        101,
        seiza_stacking::AffineTransform {
            matrix: [[0.0, -1.0], [1.0, 0.0]],
            translation_x: 100.0,
            translation_y: 0.0,
        },
    );

    let (regions, _) = background_regions_from_solution(&solution, &orientation);

    let [ProtectedRegion::Polygon { points }] = regions.as_slice() else {
        panic!("expected one transformed polygon");
    };
    assert_eq!(points, &[[0.8, 0.1], [0.8, 0.9], [0.2, 0.5]]);
}

#[test]
fn estimated_outline_falls_back_to_projected_catalog_ellipse() {
    use psf_guard_quality::astrometry::{OverlayContourResponse, OverlayOutlineResponse};
    let solution = background_solution(vec![OverlayOutlineResponse {
        geometry_id: "estimate".into(),
        source_record_id: "ngc1499".into(),
        role: "fallback-extent".into(),
        quality: "estimated".into(),
        level: None,
        contours: vec![OverlayContourResponse {
            closed: true,
            points: vec![[10.0, 20.0], [90.0, 20.0], [50.0, 80.0]],
        }],
    }]);

    let orientation = stack_orientation(101, 101, seiza_stacking::AffineTransform::IDENTITY);
    let (regions, _) = background_regions_from_solution(&solution, &orientation);

    assert!(matches!(
        regions.as_slice(),
        [ProtectedRegion::Polygon { .. }]
    ));
}

#[test]
fn rejects_palette_shape_mismatches_before_preparing_a_job() {
    assert!(validate_request(&StackColorRequest {
        comet: false,
        combination: None,
        automatic_palette: false,
        stars: None,
        target_id: 1,
        kind: StackColorKind::Rgb,
        palette: Some(StackNarrowbandPalette::Sho),
        force: false,
        crop: StackColorCrop::None,
        processing: None,
        input_sources: BTreeMap::new(),
    })
    .is_err());
    assert!(validate_request(&StackColorRequest {
        comet: false,
        combination: None,
        automatic_palette: false,
        stars: None,
        target_id: 1,
        kind: StackColorKind::Lrgb,
        palette: Some(StackNarrowbandPalette::Sho),
        force: false,
        crop: StackColorCrop::None,
        processing: None,
        input_sources: BTreeMap::new(),
    })
    .is_err());
    assert!(validate_request(&StackColorRequest {
        comet: false,
        combination: None,
        automatic_palette: false,
        stars: None,
        target_id: 1,
        kind: StackColorKind::Narrowband,
        palette: None,
        force: false,
        crop: StackColorCrop::None,
        processing: None,
        input_sources: BTreeMap::new(),
    })
    .is_err());
}

#[test]
fn rejects_client_background_regions_and_invalid_strength() {
    let request = |extraction| StackColorRequest {
        comet: false,
        combination: None,
        automatic_palette: false,
        stars: None,
        target_id: 1,
        kind: StackColorKind::Rgb,
        palette: None,
        force: false,
        crop: StackColorCrop::None,
        input_sources: BTreeMap::new(),
        processing: Some(StackColorProcessing {
            background_extraction: Some(extraction),
            ..StackColorProcessing::default()
        }),
    };
    let mut invalid_strength = StackBackgroundExtraction {
        config: BackgroundConfig::default(),
        correction_mode: CorrectionMode::Subtract,
        strength: 1.1,
        protect_catalog_emission: true,
    };
    assert!(validate_request(&request(invalid_strength.clone())).is_err());

    invalid_strength.strength = 1.0;
    invalid_strength
        .config
        .protected_regions
        .push(ProtectedRegion::Ellipse {
            center: [0.5, 0.5],
            radii: [0.2, 0.1],
            rotation_degrees: 0.0,
        });
    assert!(validate_request(&request(invalid_strength)).is_err());
}

#[test]
fn rgb_and_lrgb_calibrate_by_default_and_narrowband_never() {
    let mut processing = defaults();
    resolve_color_calibration(StackColorKind::Rgb, false, &mut processing);
    assert_eq!(
        processing.color_calibration,
        Some(StackColorCalibration::default())
    );

    let off = StackColorCalibration {
        enabled: false,
        ..StackColorCalibration::default()
    };
    processing.color_calibration = Some(off);
    resolve_color_calibration(StackColorKind::Lrgb, false, &mut processing);
    assert_eq!(processing.color_calibration, Some(off));

    processing.color_calibration = Some(StackColorCalibration::default());
    resolve_color_calibration(StackColorKind::Narrowband, false, &mut processing);
    assert_eq!(processing.color_calibration, None);
    assert!(serde_json::to_value(&processing)
        .unwrap()
        .get("color_calibration")
        .is_none());
}

#[test]
fn rgb_branch_preserves_disabled_and_nondefault_calibration() {
    let mut processing = defaults();
    let settings = StackColorCalibration {
        enabled: false,
        neutralize_background: false,
        ..Default::default()
    };
    processing.color_calibration = Some(settings);
    resolve_color_calibration(StackColorKind::Narrowband, true, &mut processing);
    assert_eq!(processing.color_calibration, Some(settings));
    let before = serde_json::to_string(&processing).unwrap();
    processing.color_calibration.as_mut().unwrap().enabled = true;
    assert_ne!(before, serde_json::to_string(&processing).unwrap());
}
