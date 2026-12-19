//! Tests of color calibration and a composition's stretch.

use super::*;
use crate::server::stack_preview::color::compose::apply_input_stretch_stack;
use crate::server::stack_preview::color::tests::*;
use crate::server::stack_preview::color::*;

fn mono(width: usize, height: usize, value: f32) -> LinearImage {
    LinearImage::new(width, height, 1, vec![value; width * height]).unwrap()
}

/// Channels a star removal emptied are calibrated with gains measured
/// on their stacks as loaded, carried through each channel's
/// normalization span, and their sky is levelled on the channels
/// themselves.
#[test]
fn star_free_channels_calibrate_from_their_stacks_as_loaded() {
    use crate::server::stack_preview::color_calibration::tests::{
        catalog, field, orientation, wcs,
    };
    let placement = color_calibration::StarPlacement {
        wcs: wcs(),
        orientation: orientation(1200, 1000),
        observation_epoch: None,
    };
    let (stacks, gaia) = field(&placement);
    let root = tempfile::tempdir().unwrap();
    let catalog = Arc::new(catalog(root.path(), &gaia));
    let mut sources = Vec::new();
    for (role, image) in RGB_ROLES.into_iter().zip(&stacks) {
        let source = channel(
            role,
            role.label(),
            &format!("stack-{}", role.label()),
            false,
        );
        let path = crate::server::stack_preview::fits_path(
            root.path(),
            &source.job_id,
            source.group_index,
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        write_processed_image_fits_f32(&path, image, &[], &[]).unwrap();
        sources.push(source);
    }
    // The processed channels: no stars left, each normalized by its own
    // span, with skies of different levels.
    let spans = [50.0f32, 100.0, 25.0];
    let skies = [0.4f32, 0.2, 0.3];
    let mut images: BTreeMap<_, _> = RGB_ROLES
        .into_iter()
        .zip(skies)
        .map(|(role, sky)| (role, mono(1200, 1000, sky)))
        .collect();
    let normalized_spans: BTreeMap<_, _> = RGB_ROLES.into_iter().zip(spans).collect();
    let transforms: BTreeMap<_, _> = RGB_ROLES
        .into_iter()
        .map(|role| (role, seiza_stacking::SimilarityTransform::IDENTITY))
        .collect();
    let outcome = calibrate_before_star_removal(
        root.path(),
        &sources,
        ChannelGrid {
            reference_role: StackColorRole::Green,
            registered_transforms: &transforms,
            normalized_spans: &normalized_spans,
        },
        &seiza_stacking::GpuOptions::cpu(),
        &mut images,
        CalibrationInputs {
            placement: &placement,
            settings: &StackColorCalibration::default(),
            open_catalog: &|| {
                Ok(crate::server::stack_preview::color_calibration::tests::opened(catalog.clone()))
            },
        },
    );
    let StackColorCalibrationOutcome::Calibrated(report) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(report.measured_before_star_removal);
    // The stacks' gains are 1/0.6 and 1/1.4; each carries by its span
    // over green's.
    let red = (1.0 / 0.6) * spans[0] / spans[1];
    let blue = (1.0 / 1.4) * spans[2] / spans[1];
    assert!((report.gains[0] - red).abs() < 0.03 * red, "{report:?}");
    assert_eq!(report.gains[1], 1.0);
    assert!((report.gains[2] - blue).abs() < 0.03 * blue, "{report:?}");
    // One gray sky.
    let level = |role| images[&role].data[0];
    let green = level(StackColorRole::Green);
    assert!((level(StackColorRole::Red) - green).abs() < 1e-5);
    assert!((level(StackColorRole::Blue) - green).abs() < 1e-5);
}

#[test]
fn a_calibration_that_cannot_run_leaves_the_channels_alone() {
    use crate::server::stack_preview::color_calibration::{plan, StackColorCalibrationSkipReason};

    let solution = crate::server::stack_preview::color_calibration::tests::solution();
    let layout = stack_orientation(64, 48, seiza_stacking::AffineTransform::IDENTITY);
    let catalog = calibration_basis(10).catalog;
    let channels = || {
        BTreeMap::from([
            (StackColorRole::Red, mono(64, 48, 0.3)),
            (StackColorRole::Green, mono(64, 48, 0.2)),
            (StackColorRole::Blue, mono(64, 48, 0.1)),
        ])
    };
    let gone = || -> Result<color_calibration::OpenedGaia, String> { Err("gone".into()) };
    let reason = |outcome: StackColorCalibrationOutcome| match outcome {
        StackColorCalibrationOutcome::Skipped(skip) => skip.reason,
        calibrated => panic!("{calibrated:?}"),
    };
    let settings = StackColorCalibration::default();

    // No solve or no catalog is known when the job is prepared.
    let no_solve = plan(
        settings,
        Some(41),
        Some(&layout),
        None,
        catalog.clone(),
        &crate::server::stack_preview::color_calibration::tests::NO_SPECTRA,
    );
    assert_eq!(
        no_solve.placement.unwrap_err().reason,
        StackColorCalibrationSkipReason::NoPlateSolve
    );

    // A catalog that has gone by the time the job runs.
    let ready = plan(
        settings,
        Some(41),
        Some(&layout),
        Some(&solution),
        catalog.clone(),
        &crate::server::stack_preview::color_calibration::tests::NO_SPECTRA,
    );
    let placement = ready.placement.as_ref().unwrap();
    let mut images = channels();
    assert_eq!(
        reason(calibrate_registered_channels(
            placement,
            &settings,
            &mut images,
            None,
            &gone
        )),
        StackColorCalibrationSkipReason::NoGaiaCatalog
    );
    assert_eq!(images, channels());

    // A layout recorded for another size of stack places nothing.
    let mismatched = stack_orientation(640, 480, seiza_stacking::AffineTransform::IDENTITY);
    let stale = plan(
        settings,
        Some(41),
        Some(&mismatched),
        Some(&solution),
        catalog,
        &crate::server::stack_preview::color_calibration::tests::NO_SPECTRA,
    );
    let unopened = || -> Result<color_calibration::OpenedGaia, String> {
        panic!("a stale layout opens no catalog")
    };
    assert_eq!(
        reason(calibrate_registered_channels(
            stale.placement.as_ref().unwrap(),
            &settings,
            &mut images,
            None,
            &unopened
        )),
        StackColorCalibrationSkipReason::Failed
    );
    assert_eq!(images, channels());

    // A composition that cannot be calibrated is still stretched, each
    // channel on its own as it would have been without calibration.
    let auto = crate::server::stack_preview::stretch::StackStretchRequest {
        model: seiza_stretch::StretchModel::AutoMtf(seiza_stretch::StretchParams::default()),
        color_strategy: seiza_stretch::ColorStrategy::Linked,
    };
    let composition = color_calibration::interleave(
        &images[&StackColorRole::Red],
        &images[&StackColorRole::Green],
        &images[&StackColorRole::Blue],
    )
    .unwrap();
    let stretched = calibrate_and_stretch_composition(
        CalibrationInputs {
            placement,
            settings: &settings,
            open_catalog: &gone,
        },
        composition.clone(),
        ReferenceRegion {
            x: 0,
            y: 0,
            width: 64,
            height: 48,
        },
        None,
        std::slice::from_ref(&auto),
        &[],
    )
    .unwrap();
    assert_eq!(
        reason(stretched.calibration.unwrap()),
        StackColorCalibrationSkipReason::NoGaiaCatalog
    );
    let unlinked = composition_stretch(std::slice::from_ref(&auto), &[], false)
        .unwrap()
        .unwrap();
    assert_eq!(
        unlinked.stages()[0].color_strategy,
        seiza_stretch::ColorStrategy::Unlinked
    );
    let (expected, _) = stretch_linear_composition(&composition, &unlinked).unwrap();
    assert_eq!(stretched.image, expected);
    assert_eq!(stretched.plans.len(), 1);
}

/// A channel of a color build with a Layered, HDR stretch: the build
/// runs the stage with no headroom, so the channel it composes stays
/// within 0 to 1 with its core's shape kept, and a registration gap
/// stays a gap.
#[test]
fn a_layered_hdr_channel_stretch_stays_within_sdr_white_in_a_color_build() {
    let stage: crate::server::stack_preview::stretch::StackStretchRequest =
        serde_json::from_value(serde_json::json!({
            "model": psf_studio_core::studio::starting_stretch("layered-hdr"),
            "color_strategy": "linked"
        }))
        .unwrap();
    let (width, height) = (128, 96);
    let stack = crate::server::stack_preview::stretch::core_test_stack(width, height);
    let (mut image, _) =
        crate::server::stack_preview::stretch::normalize_linear_image(&stack).unwrap();
    let gap = 5 * width + 70;
    image.data[gap] = f32::NAN;
    // As the build makes a channel's stack of stages.
    let stages = [stage.clone()];
    let configs = stages
        .iter()
        .map(crate::server::stack_preview::stretch::StackStretchRequest::config)
        .collect::<Vec<_>>();
    let stretch = StretchStack::new(configs).unwrap();
    let output = apply_input_stretch_stack(
        &stretch,
        &image.data,
        crate::server::stack_preview::stretch::image_shape(&image),
        |_| {},
    )
    .unwrap();
    assert_eq!(output.plans.len(), 1);
    assert!(output.data[gap].is_nan());
    let covered: Vec<f32> = output
        .data
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .collect();
    assert_eq!(covered.len(), width * height - 1);
    assert!(covered.iter().all(|value| (0.0..=1.0).contains(value)));
    let mut sorted = covered.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    assert!((median - 0.15).abs() < 0.03, "median {median}");
    // Outward from the core each sample is darker, down to the sky.
    let row = |x: usize| output.data[(height / 2) * width + x];
    for x in width / 2 + 6..width / 2 + 30 {
        assert!(row(x) > row(x + 1), "{} then {}", row(x), row(x + 1));
    }
    assert!(row(width / 2 + 6) > 0.99 && row(width / 2 + 30) < 0.6);
    let white = covered.iter().filter(|value| **value >= 0.998).count();
    // With the headroom the model stores, the core would be above 1.
    let as_stored = StretchStack::new(vec![seiza_stretch::StretchConfig {
        model: stage.model.clone(),
        ..stage.config()
    }])
    .unwrap();
    let hdr = apply_input_stretch_stack(
        &as_stored,
        &image.data,
        crate::server::stack_preview::stretch::image_shape(&image),
        |_| {},
    )
    .unwrap();
    let above = hdr.data.iter().filter(|value| **value > 1.0).count();
    assert!(above > 5 * white, "{above} above white, {white} at white");

    // Red, green and blue that share the stage are stretched together
    // on the calibrated composition, linked, through the same model.
    let rgb = color_calibration::interleave(&image, &image, &image).unwrap();
    let shared = composition_stretch(std::slice::from_ref(&stage), &[], true)
        .unwrap()
        .unwrap();
    let (composed, plans) = stretch_linear_composition(&rgb, &shared).unwrap();
    assert_eq!(plans.len(), 1);
    assert!(composed
        .data
        .iter()
        .filter(|value| value.is_finite())
        .all(|value| (0.0..=1.0).contains(value)));
}

#[test]
fn shared_channel_stretches_wait_for_the_composition_and_custom_ones_do_not() {
    let auto = || crate::server::stack_preview::stretch::StackStretchRequest {
        model: seiza_stretch::StretchModel::AutoMtf(seiza_stretch::StretchParams::default()),
        color_strategy: seiza_stretch::ColorStrategy::Linked,
    };
    let mut processing = defaults();
    for role in RGB_ROLES {
        processing.input_stretches.insert(role, vec![auto()]);
    }
    let rgb = composed_roles(StackColorKind::Rgb, None);
    assert_eq!(
        shared_input_stages(&processing, &rgb).map(|stages| stages.len()),
        Some(1)
    );
    // LRGB shares only when luminance has the same stretch too.
    let lrgb = composed_roles(StackColorKind::Lrgb, None);
    assert!(shared_input_stages(&processing, &lrgb).is_none());
    processing
        .input_stretches
        .insert(StackColorRole::Luminance, vec![auto()]);
    assert!(shared_input_stages(&processing, &lrgb).is_some());

    processing.input_stretches.insert(
        StackColorRole::Blue,
        vec![crate::server::stack_preview::stretch::StackStretchRequest {
            model: seiza_stretch::StretchModel::Identity,
            color_strategy: seiza_stretch::ColorStrategy::Linked,
        }],
    );
    assert!(shared_input_stages(&processing, &rgb).is_none());

    // No stretch on any channel is shared too: the output stages, if
    // any, stretch the calibrated composition.
    for role in RGB_ROLES {
        processing.input_stretches.insert(role, Vec::new());
    }
    assert_eq!(
        shared_input_stages(&processing, &rgb).map(|stages| stages.len()),
        Some(0)
    );
    assert!(composition_stretch(&[], &[], true).unwrap().is_none());
}
