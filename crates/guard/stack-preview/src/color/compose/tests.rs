//! Tests of composing the picture: registration, backgrounds, cropping and the calibrated mosaic.

use super::*;
use crate::color::prepare::{composition_label, plan_color_calibration, select_sources};
use crate::color::progress::color_progress;
use crate::color::storage::role_cache_name;
use crate::color::tests::*;
use crate::color::*;
use crate::color_steps::{fit_channel_background, fit_uses_model, refit_channel_background};
use crate::test_host::TestHost;
use crate::LatestStackPreviews;
use psf_stacking::concurrency::Stop;
use psf_stacking::ids::{ProjectId, StackTarget};
use psf_stacking::stacking::StackSkyOrientation;
use seiza_background::{BackgroundConfig, CorrectionMode, FittedModel, ModelConfig};

#[test]
fn a_comet_label_is_written_to_fits_as_ascii() {
    assert_eq!(
        fits_label("RGB · C/2025 A6 (Lemmon) over the stars"),
        "RGB - C/2025 A6 (Lemmon) over the stars"
    );
    assert_eq!(fits_label("RGB · Ætna"), "RGB - ?tna");
    assert_eq!(fits_label(&"x".repeat(80)).len(), 68);
}
#[test]
fn a_combined_rgb_recipe_keeps_one_linked_stretch_without_gaia() {
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(TestHost::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let sources: Vec<_> = [
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
        StackColorRole::Ha,
    ]
    .into_iter()
    .enumerate()
    .map(|(i, role)| {
        let id = format!("{:064x}", i + 1);
        star_stack(root, &id, (i, 0), 100.0 + i as f32 * 80.0, i * 2);
        channel(role, role_cache_name(role), &id, false)
    })
    .collect();
    let config = crate::stretch::default_linear_config();
    let stage = crate::stretch::StackStretchRequest {
        model: config.model,
        color_strategy: seiza_stretch::ColorStrategy::Linked,
    };
    let processing = StackColorProcessing {
        emission: Some(emission::EmissionProcessing {
            mode: emission::ContinuumMode::Off,
            lines: BTreeMap::from([(StackColorRole::Ha, Default::default())]),
            ..Default::default()
        }),
        color_calibration: Some(StackColorCalibration {
            enabled: false,
            ..Default::default()
        }),
        input_stretches: RGB_ROLES
            .into_iter()
            .map(|role| (role, vec![stage.clone()]))
            .collect(),
        ..Default::default()
    };
    let job = compose_rgb(
        &state,
        root,
        &sources,
        processing,
        (&"c".repeat(64), &"d".repeat(64)),
        &BTreeMap::new(),
    );
    assert_eq!(
        job.resolved_input_stretches[&StackColorRole::Red],
        job.resolved_input_stretches[&StackColorRole::Green]
    );
    assert_eq!(
        job.resolved_input_stretches[&StackColorRole::Red],
        job.resolved_input_stretches[&StackColorRole::Blue]
    );
    assert_eq!(
        phase_label(&job, StackColorProgressPhase::StretchingInputs),
        "Channel stretches run on the linear composition"
    );
}

/// The stacks are a few pixels apart, which registration would undo.
#[test]
fn channels_fused_on_one_canvas_are_not_registered() {
    use StackColorRole::{Blue, Green, Red};
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(TestHost::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let (red, green, blue) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    star_stack_on_canvas(root, &red, (0, 0), "one");
    star_stack_on_canvas(root, &green, (3, 2), "one");
    star_stack_on_canvas(root, &blue, (1, 4), "another");
    let sources = vec![
        channel(Red, "R", &red, false),
        channel(Green, "G", &green, false),
        channel(Blue, "B", &blue, false),
    ];
    let built = compose_rgb(
        &state,
        root,
        &sources,
        StackColorProcessing::default(),
        (&"a".repeat(64), &"b".repeat(64)),
        &BTreeMap::new(),
    );
    let transform = |role| {
        built
            .sources
            .iter()
            .find(|source| source.role == role)
            .and_then(|source| source.registration_transform)
            .unwrap()
    };
    let identity = seiza_stacking::SimilarityTransform::IDENTITY;
    assert_eq!(transform(Red), identity);
    assert_eq!(transform(Green), identity);
    let off_canvas = transform(Blue);
    assert!(
        (off_canvas.translation_x + 1.0).abs() < 0.2,
        "{off_canvas:?}"
    );
    assert!(
        (off_canvas.translation_y + 4.0).abs() < 0.2,
        "{off_canvas:?}"
    );
    assert_eq!(built.processed_channels, 3);
}

/// Green is binned 2×2 and red and blue are 1×1, so the picture is on red's
/// full-size grid with green's stars on red's.
#[test]
fn channels_of_different_binning_are_combined_on_the_reference_grid() {
    use StackColorRole::{Blue, Green, Red};
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(TestHost::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let (red, green, blue) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    star_stack(root, &red, (0, 0), 100.0, 0);
    star_stack(root, &green, (3, 2), 110.0, 0);
    star_stack(root, &blue, (1, 4), 90.0, 0);
    let path = crate::fits_path(root, &green, 0);
    let full = psf_studio_core::image_io::open_linear_frame(&path)
        .unwrap()
        .image;
    write_processed_image_fits_f32(&path, &full.binned(2).unwrap(), &[], &[]).unwrap();
    let sources = vec![
        channel(Red, "R", &red, false),
        channel(Green, "G", &green, false),
        channel(Blue, "B", &blue, false),
    ];
    // The memory estimate counts the unbinned stacks, whichever one is the
    // reference.
    assert_eq!(largest_source(root, &sources), 512 * 384);
    assert_eq!(largest_source(root, &sources[1..2]), 256 * 192);
    let input_id = "e".repeat(64);
    let built = compose_rgb(
        &state,
        root,
        &sources,
        extracted(1.0),
        (&"a".repeat(64), &input_id),
        &BTreeMap::new(),
    );
    let transform = |role| {
        built
            .sources
            .iter()
            .find(|source| source.role == role)
            .and_then(|source| source.registration_transform)
            .unwrap()
    };
    assert!((transform(Blue).scale - 1.0).abs() < 0.01);
    let binned = transform(Green);
    assert!((binned.scale - 2.0).abs() < 0.01, "{binned:?}");
    // The pixel of the binned stack over full-size pixels 200 and 201,
    // which are 3 to the right of red's.
    let (x, y) = binned.apply(100.0, 100.0);
    assert!(
        (x - 197.5).abs() < 0.3 && (y - 198.5).abs() < 0.3,
        "{x} {y}"
    );
    let aligned = |role| {
        psf_studio_core::image_io::open_linear_frame(color_input_fits_path(root, &input_id, role))
            .unwrap()
            .image
    };
    let (red, green) = (aligned(Red), aligned(Green));
    assert_eq!((green.width, green.height), (red.width, red.height));
}

#[test]
fn registration_before_background_extraction_finds_a_shift_under_a_steep_gradient() {
    use StackColorRole::{Blue, Green, Red};
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    let state = Arc::new(TestHost::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let (red, green, blue) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    star_stack(root, &red, (0, 0), 100.0, 0);
    star_stack(root, &green, (3, 2), 110.0, 0);
    star_stack(root, &blue, (1, 4), 90.0, 0);
    // Green carries a steep gradient, light pollution low in the sky:
    // from nothing at the left edge to 3000 ADU at the right, brighter
    // than most of its stars.
    let path = crate::fits_path(root, &green, 0);
    let mut frame = psf_studio_core::image_io::open_linear_frame(&path)
        .unwrap()
        .image;
    let width = frame.width;
    for (index, value) in frame.data.iter_mut().enumerate() {
        *value += 3000.0 * (index % width) as f32 / width as f32;
    }
    write_processed_image_fits_f32(&path, &frame, &[], &[]).unwrap();
    let sources = vec![
        channel(Red, "R", &red, false),
        channel(Green, "G", &green, false),
        channel(Blue, "B", &blue, false),
    ];

    // Registration runs on the stack as it came, gradient and all; the
    // build fails if its RMS passes MAX_REGISTRATION_RMS_PIXELS.
    let built = compose_rgb(
        &state,
        root,
        &sources,
        extracted(1.0),
        (&"a".repeat(64), &"e".repeat(64)),
        &BTreeMap::new(),
    );
    let transform = built
        .sources
        .iter()
        .find(|source| source.role == Green)
        .and_then(|source| source.registration_transform)
        .unwrap();
    let (x, y) = (transform.translation_x, transform.translation_y);
    assert!(
        (x.abs() - 3.0).abs() < 0.2 && (y.abs() - 2.0).abs() < 0.2,
        "{x} {y}"
    );
}

#[test]
#[ignore = "requires PSF_GUARD_MOSAIC_CHANNEL_DIR and PSF_GUARD_TEST_GAIA_PHOTOMETRY"]
fn real_mosaic_rgb_is_calibrated_from_its_canvas_solve() {
    let directory = PathBuf::from(std::env::var("PSF_GUARD_MOSAIC_CHANNEL_DIR").unwrap());
    let gaia = std::env::var("PSF_GUARD_TEST_GAIA_PHOTOMETRY").unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut state = TestHost::new_for_test(rusqlite::Connection::open_in_memory().unwrap());
    state.astrometry = Arc::new(psf_guard_quality::astrometry::AstrometryContext::new(
        psf_guard_quality::astrometry::AstrometryConfig {
            gaia_photometry: Some(gaia),
            ..Default::default()
        },
    ));
    let state = Arc::new(state);
    let mut ctx = crate::test_host::TestCatalog::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    );
    ctx.use_storage_for_test(root.path());
    let mut groups = Vec::new();
    for (index, filter) in ["R", "G", "B"].into_iter().enumerate() {
        let mut source = source_group(filter, index);
        source.group.target_id = StackTarget(-21);
        source.group.reference_image_id = None;
        let path = crate::fits_path(root.path(), &source.job_id, source.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(directory.join(filter).join("mosaic.fits"), &path).unwrap();
        let headers =
            psf_stacking::astrometry_headers::FitsAstrometryHeaders::from_path(&path).unwrap();
        source.group.sky_orientation = Some(StackSkyOrientation::source_frame(
            headers.width.unwrap().value as usize,
            headers.height.unwrap().value as usize,
            "mosaic canvas",
        ));
        groups.push(source);
    }
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "test".into(),
        project_id: ProjectId(21),
        updated_unix_seconds: 1,
        groups,
    };
    let targets = collect_sources(root.path(), &latest);
    let mut processing = defaults();
    processing.color_calibration = Some(StackColorCalibration::default());
    let request = StackColorRequest {
        comet: false,
        target_id: StackTarget(-21),
        kind: StackColorKind::Rgb,
        processing: Some(processing.clone()),
        combination: None,
        automatic_palette: false,
        stars: None,
        palette: None,
        force: false,
        crop: StackColorCrop::None,
        input_sources: BTreeMap::new(),
    };
    let sources = select_sources(&targets[&StackTarget(-21)], &request).unwrap();
    let reference = sources
        .iter()
        .find(|source| source.role == StackColorRole::Red)
        .unwrap();
    let path = crate::fits_path(root.path(), &reference.job_id, reference.group_index);
    crate::canvas_astrometry::ensure_in_job(
        state.as_ref(),
        &path,
        psf_stacking::concurrency::Priority::Interactive,
    )
    .unwrap();
    let plan = plan_color_calibration(
        &ctx,
        &state.astrometry,
        StackColorKind::Rgb,
        &sources,
        StackColorCalibration::default(),
    );
    assert!(plan.placement.is_ok(), "{:?}", plan.placement);
    let mut job = running_color_job(&"b".repeat(64), StackJobState::Running);
    job.database_id = "test".into();
    job.target_id = StackTarget(-21);
    job.project_id = ProjectId(21);
    job.kind = StackColorKind::Rgb;
    job.palette = None;
    job.sources = sources;
    job.processing = Some(processing);
    job.color_calibration_basis = Some(plan.basis.clone());
    assert!(state.jobs.stack_previews.insert_color(job.clone()));
    compose_color(
        &state,
        &job,
        root.path(),
        ColorPlans {
            background_regions: &BTreeMap::new(),
            rc_astro_schemas: &BTreeMap::new(),
            rc_astro_chains: &BTreeMap::new(),
            color_rc_astro: &ColorRcAstroPlan::default(),
            color_calibration: Some(&plan),
            stars_plan: None,
            comet_join: None,
        },
        &ColorStop {
            cancel: Stop::new(),
        },
    )
    .unwrap();
    let completed = state.jobs.stack_previews.get_color(&job.job_id).unwrap();
    let Some(StackColorCalibrationOutcome::Calibrated(report)) =
        completed.color_calibration.as_ref()
    else {
        panic!("{:?}", completed.color_calibration);
    };
    assert!(report.stars_used >= 20, "{report:?}");
    println!(
        "Real mosaic RGB: {} Gaia stars; gains {:?}",
        report.stars_used, report.gains
    );
}

/// Compose the local four-panel integrations on a smaller grid. Native
/// channel integration is checked separately; this checks real inter-filter
/// registration and every palette without writing eleven enormous RGB FITS.
#[test]
#[ignore = "requires PSF_GUARD_MOSAIC_CHANNEL_DIR containing R/G/B/HA/OIII/SII/mosaic.fits"]
fn heart_and_soul_color_combinations_keep_all_four_panels() {
    let directory = PathBuf::from(std::env::var("PSF_GUARD_MOSAIC_CHANNEL_DIR").unwrap());
    let cache = tempfile::tempdir().unwrap();
    let root = cache.path();
    psf_stacking::stacking::gpu::configure(psf_stacking::stacking::StackGpu {
        enabled: false,
        ..Default::default()
    });
    let export = std::env::var("PSF_GUARD_MOSAIC_EXAMPLES")
        .ok()
        .map(PathBuf::from);
    if let Some(export) = &export {
        std::fs::create_dir_all(export).unwrap();
    }
    let bin: u32 = std::env::var("PSF_GUARD_MOSAIC_COLOR_BIN")
        .ok()
        .map(|v| v.parse().unwrap())
        .unwrap_or(4);
    let mut groups = Vec::new();
    for (index, filter) in ["R", "G", "B", "HA", "OIII", "SII", "L"]
        .into_iter()
        .enumerate()
    {
        // This project has no L exposures. R supplies the luminance plane
        // solely to exercise LRGB composition with a mosaic-sized source.
        let input_filter = if filter == "L" { "R" } else { filter };
        let image = psf_studio_core::image_io::open_linear_frame(
            directory.join(input_filter).join("mosaic.fits"),
        )
        .unwrap()
        .image
        .binned(bin)
        .unwrap();
        let mut source = source_group(filter, index);
        source.group.target_id = StackTarget(-21);
        source.group.target_name = "Heart and Soul mosaic".into();
        source.group.reference_image_id = None;
        source.group.sky_orientation =
            Some(psf_stacking::stacking::StackSkyOrientation::source_frame(
                image.width,
                image.height,
                "mosaic canvas",
            ));
        let path = crate::fits_path(root, &source.job_id, source.group.index);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        write_processed_image_fits_f32(&path, &image, &[], &[]).unwrap();
        groups.push(source);
    }
    let latest = LatestStackPreviews {
        schema_version: 1,
        database_id: "db-test".into(),
        project_id: ProjectId(21),
        updated_unix_seconds: 1,
        groups,
    };
    let targets = collect_sources(root, &latest);
    let state = Arc::new(TestHost::new_for_test(
        rusqlite::Connection::open_in_memory().unwrap(),
    ));
    let variants = [(StackColorKind::Rgb, None), (StackColorKind::Lrgb, None)]
        .into_iter()
        .chain(
            StackNarrowbandPalette::all(true)
                .into_iter()
                .map(|palette| (StackColorKind::Narrowband, Some(palette))),
        );
    let variants = variants
        .map(|(kind, palette)| (kind, palette, false, false))
        .chain([
            (
                StackColorKind::Narrowband,
                Some(StackNarrowbandPalette::Sho),
                true,
                false,
            ),
            (
                StackColorKind::Narrowband,
                Some(StackNarrowbandPalette::Sho),
                true,
                true,
            ),
            (
                StackColorKind::Narrowband,
                Some(StackNarrowbandPalette::Hoo),
                true,
                true,
            ),
        ]);
    for (index, (kind, palette, shared, balanced)) in variants.enumerate() {
        let processing = shared.then(|| {
            let mut processing = state.default_color_processing();
            processing.color_calibration = None;
            processing.narrowband = Some(narrowband::NarrowbandProcessing {
                shared_stretch: true,
                balance: balanced.then(|| seiza_compose::NarrowbandBalanceOptions {
                    has_sii: palette.is_some_and(StackNarrowbandPalette::requires_sii),
                    ..Default::default()
                }),
                ..Default::default()
            });
            processing
        });
        let request = StackColorRequest {
            comet: false,
            combination: None,
            automatic_palette: false,
            stars: None,
            target_id: StackTarget(-21),
            kind,
            palette,
            force: false,
            crop: StackColorCrop::None,
            processing,
            input_sources: BTreeMap::new(),
        };
        let sources = select_sources(&targets[&StackTarget(-21)], &request).unwrap();
        let reference = sources
            .iter()
            .find(|source| source.role == reference_role(kind))
            .unwrap();
        let reference_image = load_source_frame(root, reference).unwrap().image;
        let expected = (reference_image.width, reference_image.height);
        drop(reference_image);
        let mut job = running_color_job(&format!("{:064x}", index + 100), StackJobState::Running);
        job.kind = kind;
        job.palette = palette;
        job.target_id = StackTarget(-21);
        job.project_id = ProjectId(21);
        job.target_name = "Heart and Soul mosaic".into();
        job.label = composition_label(kind, palette).into();
        job.processing = request.processing.clone();
        job.progress = color_progress(sources.len(), job.processing.as_ref());
        job.sources = sources;
        assert!(state.jobs.stack_previews.insert_color(job.clone()));
        compose_color(
            &state,
            &job,
            root,
            ColorPlans {
                background_regions: &BTreeMap::new(),
                rc_astro_schemas: &BTreeMap::new(),
                rc_astro_chains: &BTreeMap::new(),
                color_rc_astro: &ColorRcAstroPlan::default(),
                color_calibration: None,
                stars_plan: None,
                comet_join: None,
            },
            &ColorStop {
                cancel: Stop::new(),
            },
        )
        .unwrap();
        let image =
            psf_studio_core::image_io::open_linear_frame(color_fits_path(root, &job.job_id))
                .unwrap()
                .image;
        assert_eq!(
            (image.width, image.height),
            expected,
            "{} must retain the complete reference canvas",
            job.label
        );
        assert_eq!(image.channels, 3);
        assert!(
            image.width > 2700 && image.height > 1800,
            "{}: {} × {}",
            job.label,
            image.width,
            image.height
        );
        if let Some(export) = &export {
            let suffix = if balanced {
                "-balanced"
            } else if shared {
                "-shared"
            } else {
                ""
            };
            let name = format!("{}{suffix}", job.label.to_ascii_lowercase());
            std::fs::copy(
                color_preview_path(root, &job.job_id),
                export.join(format!("{name}.png")),
            )
            .unwrap();
            std::fs::write(
                export.join(format!("{name}-request.json")),
                serde_json::to_vec_pretty(&request).unwrap(),
            )
            .unwrap();
            std::fs::write(
                export.join(format!("{name}-report.json")),
                serde_json::to_vec_pretty(
                    &state.jobs.stack_previews.get_color(&job.job_id).unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
        }
        eprintln!("{}: {} × {}", job.label, image.width, image.height);
    }
}

#[test]
fn protected_background_fit_retries_without_regions_after_any_error() {
    let values = (0..64 * 64)
        .map(|index| {
            let x = (index % 64) as f32 / 63.0;
            let y = (index / 64) as f32 / 63.0;
            0.1 + x * 0.02 + y * 0.03
        })
        .collect();
    let image = LinearImage::new(64, 64, 1, values).unwrap();
    let whole_image = ProtectedRegion::Polygon {
        points: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
    };
    let mut fallback_messages = Vec::new();
    let extraction = StackBackgroundExtraction {
        config: BackgroundConfig::default(),
        correction_mode: CorrectionMode::Subtract,
        strength: 1.0,
        protect_catalog_emission: true,
    };

    let (fit, fallback) =
        fit_channel_background(&image, &extraction, vec![whole_image.clone()], |error| {
            fallback_messages.push(error.to_string())
        })
        .unwrap();

    assert!(fallback.is_some());
    assert_eq!(fallback_messages, fallback.into_iter().collect::<Vec<_>>());
    assert_eq!(fit.diagnostics.protected_regions, 0);

    let (unprotected_fit, fallback) = fit_channel_background(
        &image,
        &StackBackgroundExtraction {
            protect_catalog_emission: false,
            ..extraction
        },
        vec![whole_image],
        |_| panic!("disabled protection must not need a fallback"),
    )
    .unwrap();
    assert!(fallback.is_none());
    assert_eq!(unprotected_fit.diagnostics.protected_regions, 0);
}

#[test]
fn color_channels_share_one_background_model() {
    let (width, height) = (96, 64);
    // A deterministic ripple stands in for sky noise.
    let ripple = |x: usize, y: usize| ((x * 7 + y * 13) % 11) as f32 * 2.0e-4;
    let curved = LinearImage::new(
        width,
        height,
        1,
        (0..width * height)
            .map(|index| {
                let (x, y) = (index % width, index / width);
                let nx = x as f32 / (width - 1) as f32 * 2.0 - 1.0;
                let ny = y as f32 / (height - 1) as f32 * 2.0 - 1.0;
                0.2 - 0.05 * (nx * nx + ny * ny) + ripple(x, y)
            })
            .collect(),
    )
    .unwrap();
    let flat = LinearImage::new(
        width,
        height,
        1,
        (0..width * height)
            .map(|index| 0.2 + ripple(index % width, index / width))
            .collect(),
    )
    .unwrap();
    let extraction = StackBackgroundExtraction {
        config: BackgroundConfig {
            model: ModelConfig::Automatic {
                max_degree: 2,
                ridge: 1.0e-8,
                rbf_smoothing: 0.01,
                max_control_points: 192,
                allow_radial_basis: false,
                minimum_improvement: 0.08,
            },
            samples_per_axis: 12,
            sample_radius: Some(1),
            search_steps: 0,
            ..BackgroundConfig::default()
        },
        correction_mode: CorrectionMode::Subtract,
        strength: 1.0,
        protect_catalog_emission: false,
    };
    let no_fallback = |_: &str| panic!("unprotected fits need no fallback");
    let (curved_fit, _) =
        fit_channel_background(&curved, &extraction, Vec::new(), no_fallback).unwrap();
    let (flat_fit, _) =
        fit_channel_background(&flat, &extraction, Vec::new(), no_fallback).unwrap();
    assert!(matches!(
        curved_fit.model,
        FittedModel::Polynomial { degree: 2, .. }
    ));
    assert!(matches!(
        flat_fit.model,
        FittedModel::Polynomial { degree: 0, .. }
    ));

    let shared =
        seiza_background::select_shared_model(&extraction.config.model, &[&curved_fit, &flat_fit])
            .unwrap();
    assert!(fit_uses_model(&curved_fit, &shared));
    assert!(!fit_uses_model(&flat_fit, &shared));

    let refit =
        refit_channel_background(&flat, &extraction, Vec::new(), &flat_fit, &shared).unwrap();
    assert!(fit_uses_model(&refit, &shared));
    let selection = refit.diagnostics.model_selection.as_ref().unwrap();
    assert_eq!(selection.selected, "polynomial_2");
    assert_eq!(
        selection.candidates,
        flat_fit
            .diagnostics
            .model_selection
            .as_ref()
            .unwrap()
            .candidates
    );
}

/// Each channel's clipped map reaches the reference grid through the
/// transform that registered the channel, and where several clipped the
/// largest share wins. Luminance carries no colour and is left out, and
/// a channel without a map adds nothing.
#[test]
fn channels_clipped_maps_meet_on_the_reference_grid_at_their_largest_share() {
    let root = tempfile::tempdir().unwrap();
    let (width, height) = (16, 12);
    let write = |job: &str, at: (usize, usize), share: f32| {
        let mut data = vec![0.0; width * height];
        data[at.1 * width + at.0] = share;
        let path = crate::clipped_path(root.path(), job, 0);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let map = LinearImage::new(width, height, 1, data).unwrap();
        crate::write_clipped(&path, Some(&map)).unwrap();
    };
    write("red", (5, 5), 0.4);
    write("green", (5, 5), 0.9);
    write("blue", (3, 2), 1.0);
    write("luminance", (8, 8), 1.0);
    let sources = [
        channel(StackColorRole::Luminance, "L", "luminance", false),
        channel(StackColorRole::Red, "R", "red", false),
        channel(StackColorRole::Green, "G", "green", false),
        channel(StackColorRole::Blue, "B", "blue", false),
        channel(StackColorRole::Ha, "Ha", "unclipped", false),
    ];
    let identity = seiza_stacking::SimilarityTransform::IDENTITY;
    let shifted = seiza_stacking::SimilarityTransform {
        translation_x: 2.0,
        ..identity
    };
    let registered = BTreeMap::from([
        (StackColorRole::Luminance, identity),
        (StackColorRole::Red, identity),
        (StackColorRole::Green, identity),
        (StackColorRole::Blue, shifted),
        (StackColorRole::Ha, identity),
    ]);
    let cpu = seiza_stacking::GpuOptions::cpu();
    let map = clipped_on_reference(root.path(), &sources, &registered, (width, height), &cpu)
        .expect("three colour channels kept maps");
    let at = |x: usize, y: usize| map.data[y * width + x];
    assert_eq!(at(5, 5), 0.9);
    assert_eq!(at(5, 2), 1.0, "blue's core moves with its registration");
    assert_eq!(at(3, 2), 0.0);
    assert_eq!(at(8, 8), 0.0, "luminance is left out");
    assert!(map.data.iter().all(|share| share.is_finite()));
    assert!(clipped_on_reference(
        root.path(),
        &[channel(StackColorRole::Red, "R", "unclipped", false)],
        &registered,
        (width, height),
        &cpu,
    )
    .is_none());
}

#[test]
fn cached_color_inputs_retain_channel_registration() {
    let transform = seiza_stacking::SimilarityTransform {
        scale: 1.01,
        rotation_radians: 0.02,
        translation_x: 3.0,
        translation_y: -4.0,
    };
    let cached = CachedColorInputs {
        raw_linear: false,
        schema_version: COLOR_INPUT_CACHE_VERSION,
        input_id: "input".into(),
        roles: vec![StackColorRole::Red, StackColorRole::Green],
        registered_transforms: BTreeMap::from([
            (
                StackColorRole::Red,
                seiza_stacking::SimilarityTransform::IDENTITY,
            ),
            (StackColorRole::Green, transform),
        ]),
        resolved_backgrounds: BTreeMap::new(),
        background_protection_fallbacks: BTreeMap::new(),
        resolved_deconvolutions: BTreeMap::new(),
        resolved_rc_astro: BTreeMap::new(),
        normalized_spans: BTreeMap::new(),
    };

    let encoded = serde_json::to_vec(&cached).unwrap();
    let decoded = serde_json::from_slice::<CachedColorInputs>(&encoded).unwrap();

    assert_eq!(
        decoded.registered_transforms[&StackColorRole::Green],
        transform
    );
}

#[test]
fn input_stretches_keep_registration_gaps_for_color_cropping() {
    let covered = |left: usize, top: usize| {
        let data = (0..8 * 8)
            .map(|index| {
                let x = index % 8;
                let y = index / 8;
                if x < left || y < top {
                    f32::NAN
                } else {
                    0.25
                }
            })
            .collect::<Vec<_>>();
        LinearImage::new(8, 8, 1, data).unwrap()
    };
    let stretch = StretchStack::new(vec![
        crate::stretch::display_identity_config(),
        crate::stretch::display_identity_config(),
    ])
    .unwrap();
    let green = apply_input_stretch_stack(
        &stretch,
        &covered(2, 0).data,
        ImageShape::new(8, 8, 1),
        |_| {},
    )
    .unwrap();
    let blue = apply_input_stretch_stack(
        &stretch,
        &covered(0, 3).data,
        ImageShape::new(8, 8, 1),
        |_| {},
    )
    .unwrap();
    assert_eq!(green.plans.len(), 2);
    assert!(green.data[0].is_nan());
    assert_eq!(green.data[2], 0.25);
    assert!(blue.data[0].is_nan());

    let green = LinearImage::new(8, 8, 1, green.data).unwrap();
    let blue = LinearImage::new(8, 8, 1, blue.data).unwrap();
    let composition = combine_rgb(
        &covered(0, 0),
        &green,
        &blue,
        &ColorOptions {
            normalization: ColorNormalization::None,
            crop: ColorCrop::Bounds,
            ..ColorOptions::default()
        },
    )
    .unwrap();
    let report = composition.crop.expect("a cropped composition");
    assert_eq!((report.region.x, report.region.y), (2, 3));
    assert_eq!((report.region.width, report.region.height), (6, 5));
}
