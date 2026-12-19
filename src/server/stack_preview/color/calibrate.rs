//! Color calibration and the stretch of a composition.

use super::super::color_calibration;
use super::super::color_calibration::{StackColorCalibration, StackColorCalibrationOutcome};
use super::inputs::load_source_frame;
use super::progress::ColorProgressTracker;
use super::{
    StackColorKind, StackColorProcessing, StackColorProgressPhase, StackColorSource,
    StackNarrowbandPalette,
};
use crate::server::stack_preview::host::StackHost;
use psf_studio_core::color::StackColorRole;
use seiza_stacking::{resample_to_reference_with_gpu, LinearImage, ReferenceRegion};
use seiza_stretch::StretchStack;
use std::collections::BTreeMap;
use std::path::Path as FsPath;

pub(super) const RGB_ROLES: [StackColorRole; 3] = [
    StackColorRole::Red,
    StackColorRole::Green,
    StackColorRole::Blue,
];

/// The Gaia photometry catalog Seiza reads, or why it cannot.
pub(super) type OpenCatalog<'a> = &'a dyn Fn() -> Result<color_calibration::OpenedGaia, String>;

/// What a color calibration measures against: where the stars are, the
/// settings, and how to open the star catalog.
#[derive(Clone, Copy)]
pub(super) struct CalibrationInputs<'a> {
    pub(super) placement: &'a color_calibration::StarPlacement,
    pub(super) settings: &'a StackColorCalibration,
    pub(super) open_catalog: OpenCatalog<'a>,
}

/// How each channel maps onto the reference channel's grid: its
/// registration, and the span it was normalized by.
#[derive(Clone, Copy)]
pub(super) struct ChannelGrid<'a> {
    pub(super) reference_role: StackColorRole,
    pub(super) registered_transforms:
        &'a BTreeMap<StackColorRole, seiza_stacking::SimilarityTransform>,
    pub(super) normalized_spans: &'a BTreeMap<StackColorRole, f32>,
}

/// Calibrate the registered R, G and B channels in place, on the grid every
/// channel is registered to, before anything stretches them: for LRGB,
/// whose luminance joins after, and for channels with stretches of their
/// own. A calibration that cannot run leaves them as they were.
pub(super) fn calibrate_registered_channels(
    placement: &color_calibration::StarPlacement,
    settings: &StackColorCalibration,
    images: &mut BTreeMap<StackColorRole, LinearImage>,
    clipped: Option<&LinearImage>,
    open_catalog: OpenCatalog<'_>,
) -> StackColorCalibrationOutcome {
    use color_calibration::StackColorCalibrationSkipReason as Reason;

    let grid = images
        .get(&StackColorRole::Red)
        .map(|image| (image.width, image.height));
    if grid
        != Some((
            placement.orientation.output_width,
            placement.orientation.output_height,
        ))
    {
        return StackColorCalibrationOutcome::skipped(
            Reason::Failed,
            "The reference stack's sky layout does not match its pixels; rebuild it",
        );
    }
    let wcs = match placement.wcs_on(None) {
        Ok(wcs) => wcs,
        Err(error) => return StackColorCalibrationOutcome::skipped(Reason::Failed, error),
    };
    let catalog = match open_catalog() {
        Ok(catalog) => catalog,
        Err(error) => {
            return StackColorCalibrationOutcome::skipped(
                Reason::NoGaiaCatalog,
                format!("Gaia colors could not be opened: {error}"),
            )
        }
    };
    let [Some(mut red), Some(mut green), Some(mut blue)] =
        RGB_ROLES.map(|role| images.remove(&role))
    else {
        return StackColorCalibrationOutcome::skipped(
            Reason::Failed,
            "A red, green or blue channel is missing",
        );
    };
    let outcome = color_calibration::calibrate_channels(
        [&mut red, &mut green, &mut blue],
        &wcs,
        catalog.catalogs(placement.observation_epoch),
        settings,
        clipped,
        color_calibration::PREVIEW_SPACE,
    );
    images.insert(StackColorRole::Red, red);
    images.insert(StackColorRole::Green, green);
    images.insert(StackColorRole::Blue, blue);
    outcome
}

/// Calibrate the registered, normalized R, G and B channels in `images`,
/// which a star removal has emptied of stars, with gains measured on their
/// stacks as loaded: each stack is read again, put on the reference's grid
/// with its registration, and calibrated there. A gain on a stack as loaded
/// times the channel's normalization span is its gain on the normalized
/// channel, so the processed channels get the same balance. The sky is then
/// levelled on the processed channels, when the settings ask.
pub(super) fn calibrate_before_star_removal(
    stack_root: &FsPath,
    sources: &[StackColorSource],
    grid: ChannelGrid<'_>,
    gpu: &seiza_stacking::GpuOptions,
    images: &mut BTreeMap<StackColorRole, LinearImage>,
    calibration: CalibrationInputs<'_>,
) -> StackColorCalibrationOutcome {
    let ChannelGrid {
        reference_role,
        registered_transforms,
        normalized_spans,
    } = grid;
    let CalibrationInputs {
        placement,
        settings,
        open_catalog,
    } = calibration;
    use color_calibration::StackColorCalibrationSkipReason as Reason;
    let failed = |detail: String| StackColorCalibrationOutcome::skipped(Reason::Failed, detail);
    let Some((width, height)) = images
        .get(&reference_role)
        .map(|image| (image.width, image.height))
    else {
        return failed("the reference channel is missing".into());
    };
    let mut stacks = BTreeMap::new();
    for role in RGB_ROLES {
        let Some(source) = sources.iter().find(|source| source.role == role) else {
            return failed(format!("{} is not an input", role.label()));
        };
        let frame = match load_source_frame(stack_root, source) {
            Ok(frame) => frame,
            Err(error) => return failed(error),
        };
        let image = if role == reference_role {
            frame.image
        } else {
            let Some(transform) = registered_transforms.get(&role) else {
                return failed(format!("{} was not registered", role.label()));
            };
            match resample_to_reference_with_gpu(&frame.image, width, height, *transform, gpu) {
                Ok(image) => image,
                Err(error) => {
                    return failed(format!("{} could not be aligned: {error}", role.label()))
                }
            }
        };
        stacks.insert(role, image);
    }
    // Gains alone on the stacks: their skies are not the processed
    // channels' skies.
    let gains_only = StackColorCalibration {
        neutralize_background: false,
        ..*settings
    };
    let outcome =
        calibrate_registered_channels(placement, &gains_only, &mut stacks, None, open_catalog);
    let StackColorCalibrationOutcome::Calibrated(mut report) = outcome else {
        return outcome;
    };
    let span = |role| normalized_spans.get(&role).copied().unwrap_or(f32::NAN);
    let mut gains = [0.0f32; 3];
    for (index, role) in RGB_ROLES.into_iter().enumerate() {
        gains[index] = report.gains[index] * span(role);
    }
    let green = gains[1];
    if !gains
        .iter()
        .all(|gain| gain.is_finite() && *gain > 0.0 && green > 0.0)
    {
        return failed(format!(
            "the gains could not be carried to the processed channels: {gains:?}"
        ));
    }
    let gains = gains.map(|gain| gain / green);
    for (index, role) in RGB_ROLES.into_iter().enumerate() {
        if let Some(image) = images.get_mut(&role) {
            for sample in image.data.iter_mut().filter(|sample| sample.is_finite()) {
                *sample *= gains[index];
            }
        }
    }
    let background = RGB_ROLES.map(|role| images.get(&role).map_or(0.0, sky_median));
    let offsets = if settings.neutralize_background {
        [
            background[1] - background[0],
            0.0,
            background[1] - background[2],
        ]
    } else {
        [0.0; 3]
    };
    for (index, role) in RGB_ROLES.into_iter().enumerate() {
        if offsets[index] != 0.0
            && let Some(image) = images.get_mut(&role)
        {
            for sample in image.data.iter_mut().filter(|sample| sample.is_finite()) {
                *sample += offsets[index];
            }
        }
    }
    report.gains = gains;
    report.offsets = offsets;
    report.background = background;
    report.measured_before_star_removal = true;
    StackColorCalibrationOutcome::Calibrated(report)
}

/// The median of a mono channel's finite samples, from up to 200 000 of
/// them evenly spaced.
fn sky_median(image: &LinearImage) -> f32 {
    let step = (image.data.len() / 200_000).max(1);
    let mut samples: Vec<f32> = image
        .data
        .iter()
        .step_by(step)
        .copied()
        .filter(|sample| sample.is_finite())
        .collect();
    if samples.is_empty() {
        return 0.0;
    }
    let middle = samples.len() / 2;
    *samples.select_nth_unstable_by(middle, f32::total_cmp).1
}

/// A composition Seiza calibrated and stretched, or stretched alone.
pub(super) struct StretchedComposition {
    pub(super) image: LinearImage,
    /// What calibration did, when it ran on this composition.
    pub(super) calibration: Option<StackColorCalibrationOutcome>,
    /// Each stage's resolved plan, input stages first.
    pub(super) plans: Vec<serde_json::Value>,
}

/// The shared channel stretch, then the output stretch, as one stack.
/// When `linked` is false the channel stages run per channel, as each
/// channel's own stretch would have; the output stages keep their own
/// strategy.
pub(super) fn composition_stretch(
    channel_stages: &[super::super::stretch::StackStretchRequest],
    output_stages: &[super::super::stretch::StackStretchRequest],
    linked: bool,
) -> Result<Option<StretchStack>, String> {
    let configs = channel_stages
        .iter()
        .map(|stage| {
            let mut config = stage.config();
            if !linked {
                config.color_strategy = seiza_stretch::ColorStrategy::Unlinked;
            }
            config
        })
        .chain(
            output_stages
                .iter()
                .map(super::super::stretch::StackStretchRequest::config),
        )
        .collect::<Vec<_>>();
    if configs.is_empty() {
        return Ok(None);
    }
    StretchStack::new(configs)
        .map(Some)
        .map_err(|error| error.to_string())
}

fn stretch_plans(plans: &[seiza_stretch::StretchPlan]) -> Result<Vec<serde_json::Value>, String> {
    plans
        .iter()
        .map(|plan| serde_json::to_value(plan).map_err(|error| error.to_string()))
        .collect()
}

pub(super) fn stretch_linear_composition(
    image: &LinearImage,
    stack: &StretchStack,
) -> Result<(LinearImage, Vec<serde_json::Value>), String> {
    let output = stack
        .apply_f32_image(&image.data, super::super::stretch::image_shape(image))
        .map_err(|error| error.to_string())?;
    let plans = stretch_plans(&output.plans)?;
    let image = LinearImage::new(image.width, image.height, image.channels, output.data)
        .map_err(|error| error.to_string())?;
    Ok((image, plans))
}

/// Calibrate a linear RGB composition against Gaia and stretch it, in
/// Seiza's one step: the reference frame's solve is carried through the
/// stack's layout and the composition's crop. The channel stages go to
/// Seiza unlinked: once it has calibrated, Seiza links them so the balance
/// survives, and when it cannot calibrate they stretch each channel on its
/// own, as they would have without calibration. One linked stretch of
/// uncalibrated channels would show the camera's color cast.
pub(super) fn calibrate_and_stretch_composition(
    calibration: CalibrationInputs<'_>,
    image: LinearImage,
    crop: ReferenceRegion,
    clipped: Option<&LinearImage>,
    channel_stages: &[super::super::stretch::StackStretchRequest],
    output_stages: &[super::super::stretch::StackStretchRequest],
) -> Result<StretchedComposition, String> {
    let CalibrationInputs {
        placement,
        settings,
        open_catalog,
    } = calibration;
    use color_calibration::StackColorCalibrationSkipReason as Reason;

    let stack = composition_stretch(channel_stages, output_stages, false)?;
    let uncalibrated = |image: LinearImage, outcome: StackColorCalibrationOutcome| {
        let (image, plans) = match &stack {
            Some(stack) => stretch_linear_composition(&image, stack)?,
            None => (image, Vec::new()),
        };
        Ok::<_, String>(StretchedComposition {
            image,
            calibration: Some(outcome),
            plans,
        })
    };
    let wcs = match placement.wcs_on(Some(crop)) {
        Ok(wcs) => wcs,
        Err(error) => {
            return uncalibrated(
                image,
                StackColorCalibrationOutcome::skipped(Reason::Failed, error),
            )
        }
    };
    let catalog = match open_catalog() {
        Ok(catalog) => catalog,
        Err(error) => {
            return uncalibrated(
                image,
                StackColorCalibrationOutcome::skipped(
                    Reason::NoGaiaCatalog,
                    format!("Gaia colors could not be opened: {error}"),
                ),
            )
        }
    };
    let epoch = placement.observation_epoch;
    let (release, gaia) = catalog
        .photometry
        .for_image(&wcs, image.width, image.height, epoch);
    // The map is on the registered grid; the composition is its crop.
    let clipped = clipped.and_then(|clipped| match clipped.crop(crop) {
        Ok(clipped) => Some(clipped),
        Err(error) => {
            tracing::warn!("Not coloring clipped pixels from their surroundings: {error}");
            None
        }
    });
    let options = seiza_compose::ColorCalibrationOptions {
        observation_epoch: epoch,
        ..settings.options_for_rgb(
            &wcs,
            (image.width, image.height),
            &catalog.spectra,
            color_calibration::PREVIEW_SPACE,
        )
    };
    // What the card offers the picture's Gaia DR4 sky cell from.
    let cells = psf_studio_core::gaia_photometry::dr4_cells(&wcs, image.width, image.height, epoch);
    let Some(stack) = stack else {
        let mut image = image;
        let outcome = seiza_compose::calibrate_color_image(&mut image, Some(&wcs), gaia, &options);
        if outcome.calibration().is_some() {
            color_calibration::recolor_clipped(&mut image, clipped.as_ref());
        }
        return Ok(StretchedComposition {
            image,
            calibration: Some(
                StackColorCalibrationOutcome::from(outcome)
                    .against(release)
                    .touching(cells),
            ),
            plans: Vec::new(),
        });
    };
    let result = seiza_compose::calibrate_and_stretch(
        image,
        Some(&wcs),
        gaia,
        &options,
        &stack,
        clipped.as_ref(),
    )
    .map_err(|error| error.to_string())?;
    Ok(StretchedComposition {
        image: result.image,
        calibration: Some(
            StackColorCalibrationOutcome::from(result.calibration)
                .against(release)
                .touching(cells),
        ),
        plans: stretch_plans(&result.stretch_plans)?,
    })
}

/// Report a calibration's outcome on the job's progress.
pub(super) fn report_calibration<S: StackHost>(
    progress: &ColorProgressTracker<'_, S>,
    outcome: &StackColorCalibrationOutcome,
) {
    match outcome {
        StackColorCalibrationOutcome::Calibrated(report) => {
            tracing::info!(
                gains = ?report.gains,
                offsets = ?report.offsets,
                stars = report.stars_used,
                stretched_separately = report.stretched_separately,
                "color calibrated against Gaia"
            );
            if report.stretched_separately {
                progress.begin(
                    StackColorProgressPhase::CalibratingColor,
                    "Calibrated, then each channel stretched separately",
                    None,
                    None,
                );
            }
            progress.finish(StackColorProgressPhase::CalibratingColor);
        }
        StackColorCalibrationOutcome::Skipped(skip) => {
            tracing::info!(reason = ?skip.reason, detail = %skip.detail, "color calibration skipped");
            progress.skip(
                StackColorProgressPhase::CalibratingColor,
                format!("Not color calibrated: {}", skip.detail),
            );
        }
    }
}

/// The input stretch every composed channel shares, when they share one.
/// Calibration then runs on the linear composition, and that stretch after
/// it, once for all the channels.
pub(super) fn shared_input_stages(
    processing: &StackColorProcessing,
    roles: &[StackColorRole],
) -> Option<Vec<super::super::stretch::StackStretchRequest>> {
    let mut stages = roles.iter().map(|role| {
        serde_json::to_value(
            processing
                .input_stretches
                .get(role)
                .cloned()
                .unwrap_or_default(),
        )
        .ok()
    });
    let first = stages.next()??;
    stages
        .all(|stages| stages.as_ref() == Some(&first))
        .then(|| serde_json::from_value(first).ok())
        .flatten()
}

/// The channels a composition takes, in the order it takes them, which is
/// the order its coverage report keeps.
pub(super) fn composed_roles(
    kind: StackColorKind,
    palette: Option<StackNarrowbandPalette>,
) -> Vec<StackColorRole> {
    match kind {
        StackColorKind::Rgb => RGB_ROLES.to_vec(),
        StackColorKind::Lrgb => vec![
            StackColorRole::Luminance,
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ],
        StackColorKind::Narrowband => {
            let mut roles = vec![StackColorRole::Ha, StackColorRole::Oiii];
            // A palette that does not use SII leaves it out of the
            // composition, and so out of the report.
            if palette.is_some_and(|palette| palette.seiza().requires_sii()) {
                roles.push(StackColorRole::Sii);
            }
            roles
        }
    }
}

/// FITS cards recording a calibration, as `seiza color-calibrate` writes
/// them.
pub(super) fn color_calibration_cards(
    outcome: &StackColorCalibrationOutcome,
) -> Vec<(String, seiza_fits::HeaderValue)> {
    use seiza_fits::HeaderValue;

    let StackColorCalibrationOutcome::Calibrated(report) = outcome else {
        return Vec::new();
    };
    vec![
        (
            "COLORCAL".into(),
            HeaderValue::String("Gaia DR3 BP-RP".into()),
        ),
        (
            "CCWHITE".into(),
            HeaderValue::Float(f64::from(report.white_bp_rp)),
        ),
        (
            "CCGAINR".into(),
            HeaderValue::Float(f64::from(report.gains[0])),
        ),
        (
            "CCGAING".into(),
            HeaderValue::Float(f64::from(report.gains[1])),
        ),
        (
            "CCGAINB".into(),
            HeaderValue::Float(f64::from(report.gains[2])),
        ),
        (
            "CCSTARS".into(),
            HeaderValue::Integer(report.stars_used as i64),
        ),
    ]
}

#[cfg(test)]
mod tests;
