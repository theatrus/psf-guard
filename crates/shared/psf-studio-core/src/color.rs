//! Channel stacks and the color steps PSF Guard's color previews and PSF
//! Studio both run on them: registering channels onto one grid, fitting and
//! correcting their backgrounds, and stretching whole images for display.
//!
//! A step here holds the order of the Seiza calls and the rules around them.
//! It knows nothing of jobs, caches or progress bars: a caller passes a
//! function that hears what the step is doing.

use crate::studio::StudioError;
use seiza_background::{
    BackgroundConfig, BackgroundFit, CorrectionMode, FittedModel, ModelConfig, ProtectedRegion,
};
use seiza_stacking::{
    resample_to_reference_with_gpu, ContinuumFitOptions, ContinuumPhotometryOptions, GpuOptions,
    LinearImage, Registrar, RegistrationOptions, RegistrationResult, SimilarityTransform,
};
use seiza_stretch::{ColorStrategy, StretchConfig, StretchModel};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// What a channel stack is in a color picture: its filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StackColorRole {
    Luminance,
    Red,
    Green,
    Blue,
    Ha,
    Oiii,
    Sii,
}

impl StackColorRole {
    /// The name of the role's input in a picture, which is also the name
    /// the role has in saved settings ([`role_name`]).
    pub fn input_name(self) -> &'static str {
        match self {
            Self::Luminance => "luminance",
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Ha => "ha",
            Self::Oiii => "oiii",
            Self::Sii => "sii",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Luminance => "L",
            Self::Red => "R",
            Self::Green => "G",
            Self::Blue => "B",
            Self::Ha => "H-alpha",
            Self::Oiii => "OIII",
            Self::Sii => "SII",
        }
    }
}

/// A background extraction's settings, as a color preview or a Studio
/// document's step saves them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackBackgroundExtraction {
    pub config: BackgroundConfig,
    #[serde(default)]
    pub correction_mode: CorrectionMode,
    /// Fraction of the fitted correction applied to each channel.
    #[serde(default = "full_background_strength")]
    pub strength: f64,
    /// Keep solved catalog emission out of the background samples. Older
    /// requests retain the protected behavior.
    #[serde(default = "catalog_background_protection_enabled")]
    pub protect_catalog_emission: bool,
}

const fn full_background_strength() -> f64 {
    1.0
}

const fn catalog_background_protection_enabled() -> bool {
    true
}

/// The most samples a stretch reads to resolve itself.
pub const STRETCH_ANALYSIS_SAMPLES: usize = 200_000;

/// One stretch in a chain: Seiza's model and how it treats color.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackStretchRequest {
    pub model: StretchModel,
    #[serde(default)]
    pub color_strategy: ColorStrategy,
}

impl StackStretchRequest {
    /// The stretch as PSF Guard runs it for a preview, a color build or a
    /// store's stretched plane. Each of those is an SDR picture, so a
    /// Layered, HDR stretch runs with no headroom: its curve rolls off to
    /// SDR white at the image's brightest sample, as PSF Studio draws the
    /// stretch in a picture with HDR off. With the headroom the model
    /// stores, every value above SDR white would be drawn as white.
    ///
    /// The plain Layered stretch runs as the HDR one with no headroom and
    /// no core compression, which is the same curve with that roll-off.
    /// Its own curve ends at the white of the range, the 99.9th
    /// percentile, and the star cores above it were all drawn as white.
    /// A Layered stretch that compresses star cores stays as it is: the
    /// HDR one has no such compression. The stored model is not changed.
    pub fn config(&self) -> StretchConfig {
        let model = match &self.model {
            StretchModel::LayeredHdr(params) => {
                let mut params = *params;
                params.hdr.headroom = 0.0;
                StretchModel::LayeredHdr(params)
            }
            StretchModel::Layered(params) if params.dynamic_range_compression <= 0.0 => {
                StretchModel::LayeredHdr(seiza_stretch::LayeredHdrParams {
                    layered: *params,
                    hdr: seiza_stretch::LayeredHdr {
                        headroom: 0.0,
                        core_compression: 0.0,
                        ..Default::default()
                    },
                })
            }
            other => other.clone(),
        };
        StretchConfig {
            model,
            color_strategy: self.color_strategy,
            max_analysis_samples: STRETCH_ANALYSIS_SAMPLES,
        }
    }
}

pub fn interleave(
    red: &LinearImage,
    green: &LinearImage,
    blue: &LinearImage,
) -> Result<LinearImage, String> {
    let channels = [red, green, blue];
    if channels
        .iter()
        .any(|image| image.channels != 1 || image.width != red.width || image.height != red.height)
    {
        return Err("Color calibration needs three mono channels on one grid".into());
    }
    let mut data = Vec::with_capacity(red.data.len() * 3);
    for index in 0..red.data.len() {
        data.extend(channels.iter().map(|image| image.data[index]));
    }
    LinearImage::new(red.width, red.height, 3, data).map_err(|error| error.to_string())
}

/// The largest registration residual a channel may have, in pixels.
pub const MAX_REGISTRATION_RMS_PIXELS: f64 = 2.0;

/// What the registration step is doing to one channel.
pub enum RegistrationEvent<'a> {
    /// About to find the reference channel's stars.
    PreparingReference,
    /// The reference channel is ready.
    ReferenceReady,
    /// About to register the channel to the reference.
    Registering,
    /// The channel is registered, within the residual limit.
    Registered(&'a RegistrationResult),
}

/// How many times larger the pixels of one channel can be than another's
/// when their binning differs: 2 for a 1×1 and a 2×2 stack.
const BINNING_RATIOS: [u32; 3] = [2, 3, 4];

/// The fewest star pairs that prove a match between channels of different
/// binning. Seiza's own minimum, 6, is for channels of one scale. Every
/// ratio in [`BINNING_RATIOS`] is another chance for a few stars to line up
/// by accident.
const MATCHES_ACROSS_BINNING: usize = 10;

/// The star pairs that settle a match at the reference's own scale. Fewer
/// can line up by accident when the channels differ in binning: Seiza then
/// reports a match of 6 or 7 stars at a wrong place, and no error.
const MATCHES_THAT_SETTLE: usize = 20;

/// How close a star must be to its pair in a match across binning, in the
/// larger of the two pixels. Half of Seiza's own distance: a field fills up
/// as it is binned, and at 2.5 pixels 11 stars of unrelated fields paired.
const PAIR_PIXELS_ACROSS_BINNING: f64 = 1.25;

/// How far the scale may be from a ratio in [`BINNING_RATIOS`]. The channels
/// come from one telescope, so only its focal length in each filter differs.
const SCALE_TOLERANCE_ACROSS_BINNING: f64 = 0.02;

/// Which channel has the larger pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Coarser {
    Reference,
    Channel,
}

/// The transform from an image binned by `factor` to the image itself, whose
/// pixels are counted from the centre of the first one.
fn unbin(factor: u32) -> SimilarityTransform {
    let factor = f64::from(factor);
    let offset = (factor - 1.0) / 2.0;
    SimilarityTransform {
        scale: factor,
        rotation_radians: 0.0,
        translation_x: offset,
        translation_y: offset,
    }
}

/// The transform from an image to the same image binned by `factor`.
fn bin(factor: u32) -> SimilarityTransform {
    let factor = f64::from(factor);
    let offset = (1.0 / factor - 1.0) / 2.0;
    SimilarityTransform {
        scale: 1.0 / factor,
        rotation_radians: 0.0,
        translation_x: offset,
        translation_y: offset,
    }
}

/// The reference channel, and its stars at each binning a channel was
/// matched at, so channels of one binning measure them once.
struct AcrossBinning<'a> {
    reference: &'a LinearImage,
    gpu: &'a GpuOptions,
    registrars: BTreeMap<u32, Option<Registrar>>,
}

impl<'a> AcrossBinning<'a> {
    fn new(reference: &'a LinearImage, gpu: &'a GpuOptions) -> Self {
        Self {
            reference,
            gpu,
            registrars: BTreeMap::new(),
        }
    }

    /// The reference binned by `factor`. `None` when too few of its stars
    /// are left to match.
    fn registrar(&mut self, factor: u32) -> Option<&Registrar> {
        self.registrars
            .entry(factor)
            .or_insert_with(|| {
                let binned;
                let image = if factor == 1 {
                    self.reference
                } else {
                    binned = self.reference.binned(factor).ok()?;
                    &binned
                };
                let options = RegistrationOptions {
                    minimum_matches: MATCHES_ACROSS_BINNING,
                    match_tolerance_pixels: PAIR_PIXELS_ACROSS_BINNING,
                    scale_tolerance: SCALE_TOLERANCE_ACROSS_BINNING,
                    ..RegistrationOptions::default()
                };
                Registrar::new_with_gpu(image, options, self.gpu).ok()
            })
            .as_ref()
    }

    /// The ratios to try, the ones closest to the ratio of the two images'
    /// sizes first. A crop changes a stack's size, so the size sets only the
    /// order.
    fn attempts(&self, image: &LinearImage) -> Vec<(Coarser, u32)> {
        let area = |image: &LinearImage| (image.width as f64 * image.height as f64).max(1.0);
        let by_size = (area(self.reference) / area(image)).ln() / 2.0;
        let mut attempts: Vec<_> = BINNING_RATIOS
            .into_iter()
            .flat_map(|factor| [(Coarser::Channel, factor), (Coarser::Reference, factor)])
            .collect();
        attempts.sort_by_key(|(coarser, factor)| {
            let log = f64::from(*factor).ln();
            let ratio = match coarser {
                Coarser::Channel => log,
                Coarser::Reference => -log,
            };
            ((ratio - by_size).abs() * 1.0e6) as u64
        });
        attempts
    }

    /// Matches `image` to the reference with the finer of the two binned by
    /// `factor`, so that both have pixels of one size. The result is for the
    /// images as they came, in the reference's pixels.
    fn register(
        &mut self,
        image: &LinearImage,
        coarser: Coarser,
        factor: u32,
    ) -> Option<RegistrationResult> {
        match coarser {
            Coarser::Channel => {
                let found = self.registrar(factor)?.register(image).ok()?;
                let pixels = f64::from(factor);
                Some(RegistrationResult {
                    transform: found.transform.then(unbin(factor)),
                    matched_stars: found.matched_stars,
                    rms_error_pixels: found.rms_error_pixels * pixels,
                    drift_pixels: found.drift_pixels * pixels,
                    // The polynomial is for the binned grid.
                    warp: None,
                })
            }
            Coarser::Reference => {
                let binned = image.binned(factor).ok()?;
                let found = self.registrar(1)?.register(&binned).ok()?;
                Some(RegistrationResult {
                    transform: bin(factor).then(found.transform),
                    warp: None,
                    ..found
                })
            }
        }
    }
}

/// Measures how each channel maps onto the reference channel's grid.
///
/// Registration is measured on the channels as they are given. A caller
/// registers the stacks as they came, before any tool changes them, so the
/// result does not depend on a tool's settings. A channel whose residual
/// passes [`MAX_REGISTRATION_RMS_PIXELS`] is refused.
///
/// A channel that matches few stars at the reference's own scale, or none,
/// is matched again with the finer of the two binned by 2, 3 and 4. That
/// registers stacks of different binning, or drizzled at different scales.
/// The transform then has that scale, and [`place_on_reference`] applies it
/// as any other.
///
/// `observe` hears each event; an error from it stops the step. It hears
/// [`RegistrationEvent::Registering`] again before each further attempt.
pub fn register_channels(
    reference: (StackColorRole, &LinearImage),
    others: &[(StackColorRole, &LinearImage)],
    gpu: &GpuOptions,
    mut observe: impl FnMut(StackColorRole, RegistrationEvent<'_>) -> Result<(), String>,
) -> Result<Vec<(StackColorRole, RegistrationResult)>, String> {
    let (reference_role, reference) = reference;
    observe(reference_role, RegistrationEvent::PreparingReference)?;
    let registrar = Registrar::new_with_gpu(reference, RegistrationOptions::default(), gpu)
        .map_err(|error| error.to_string())?;
    observe(reference_role, RegistrationEvent::ReferenceReady)?;
    let mut across_binning = AcrossBinning::new(reference, gpu);
    let mut registered = Vec::with_capacity(others.len());
    for (role, image) in others {
        let role = *role;
        observe(role, RegistrationEvent::Registering)?;
        let at_one_scale = registrar.register(image);
        let settled = at_one_scale.as_ref().is_ok_and(|found| {
            found.matched_stars >= MATCHES_THAT_SETTLE
                && found.rms_error_pixels <= MAX_REGISTRATION_RMS_PIXELS
        });
        let mut across = None;
        if !settled {
            let matched = at_one_scale.as_ref().map_or(0, |found| found.matched_stars);
            for (coarser, factor) in across_binning.attempts(image) {
                observe(role, RegistrationEvent::Registering)?;
                across = across_binning
                    .register(image, coarser, factor)
                    .filter(|found| {
                        found.matched_stars > matched
                            && found.rms_error_pixels <= MAX_REGISTRATION_RMS_PIXELS
                    });
                if across.is_some() {
                    break;
                }
            }
        }
        let registration = match across {
            Some(found) => found,
            None => at_one_scale.map_err(|error| {
                format!(
                    "Failed to register {} to {}: {error}. Binning either channel 2, 3 or 4 \
                     times did not make their stars match",
                    role.label(),
                    reference_role.label()
                )
            })?,
        };
        if registration.rms_error_pixels > MAX_REGISTRATION_RMS_PIXELS {
            return Err(format!(
                "{} registration RMS {:.3}px exceeds {:.3}px",
                role.label(),
                registration.rms_error_pixels,
                MAX_REGISTRATION_RMS_PIXELS
            ));
        }
        observe(role, RegistrationEvent::Registered(&registration))?;
        registered.push((role, registration));
    }
    Ok(registered)
}

/// Resamples an image onto the grid that `transform` maps it to.
///
/// An image with pixels much smaller than the grid's is binned first.
/// Resampling reads the four nearest samples, so without that it would skip
/// the others, and their light and their share of the noise reduction with
/// them.
pub fn resample_onto(
    image: &LinearImage,
    grid: (usize, usize),
    transform: SimilarityTransform,
    gpu: &GpuOptions,
) -> seiza_stacking::Result<LinearImage> {
    let factor = (1.0 / transform.scale).round();
    if factor >= 2.0 && factor <= image.width.min(image.height) as f64 {
        let factor = factor as u32;
        return resample_to_reference_with_gpu(
            &image.binned(factor)?,
            grid.0,
            grid.1,
            unbin(factor).then(transform),
            gpu,
        );
    }
    resample_to_reference_with_gpu(image, grid.0, grid.1, transform, gpu)
}

/// An image on the grid that `transform` maps it to, which is `grid` pixels
/// wide and high. An image that is on the grid already is returned as it is.
pub fn on_grid(
    image: LinearImage,
    grid: (usize, usize),
    transform: SimilarityTransform,
    gpu: &GpuOptions,
) -> Result<LinearImage, String> {
    if transform == SimilarityTransform::IDENTITY && (image.width, image.height) == grid {
        return Ok(image);
    }
    resample_onto(&image, grid, transform, gpu).map_err(|error| error.to_string())
}

/// Places a registered channel on the reference channel's grid.
pub fn place_on_reference(
    role: StackColorRole,
    image: &LinearImage,
    reference: (StackColorRole, usize, usize),
    registration: &RegistrationResult,
    gpu: &GpuOptions,
) -> Result<LinearImage, String> {
    let (reference_role, width, height) = reference;
    resample_onto(image, (width, height), registration.transform, gpu).map_err(|error| {
        format!(
            "Failed to resample {} onto the {} reference: {error}",
            role.label(),
            reference_role.label()
        )
    })
}

/// What the background step is doing to one channel.
pub enum BackgroundEvent<'a> {
    /// About to fit the channel.
    Fitting,
    /// The fit with protected regions failed for the reason given, and is
    /// tried again without them.
    RetryingWithoutProtection(&'a str),
    /// The channel is fitted.
    Fitted,
    /// About to refit the channel with the model chosen for every channel.
    Refitting,
    /// About to correct the channel.
    Correcting,
    /// The channel is corrected with `fit`. `fallback` is why its protected
    /// fit failed, when it did.
    Corrected {
        fit: &'a BackgroundFit,
        fallback: Option<&'a str>,
    },
}

/// Fits and corrects the background of each channel, in place.
///
/// Each channel is fitted in its own frame. Automatic model selection runs
/// per channel, and left alone it can curve one channel and leave another
/// flat, which tints the corners. So when there is more than one channel,
/// Seiza chooses one model for all of them and any channel fitted with
/// another is refitted.
///
/// `regions` gives the regions to keep out of a channel's samples.
/// `observe` hears each event; an error from it stops the step.
pub fn correct_channel_backgrounds(
    channels: &mut [(StackColorRole, &mut LinearImage)],
    extraction: &StackBackgroundExtraction,
    regions: impl Fn(StackColorRole) -> Vec<ProtectedRegion>,
    observe: impl FnMut(StackColorRole, BackgroundEvent<'_>) -> Result<(), String>,
) -> Result<(), String> {
    correct_channel_backgrounds_in_frames(
        channels,
        extraction,
        |_| extraction.config.protected_regions.clone(),
        regions,
        observe,
    )
}

/// [`correct_channel_backgrounds`] for channels that are not all on one
/// grid. The regions in the settings are fractions of one grid, so each
/// channel fitted in its own frame needs them moved there first: `drawn`
/// gives them for each channel, in place of the settings' own.
pub fn correct_channel_backgrounds_in_frames(
    channels: &mut [(StackColorRole, &mut LinearImage)],
    extraction: &StackBackgroundExtraction,
    drawn: impl Fn(StackColorRole) -> Vec<ProtectedRegion>,
    regions: impl Fn(StackColorRole) -> Vec<ProtectedRegion>,
    mut observe: impl FnMut(StackColorRole, BackgroundEvent<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let own = |role: StackColorRole| StackBackgroundExtraction {
        config: BackgroundConfig {
            protected_regions: drawn(role),
            ..extraction.config.clone()
        },
        ..extraction.clone()
    };
    let mut fitted = Vec::with_capacity(channels.len());
    for (role, image) in channels.iter() {
        let role = *role;
        observe(role, BackgroundEvent::Fitting)?;
        let mut retried = Ok(());
        let (fit, fallback) = fit_channel_background(image, &own(role), regions(role), |error| {
            retried = observe(role, BackgroundEvent::RetryingWithoutProtection(error));
        })
        .map_err(|error| format!("Failed to fit {} background: {error}", role.label()))?;
        retried?;
        observe(role, BackgroundEvent::Fitted)?;
        fitted.push((fit, fallback));
    }

    let fits: Vec<&BackgroundFit> = fitted.iter().map(|(fit, _)| fit).collect();
    let shared = if fits.len() > 1 {
        seiza_background::select_shared_model(&extraction.config.model, &fits)
    } else {
        None
    };

    for ((role, image), (mut fit, fallback)) in channels.iter_mut().zip(fitted) {
        let role = *role;
        if let Some(shared) = shared.as_ref()
            && !fit_uses_model(&fit, shared)
        {
            observe(role, BackgroundEvent::Refitting)?;
            fit = refit_channel_background(image, &own(role), regions(role), &fit, shared)
                .map_err(|error| format!("Failed to refit {} background: {error}", role.label()))?;
        }
        observe(role, BackgroundEvent::Correcting)?;
        fit.correct_in_place_with_strength(
            &mut image.data,
            extraction.correction_mode,
            extraction.strength,
        )
        .map_err(|error| format!("Failed to correct {} background: {error}", role.label()))?;
        observe(
            role,
            BackgroundEvent::Corrected {
                fit: &fit,
                fallback: fallback.as_deref(),
            },
        )?;
    }
    Ok(())
}

/// The regions a background fit keeps out of its samples: the ones the
/// settings give, which a person draws in a PSF Studio document, and the
/// catalog's emission when `protect_catalog_emission` is on. The server
/// refuses regions from a client, so there only the catalog's apply.
fn regions_to_protect(
    extraction: &StackBackgroundExtraction,
    catalog: Vec<ProtectedRegion>,
) -> Vec<ProtectedRegion> {
    let mut regions = extraction.config.protected_regions.clone();
    if extraction.protect_catalog_emission {
        regions.extend(catalog);
    }
    regions
}

/// Protected regions drawn as fractions of the reference grid, moved into
/// a channel's own frame: the frame `frame` pixels wide and high that
/// `transform` carries onto the reference grid, `reference` pixels wide and
/// high. A fraction is of the width or height less one pixel, as Seiza's
/// background fit reads it.
///
/// The move is affine, so an ellipse stays an ellipse and a polygon a
/// polygon, and each covers the same sky as the region drawn.
pub fn protected_regions_in_frame(
    regions: &[ProtectedRegion],
    reference: (usize, usize),
    frame: (usize, usize),
    transform: seiza_stacking::SimilarityTransform,
) -> Vec<ProtectedRegion> {
    let span = |extent: usize| extent.saturating_sub(1).max(1) as f64;
    let (reference_x, reference_y) = (span(reference.0), span(reference.1));
    let (frame_x, frame_y) = (span(frame.0), span(frame.1));
    // A fraction of the reference grid to a fraction of the frame.
    let point = |[x, y]: [f64; 2]| -> [f64; 2] {
        let (x, y) = transform.inverse_apply(x * reference_x, y * reference_y);
        [x / frame_x, y / frame_y]
    };
    // The linear part of that move, as a matrix.
    let origin = point([0.0, 0.0]);
    let across = point([1.0, 0.0]);
    let down = point([0.0, 1.0]);
    let linear = [
        [across[0] - origin[0], down[0] - origin[0]],
        [across[1] - origin[1], down[1] - origin[1]],
    ];
    regions
        .iter()
        .map(|region| match region {
            ProtectedRegion::Ellipse {
                center,
                radii,
                rotation_degrees,
            } => {
                // The ellipse is the unit disc under S = R(rotation) D(radii);
                // moved, it is the disc under M S, whose axes are the square
                // roots of the eigenvalues of (M S)(M S)ᵀ.
                let (sin, cos) = rotation_degrees.to_radians().sin_cos();
                let shape = [
                    [cos * radii[0], -sin * radii[1]],
                    [sin * radii[0], cos * radii[1]],
                ];
                let moved = |row: usize, column: usize| {
                    linear[row][0] * shape[0][column] + linear[row][1] * shape[1][column]
                };
                let s = [[moved(0, 0), moved(0, 1)], [moved(1, 0), moved(1, 1)]];
                let a = s[0][0] * s[0][0] + s[0][1] * s[0][1];
                let b = s[0][0] * s[1][0] + s[0][1] * s[1][1];
                let c = s[1][0] * s[1][0] + s[1][1] * s[1][1];
                let middle = (a + c) / 2.0;
                let spread = ((a - c) / 2.0).hypot(b);
                ProtectedRegion::Ellipse {
                    center: point(*center),
                    radii: [
                        (middle + spread).max(0.0).sqrt(),
                        (middle - spread).max(0.0).sqrt(),
                    ],
                    rotation_degrees: (0.5 * (2.0 * b).atan2(a - c)).to_degrees(),
                }
            }
            ProtectedRegion::Polygon { points } => ProtectedRegion::Polygon {
                points: points.iter().map(|at| point(*at)).collect(),
            },
            // A kind this build does not know cannot be moved, and is kept
            // as drawn.
            other => other.clone(),
        })
        .collect()
}

pub fn fit_channel_background(
    image: &LinearImage,
    extraction: &StackBackgroundExtraction,
    protected_regions: Vec<ProtectedRegion>,
    mut on_fallback: impl FnMut(&str),
) -> Result<(BackgroundFit, Option<String>), seiza_background::Error> {
    let mut config = extraction.config.clone();
    config.protected_regions = regions_to_protect(extraction, protected_regions);
    let protected_fit = !config.protected_regions.is_empty();
    match seiza_background::fit_background(
        &image.data,
        image.width,
        image.height,
        image.channels,
        &config,
    ) {
        Ok(fit) => Ok((fit, None)),
        Err(error) if protected_fit => {
            let reason = error.to_string();
            on_fallback(&reason);
            config.protected_regions.clear();
            seiza_background::fit_background(
                &image.data,
                image.width,
                image.height,
                image.channels,
                &config,
            )
            .map(|fit| (fit, Some(reason)))
        }
        Err(error) => Err(error),
    }
}

/// Whether `fit` already carries the surface `model` names.
pub fn fit_uses_model(fit: &BackgroundFit, model: &ModelConfig) -> bool {
    match (&fit.model, model) {
        (
            FittedModel::Polynomial { degree, .. },
            ModelConfig::Polynomial { degree: wanted, .. },
        ) => degree == wanted,
        (FittedModel::RadialBasis { .. }, ModelConfig::RadialBasis { .. }) => true,
        _ => false,
    }
}

/// Refit one channel with the model chosen for every channel.
///
/// The refit keeps whatever catalog protection the first fit ended up with,
/// and keeps its candidate scores so the manifest still shows why the shared
/// model won.
pub fn refit_channel_background(
    image: &LinearImage,
    extraction: &StackBackgroundExtraction,
    protected_regions: Vec<ProtectedRegion>,
    first: &BackgroundFit,
    model: &ModelConfig,
) -> Result<BackgroundFit, seiza_background::Error> {
    let mut config = extraction.config.clone();
    config.model = model.clone();
    config.protected_regions = if first.diagnostics.protected_regions > 0 {
        regions_to_protect(extraction, protected_regions)
    } else {
        Vec::new()
    };
    let mut fit = seiza_background::fit_background(
        &image.data,
        image.width,
        image.height,
        image.channels,
        &config,
    )?;
    if let Some(mut selection) = first.diagnostics.model_selection.clone() {
        selection.selected = match &fit.model {
            FittedModel::Polynomial { degree, .. } => format!("polynomial_{degree}"),
            _ => "radial_basis".into(),
        };
        fit.diagnostics.model_selection = Some(selection);
    }
    Ok(fit)
}

/// A stretch for display as Seiza resolved it for one image: the range
/// its physical values were brought into, and each stage's plan. Applied to
/// another image of the same scene, it gives the same transfer, as an
/// image and its stars need for one to screen back onto the other.
pub struct DisplayStretch {
    domain: seiza_stretch::ResolvedSampleDomain,
    plans: Vec<seiza_stretch::StretchPlan>,
}

impl DisplayStretch {
    /// Applies this stretch to `image`, which has the channels and the
    /// physical units of the image it was resolved for.
    pub fn apply(&self, image: &LinearImage) -> Result<LinearImage, String> {
        let shape = seiza_stretch::ImageShape::new(image.width, image.height, image.channels);
        let mut current = self
            .domain
            .apply(&image.data, image.channels)
            .map_err(|error| error.to_string())?;
        for plan in &self.plans {
            current = plan
                .apply_f32_image(&current, shape)
                .map_err(|error| error.to_string())?;
        }
        keep_coverage(&image.data, &mut current);
        LinearImage::new(image.width, image.height, image.channels, current)
            .map_err(|error| error.to_string())
    }
}

/// Gives `stretched` no sample wherever `linear`, the samples it was
/// stretched from, has none. Seiza's stretches write 0 for a sample that
/// is not finite, which every later measurement would count as dark sky.
fn keep_coverage(linear: &[f32], stretched: &mut [f32]) {
    for (sample, from) in stretched.iter_mut().zip(linear) {
        if !from.is_finite() {
            *sample = f32::NAN;
        }
    }
}

/// Runs a chain of stretches over a whole image, with Seiza's stretch
/// stack, and returns the image stretched for display with the stretch as
/// resolved. A chain with the layered stretch needs this: that stretch
/// blurs the image, so it cannot be resolved from samples. `image` has one
/// channel, or three that are stretched together. Its samples are physical
/// values, as a stack holds them. A sample `image` lacks is lacking in the
/// result too.
pub fn stretch_for_display(
    image: &LinearImage,
    stages: &[StackStretchRequest],
) -> Result<(LinearImage, DisplayStretch), String> {
    use seiza_stretch::{SampleDomain, SampleNormalization};

    // A stack holds physical values. They are brought to the range of 0
    // to 1 first. Seiza resolves one linked range over every channel and
    // skips samples that are not finite, so three channels keep their
    // balance.
    let domain = SampleDomain::PhysicalLinear {
        normalization: SampleNormalization::default(),
    }
    .resolve(&image.data, image.channels)
    .map_err(|error| error.to_string())?;
    let unit = domain
        .apply(&image.data, image.channels)
        .map_err(|error| error.to_string())?;
    let stack =
        seiza_stretch::StretchStack::new(stages.iter().map(StackStretchRequest::config).collect())
            .map_err(|error| error.to_string())?;
    let shape = seiza_stretch::ImageShape::new(image.width, image.height, image.channels);
    let mut output = stack
        .apply_f32_image(&unit, shape)
        .map_err(|error| error.to_string())?;
    keep_coverage(&image.data, &mut output.data);
    let stretched = LinearImage::new(image.width, image.height, image.channels, output.data)
        .map_err(|error| error.to_string())?;
    Ok((
        stretched,
        DisplayStretch {
            domain,
            plans: output.plans,
        },
    ))
}

/// The stars of a display-stretched image: the image with its stars,
/// unscreened from the same image without them. Screening the result over
/// `starless` gives `original` back. The formula is the one Seiza's RGB
/// star screen uses; a pixel either image does not cover is `NaN`.
pub fn unscreen(original: f32, starless: f32) -> f32 {
    unscreen_under_peak(original, starless, 1.0)
}

/// [`unscreen`] for a picture whose brightest value is `peak`: 1, SDR
/// white, or more in an HDR picture. Seiza's compositor screens a layer
/// under the picture's peak, `peak - (peak - below) * (peak - layer) /
/// peak`, and this is the layer that gives `original` over `starless`.
pub fn unscreen_under_peak(original: f32, starless: f32, peak: f32) -> f32 {
    let peak = peak.max(1.0);
    if !original.is_finite() || !starless.is_finite() {
        f32::NAN
    } else if starless >= peak {
        0.0
    } else {
        (peak * (original - starless) / (peak - starless)).clamp(0.0, peak)
    }
}

/// The name of a color space as a person reads it: sRGB, Display P3,
/// Rec. 2020 or Adobe RGB.
pub fn space_name(space: seiza_compose::space::OutputSpace) -> &'static str {
    use seiza_compose::space::OutputSpace;
    match space {
        OutputSpace::Srgb => "sRGB",
        OutputSpace::DisplayP3 => "Display P3",
        OutputSpace::Rec2020 => "Rec. 2020",
        OutputSpace::AdobeRgb => "Adobe RGB",
    }
}

/// What a rendering intent is called.
pub fn intent_name(intent: seiza_compose::space::Intent) -> &'static str {
    use seiza_compose::space::Intent;
    match intent {
        Intent::Relative => "Relative",
        Intent::Perceptual => "Perceptual",
    }
}

/// The name a role has in saved settings, such as `ha`.
pub fn role_name(role: StackColorRole) -> Result<String, StudioError> {
    let refuse = |reason: String| StudioError::Document(reason);
    match serde_json::to_value(role).map_err(|error| refuse(error.to_string()))? {
        serde_json::Value::String(name) => Ok(name),
        other => Err(refuse(format!(
            "a channel role is saved as text, not {other}"
        ))),
    }
}

/// How continuum subtraction runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ContinuumMode {
    #[default]
    Automatic,
    Manual,
    Off,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct EmissionLineSettings {
    pub amount: f64,
    pub coefficients: Vec<f64>,
    pub reference_flux_ratios: Vec<f64>,
}
impl Default for EmissionLineSettings {
    fn default() -> Self {
        Self {
            amount: 0.25,
            coefficients: Vec::new(),
            reference_flux_ratios: Vec::new(),
        }
    }
}

/// Whose colors continuum subtraction by color follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ContinuumColors {
    /// The field stars': for nebulae.
    #[default]
    Stars,
    /// The galaxy's own where there is one, and the field stars' around it.
    Galaxy,
}

/// Continuum subtraction whose scale follows the color at each place
/// ([`crate::color_continuum`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct ColorContinuum {
    pub colors: ContinuumColors,
    /// How much of the continuum found is subtracted, in the whole picture.
    pub strength: f64,
    /// A further scale for the reddest third of a galaxy, its core.
    pub core_strength: f64,
    /// How many times the sky's noise a galaxy's light must reach in R, G and
    /// B for its color to be used.
    pub edge: f64,
}

impl Default for ColorContinuum {
    fn default() -> Self {
        Self {
            colors: ContinuumColors::Stars,
            strength: 1.0,
            core_strength: 1.0,
            edge: 10.0,
        }
    }
}

impl ColorContinuum {
    /// The broadband stacks read under `line`: first the two the field
    /// stars' weights are for, and for a galaxy the third, for its color.
    pub fn references(&self, line: StackColorRole) -> Vec<StackColorRole> {
        let (mut stars, third) = if line == StackColorRole::Oiii {
            (
                vec![StackColorRole::Green, StackColorRole::Blue],
                StackColorRole::Red,
            )
        } else {
            (
                vec![StackColorRole::Red, StackColorRole::Green],
                StackColorRole::Blue,
            )
        };
        if self.colors == ContinuumColors::Galaxy {
            stars.push(third);
        }
        stars
    }

    /// The lowest and highest `strength` and `core_strength`.
    pub const STRENGTHS: [f64; 2] = [0.5, 1.5];
    /// The lowest and highest `edge`.
    pub const EDGES: [f64; 2] = [3.0, 60.0];

    pub fn validate(&self) -> Result<(), String> {
        let within = |value: f64, [low, high]: [f64; 2]| (low..=high).contains(&value);
        if within(self.strength, Self::STRENGTHS)
            && within(self.core_strength, Self::STRENGTHS)
            && within(self.edge, Self::EDGES)
        {
            Ok(())
        } else {
            Err("Strength and Core strength must be 0.5 to 1.5, and Color cutoff 3 to 60".into())
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct EmissionProcessing {
    pub mode: ContinuumMode,
    pub lines: BTreeMap<StackColorRole, EmissionLineSettings>,
    /// Only explicit physical working-unit limits; otherwise use producer clipping maps.
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub saturation: BTreeMap<StackColorRole, f64>,
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub fit: ContinuumFitOptions,
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<_>"))]
    pub photometry: ContinuumPhotometryOptions,
    pub positive_contribution: bool,
    pub broadband_amount: f64,
    /// Optional scientific export in calibrated physical units, independent of display amounts.
    #[cfg_attr(feature = "ts", ts(optional = nullable))]
    pub flux_calibration: Option<seiza_stacking::EmissionFluxCalibration>,
    /// Follow the color at each place, in Automatic mode. Without it, one
    /// scale fitted from field stars is used in the whole picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional = nullable))]
    pub color: Option<ColorContinuum>,
}
impl Default for EmissionProcessing {
    fn default() -> Self {
        Self {
            mode: Default::default(),
            lines: [
                StackColorRole::Ha,
                StackColorRole::Oiii,
                StackColorRole::Sii,
            ]
            .into_iter()
            .map(|r| (r, Default::default()))
            .collect(),
            saturation: BTreeMap::new(),
            fit: Default::default(),
            photometry: Default::default(),
            positive_contribution: true,
            broadband_amount: 0.0,
            flux_calibration: None,
            color: None,
        }
    }
}
impl EmissionProcessing {
    /// How the continuum is followed by color, when it is. Manual weights
    /// are one scale for each stack.
    pub fn by_color(&self) -> Option<ColorContinuum> {
        self.color.filter(|_| self.mode == ContinuumMode::Automatic)
    }

    pub fn validate(&self) -> Result<(), String> {
        // Numbers a mode does not read are kept, and stop nothing.
        if let Some(color) = self.by_color() {
            color.validate()?;
        }
        if self.mode == ContinuumMode::Automatic && self.photometry.max_pixel_residual.is_none() {
            return Err("Automatic continuum subtraction requires pixel profile validation".into());
        }
        if self.mode == ContinuumMode::Manual && self.photometry.psf_matching.is_some() {
            return Err("Use Automatic continuum mode for measured PSF matching, or disable matching before entering manual weights".into());
        }
        if !self.broadband_amount.is_finite()
            || !(0.0..=1.0).contains(&self.broadband_amount)
            || self.lines.is_empty()
            || self.lines.keys().any(|r| {
                !matches!(
                    r,
                    StackColorRole::Ha | StackColorRole::Oiii | StackColorRole::Sii
                )
            })
            || self.lines.values().any(|v| {
                !v.amount.is_finite()
                    || !(0.0..=5.0).contains(&v.amount)
                    || v.coefficients.iter().any(|c| !c.is_finite() || *c < 0.0)
                    || v.reference_flux_ratios
                        .iter()
                        .any(|r| !r.is_finite() || *r <= 0.0)
            })
            || self
                .saturation
                .values()
                .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return Err("Emission amounts must be zero to five, broadband structure zero to one, and manual scales finite and positive".into());
        }
        Ok(())
    }
}

/// Fits the continuum under one emission line from broadband references:
/// the step PSF Guard's color previews run before they subtract it.
///
/// `line` and `references` are linear and on one grid, and still have
/// their stars, which the fit measures. `masks` has one entry per input,
/// the line first: the pixels its stack clipped, one byte each, or `None`
/// where the stack has no mask. An input has a mask exactly when its
/// source in `sources` gives a clipping revision. Every input needs a mask
/// or an explicit saturation level; without them the fit is skipped,
/// because a clipped star would bias it. In manual mode the settings' weights are
/// the plan, and the fit only supplies flux ratios it lacks.
pub fn fit_continuum_line(
    line: &LinearImage,
    references: &[&LinearImage],
    sources: &seiza_stacking::ContinuumSources,
    masks: &[Option<&[u8]>],
    config: &EmissionProcessing,
    settings: &EmissionLineSettings,
    label: &str,
) -> Result<seiza_stacking::ContinuumFitOutcome, String> {
    use seiza_stacking::{ContinuumFitOutcome, ContinuumOrigin, ContinuumPlan};
    let have_evidence = std::iter::once(&sources.narrowband)
        .chain(&sources.references)
        .all(|source| source.saturation.is_some() || source.clipping_revision.is_some());
    let mut photometry = config.photometry.clone();
    if config.by_color().is_some() {
        // Subtraction by color reads the stacks as they are, without
        // matched star profiles.
        photometry.psf_matching = None;
    }
    let measured = if have_evidence {
        seiza_stacking::measure_and_fit_continuum_masked(
            line,
            references,
            sources,
            masks,
            &[],
            &config.fit,
            &photometry,
        )
        .map_err(|error| error.to_string())?
    } else {
        ContinuumFitOutcome::Skipped {
            reason: seiza_stacking::ContinuumSkipReason::UnknownSaturation,
            detail: "Producer clipping maps or explicit physical working-unit limits are required for every input".into(),
            diagnostics: Default::default(),
        }
    };
    if config.mode != ContinuumMode::Manual {
        return Ok(measured);
    }
    if settings.coefficients.len() != references.len() {
        return Err(format!(
            "Enter {} manual continuum weights for {label}",
            references.len()
        ));
    }
    let ratios = if !settings.reference_flux_ratios.is_empty() {
        settings.reference_flux_ratios.clone()
    } else {
        match &measured {
            ContinuumFitOutcome::Fitted { plan } => plan.reference_flux_ratios.clone(),
            ContinuumFitOutcome::Skipped { diagnostics, .. } => {
                diagnostics.reference_flux_ratios.clone()
            }
        }
    };
    Ok(ContinuumFitOutcome::Fitted {
        plan: ContinuumPlan {
            schema_version: 1,
            psf_matching: None,
            sources: sources.clone(),
            coefficients: settings.coefficients.clone(),
            reference_flux_ratios: ratios,
            origin: ContinuumOrigin::Manual,
            diagnostics: None,
        },
    })
}

/// The channel a filter's name is for, as PSF Guard reads the FILTER of a
/// stack: `Ha`, `H-alpha`, `OIII`, `Lum` and the like. `None` for a name it
/// cannot place.
pub fn classify_filter(filter_name: &str) -> Option<StackColorRole> {
    let folded = filter_name
        .to_lowercase()
        .replace('α', "alpha")
        .replace('β', "beta");
    let compact = folded
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>();
    let exact = match compact.as_str() {
        "l" | "lum" | "luminance" => Some(StackColorRole::Luminance),
        "r" | "red" => Some(StackColorRole::Red),
        "g" | "green" => Some(StackColorRole::Green),
        "b" | "blue" => Some(StackColorRole::Blue),
        "ha" | "halpha" | "hydrogenalpha" => Some(StackColorRole::Ha),
        "oiii" | "o3" | "oxygeniii" => Some(StackColorRole::Oiii),
        "sii" | "s2" | "sulfurii" | "sulphurii" => Some(StackColorRole::Sii),
        _ => None,
    };
    if exact.is_some() {
        return exact;
    }
    let distinctive_suffix = [
        (StackColorRole::Ha, ["halpha", "hydrogenalpha"].as_slice()),
        (StackColorRole::Oiii, ["oiii", "oxygeniii"].as_slice()),
        (
            StackColorRole::Sii,
            ["sii", "sulfurii", "sulphurii"].as_slice(),
        ),
    ]
    .into_iter()
    .filter_map(|(role, aliases)| {
        aliases
            .iter()
            .any(|alias| compact.ends_with(alias))
            .then_some(role)
    })
    .collect::<Vec<_>>();
    if let [role] = distinctive_suffix.as_slice() {
        return Some(*role);
    }
    let tokens = folded
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect::<HashSet<_>>();
    let mut candidates = [
        (StackColorRole::Luminance, ["lum", "luminance"].as_slice()),
        (StackColorRole::Red, ["red"].as_slice()),
        (StackColorRole::Green, ["green"].as_slice()),
        (StackColorRole::Blue, ["blue"].as_slice()),
        (StackColorRole::Ha, ["ha", "halpha"].as_slice()),
        (StackColorRole::Oiii, ["oiii", "o3"].as_slice()),
        (StackColorRole::Sii, ["sii", "s2"].as_slice()),
    ]
    .into_iter()
    .filter_map(|(role, aliases)| {
        aliases
            .iter()
            .any(|alias| tokens.contains(alias))
            .then_some(role)
    })
    .collect::<Vec<_>>();
    if tokens.contains("h") && tokens.contains("alpha") {
        candidates.push(StackColorRole::Ha);
    }
    if tokens.contains("oxygen") && tokens.contains("iii") {
        candidates.push(StackColorRole::Oiii);
    }
    if (tokens.contains("sulfur") || tokens.contains("sulphur")) && tokens.contains("ii") {
        candidates.push(StackColorRole::Sii);
    }
    candidates.sort_unstable();
    candidates.dedup();
    match candidates.as_slice() {
        [role] => Some(*role),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layered stretch runs with a roll-off to white: the HDR one with
    /// no headroom, and the plain one as the HDR one without core
    /// compression, unless it compresses star cores itself.
    #[test]
    fn layered_stretches_run_with_a_roll_off_to_white() {
        let config = |model: serde_json::Value| {
            serde_json::from_value::<StackStretchRequest>(serde_json::json!({ "model": model }))
                .unwrap()
                .config()
                .model
        };
        let StretchModel::LayeredHdr(hdr) = config(serde_json::json!({ "type": "layered-hdr" }))
        else {
            panic!("the HDR layered stretch stays one");
        };
        assert_eq!(hdr.hdr.headroom, 0.0);
        assert!(hdr.hdr.core_compression > 0.0);
        let StretchModel::LayeredHdr(plain) =
            config(serde_json::json!({ "type": "layered", "target_background": 0.2 }))
        else {
            panic!("the plain layered stretch runs as the HDR one");
        };
        assert_eq!((plain.hdr.headroom, plain.hdr.core_compression), (0.0, 0.0));
        assert_eq!(plain.layered.target_background, 0.2);
        assert!(matches!(
            config(serde_json::json!({ "type": "layered", "dynamic_range_compression": 0.5 })),
            StretchModel::Layered(_)
        ));
    }

    #[test]
    fn a_region_drawn_in_the_settings_is_kept_with_or_without_the_catalog() {
        use seiza_background::{BackgroundConfig, CorrectionMode};
        let values: Vec<f32> = (0..64 * 64)
            .map(|at| {
                let (x, y) = ((at % 64) as f32 / 63.0, (at / 64) as f32 / 63.0);
                0.1 + x * 0.02 + y * 0.03
            })
            .collect();
        let image = LinearImage::new(64, 64, 1, values).unwrap();
        let drawn = ProtectedRegion::Ellipse {
            center: [0.5, 0.5],
            radii: [0.15, 0.15],
            rotation_degrees: 0.0,
        };
        let catalog = ProtectedRegion::Ellipse {
            center: [0.2, 0.2],
            radii: [0.05, 0.05],
            rotation_degrees: 0.0,
        };
        let extraction = |protect_catalog_emission| StackBackgroundExtraction {
            config: BackgroundConfig {
                protected_regions: vec![drawn.clone()],
                ..BackgroundConfig::default()
            },
            correction_mode: CorrectionMode::Subtract,
            strength: 1.0,
            protect_catalog_emission,
        };
        let protected = |on: bool| {
            let (fit, fallback) =
                fit_channel_background(&image, &extraction(on), vec![catalog.clone()], |_| {})
                    .unwrap();
            assert!(fallback.is_none());
            fit.diagnostics.protected_regions
        };
        assert_eq!(protected(true), 2);
        assert_eq!(protected(false), 1);
    }
    use seiza_background::{BackgroundConfig, CorrectionMode};

    /// Whether `point`, in fractions, is inside an ellipse, as Seiza's
    /// background fit tests it.
    fn inside(region: &ProtectedRegion, point: [f64; 2]) -> bool {
        let ProtectedRegion::Ellipse {
            center,
            radii,
            rotation_degrees,
        } = region
        else {
            panic!("an ellipse was expected");
        };
        let (sin, cos) = rotation_degrees.to_radians().sin_cos();
        let (dx, dy) = (point[0] - center[0], point[1] - center[1]);
        let x = (cos * dx + sin * dy) / radii[0];
        let y = (-sin * dx + cos * dy) / radii[1];
        x * x + y * y <= 1.0
    }

    /// A region drawn on the reference grid covers the same sky in a
    /// channel shifted, rotated and of another size: each pixel of the
    /// channel is inside the moved region exactly when the reference pixel
    /// it lands on is inside the region drawn.
    #[test]
    fn a_protected_region_moves_into_a_channels_own_frame() {
        let reference = (192, 128);
        let frame = (180, 140);
        let transform = SimilarityTransform {
            scale: 1.02,
            rotation_radians: 0.3,
            translation_x: 14.0,
            translation_y: -9.0,
        };
        let drawn = ProtectedRegion::Ellipse {
            center: [0.45, 0.55],
            radii: [0.2, 0.1],
            rotation_degrees: 25.0,
        };
        let moved =
            protected_regions_in_frame(std::slice::from_ref(&drawn), reference, frame, transform);
        let (mut agree, mut inside_count) = (0, 0);
        for y in 0..frame.1 {
            for x in 0..frame.0 {
                let own = [
                    x as f64 / (frame.0 - 1) as f64,
                    y as f64 / (frame.1 - 1) as f64,
                ];
                let (rx, ry) = transform.apply(x as f64, y as f64);
                let on_reference = [rx / (reference.0 - 1) as f64, ry / (reference.1 - 1) as f64];
                let expected = inside(&drawn, on_reference);
                // A pixel within a hair of the edge may round either way.
                if expected == inside(&moved[0], own) {
                    agree += 1;
                }
                inside_count += usize::from(expected);
            }
        }
        assert!(inside_count > 1000, "{inside_count}");
        assert!(agree + 4 >= frame.0 * frame.1, "{agree}");
        // Unmoved, the region would cover other pixels.
        let unmoved = (0..frame.0 * frame.1)
            .filter(|at| {
                let (x, y) = (at % frame.0, at / frame.0);
                let own = [
                    x as f64 / (frame.0 - 1) as f64,
                    y as f64 / (frame.1 - 1) as f64,
                ];
                let (rx, ry) = transform.apply(x as f64, y as f64);
                let on_reference = [rx / (reference.0 - 1) as f64, ry / (reference.1 - 1) as f64];
                inside(&drawn, own) != inside(&drawn, on_reference)
            })
            .count();
        assert!(unmoved > 500, "{unmoved}");
        // A polygon's corners move as points do.
        let polygon = ProtectedRegion::Polygon {
            points: vec![[0.2, 0.2], [0.8, 0.2], [0.5, 0.8]],
        };
        let ProtectedRegion::Polygon { points } =
            &protected_regions_in_frame(&[polygon], reference, frame, transform)[0]
        else {
            panic!("a polygon stays a polygon");
        };
        let (x, y) = (points[0][0] * 179.0, points[0][1] * 139.0);
        let (rx, ry) = transform.apply(x, y);
        assert!((rx - 0.2 * 191.0).abs() < 1e-9 && (ry - 0.2 * 127.0).abs() < 1e-9);
    }

    #[test]
    fn stars_unscreened_screen_back_onto_the_starless_image() {
        for (original, starless) in [(0.8_f32, 0.3_f32), (0.3, 0.3), (0.05, 0.0), (0.99, 0.95)] {
            let stars = unscreen(original, starless);
            // Screen: 1 - (1 - a)(1 - b).
            let screened = 1.0 - (1.0 - starless) * (1.0 - stars);
            assert!((screened - original).abs() < 1e-6, "{original} {starless}");
        }
        assert_eq!(unscreen(0.2, 0.4), 0.0, "a darker original gives no star");
        assert!(unscreen(f32::NAN, 0.1).is_nan());
        // Under an HDR picture's peak, as Seiza's compositor screens.
        let peak = 2.45_f32;
        for (original, starless) in [(0.9_f32, 0.2_f32), (2.0, 0.7), (2.45, 1.2), (0.5, 0.5)] {
            let stars = unscreen_under_peak(original, starless, peak);
            let screened = peak - (peak - starless) * (peak - stars) / peak;
            assert!(
                (screened - original).abs() < 1e-5,
                "{original} over {starless}"
            );
        }
        assert_eq!(unscreen_under_peak(1.0, 2.45, peak), 0.0);
    }
    use seiza_stacking::SimilarityTransform;

    const WIDTH: usize = 96;
    const HEIGHT: usize = 64;

    /// A channel with a curved background and a deterministic ripple that
    /// stands in for sky noise.
    fn channel(curve: f32) -> LinearImage {
        let data = (0..WIDTH * HEIGHT)
            .map(|index| {
                let (x, y) = (index % WIDTH, index / WIDTH);
                let nx = x as f32 / (WIDTH - 1) as f32 * 2.0 - 1.0;
                let ny = y as f32 / (HEIGHT - 1) as f32 * 2.0 - 1.0;
                0.2 - curve * (nx * nx + ny * ny) + ((x * 7 + y * 13) % 11) as f32 * 2.0e-4
            })
            .collect();
        LinearImage::new(WIDTH, HEIGHT, 1, data).unwrap()
    }

    fn extraction(mode: CorrectionMode, strength: f64) -> StackBackgroundExtraction {
        StackBackgroundExtraction {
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
            correction_mode: mode,
            strength,
            protect_catalog_emission: false,
        }
    }

    /// Two channels corrected at `strength` and placed on another grid.
    fn corrected_and_placed(mode: CorrectionMode, strength: f64) -> Vec<Vec<f32>> {
        let mut images = [channel(0.05), channel(0.02)];
        let [first, second] = &mut images;
        let mut channels = [
            (StackColorRole::Red, first),
            (StackColorRole::Green, second),
        ];
        correct_channel_backgrounds(
            &mut channels,
            &extraction(mode, strength),
            |_| Vec::new(),
            |_, _| Ok(()),
        )
        .unwrap();
        let transform = SimilarityTransform {
            scale: 1.0,
            rotation_radians: 0.01,
            translation_x: 3.4,
            translation_y: -2.2,
        };
        images
            .iter()
            .map(|image| {
                resample_to_reference_with_gpu(image, WIDTH, HEIGHT, transform, &GpuOptions::cpu())
                    .unwrap()
                    .data
            })
            .collect()
    }

    /// Studio moves the strength by blending the uncorrected channel with
    /// the fully corrected one. That equals correcting at the strength,
    /// because the correction changes each sample in proportion to the
    /// strength and resampling keeps proportions.
    #[test]
    fn a_strength_between_is_a_blend_of_uncorrected_and_fully_corrected() {
        for mode in [CorrectionMode::Subtract, CorrectionMode::Divide] {
            let before = corrected_and_placed(mode, 0.0);
            let after = corrected_and_placed(mode, 1.0);
            // The correction did something to blend.
            let moved = before[0]
                .iter()
                .zip(&after[0])
                .any(|(a, b)| a.is_finite() && b.is_finite() && (a - b).abs() > 1.0e-3);
            assert!(moved, "{mode:?}");
            for strength in [0.25_f32, 0.7] {
                let direct = corrected_and_placed(mode, f64::from(strength));
                for channel in 0..2 {
                    let mut compared = 0;
                    for ((a, b), d) in before[channel]
                        .iter()
                        .zip(&after[channel])
                        .zip(&direct[channel])
                    {
                        if !(a.is_finite() && b.is_finite() && d.is_finite()) {
                            continue;
                        }
                        let blended = a + (b - a) * strength;
                        assert!(
                            (blended - d).abs() < 2.0e-6,
                            "{mode:?} at {strength}: blended {blended}, corrected {d}"
                        );
                        compared += 1;
                    }
                    assert!(compared > WIDTH * HEIGHT / 2);
                }
            }
        }
    }

    #[test]
    fn an_observer_can_stop_a_step() {
        let mut image = channel(0.05);
        let untouched = image.clone();
        let stopped = correct_channel_backgrounds(
            &mut [(StackColorRole::Red, &mut image)],
            &extraction(CorrectionMode::Subtract, 1.0),
            |_| Vec::new(),
            |_, event| match event {
                BackgroundEvent::Correcting => Err("stopped".to_string()),
                _ => Ok(()),
            },
        );
        assert_eq!(stopped, Err("stopped".to_string()));
        assert_eq!(image.data, untouched.data);
    }

    /// Stars of a field, as places and brightness on the 1×1 grid.
    fn star_field(seed: u64, (width, height): (usize, usize)) -> Vec<(f64, f64, f64)> {
        let mut state = seed;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        (0..400)
            .map(|_| {
                (
                    next() * width as f64,
                    next() * height as f64,
                    0.02 + 0.6 * next().powi(4),
                )
            })
            .collect()
    }

    /// `stars` as `placed` maps them, on a noisy sky.
    fn draw(
        stars: &[(f64, f64, f64)],
        (width, height): (usize, usize),
        placed: SimilarityTransform,
    ) -> LinearImage {
        let mut state = 0x9e37_79b9_u32;
        let mut data: Vec<f32> = (0..width * height)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                0.05 + 0.001 * (state as f32 / u32::MAX as f32 - 0.5)
            })
            .collect();
        for &(x, y, peak) in stars {
            let (x, y) = placed.apply(x, y);
            for row in (y - 9.0).max(0.0) as usize..((y + 10.0).max(0.0) as usize).min(height) {
                for column in (x - 9.0).max(0.0) as usize..((x + 10.0).max(0.0) as usize).min(width)
                {
                    let square = (column as f64 - x).powi(2) + (row as f64 - y).powi(2);
                    data[row * width + column] += (peak * (-square / 6.5).exp()) as f32;
                }
            }
        }
        LinearImage::new(width, height, 1, data).unwrap()
    }

    const FIELD: (usize, usize) = (1200, 900);
    /// Where the second channel's stars are, beside the reference's.
    const MOVED: SimilarityTransform = SimilarityTransform {
        scale: 1.0,
        rotation_radians: 0.004,
        translation_x: 14.0,
        translation_y: -9.0,
    };

    fn register_one(
        reference: &LinearImage,
        channel: &LinearImage,
    ) -> Result<RegistrationResult, String> {
        register_channels(
            (StackColorRole::Ha, reference),
            &[(StackColorRole::Oiii, channel)],
            &GpuOptions::cpu(),
            |_, _| Ok(()),
        )
        .map(|mut registered| registered.remove(0).1)
    }

    /// The farthest `transform` puts a star of the binned `channel` from
    /// its place on the reference.
    fn worst_error(
        stars: &[(f64, f64, f64)],
        transform: SimilarityTransform,
        to_channel: SimilarityTransform,
        to_reference: SimilarityTransform,
    ) -> f64 {
        stars
            .iter()
            .map(|&(x, y, _)| {
                let (at_x, at_y) = MOVED.then(to_channel).apply(x, y);
                let (found_x, found_y) = transform.apply(at_x, at_y);
                let (x, y) = to_reference.apply(x, y);
                (found_x - x).hypot(found_y - y)
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_binned_channel_is_registered_to_an_unbinned_reference() {
        let stars = star_field(12_345, FIELD);
        let reference = draw(&stars, FIELD, SimilarityTransform::IDENTITY);
        let channel = draw(&stars, FIELD, MOVED);
        for factor in BINNING_RATIOS {
            let binned = channel.binned(factor).unwrap();
            let found = register_one(&reference, &binned).unwrap();
            assert!(
                (found.transform.scale - f64::from(factor)).abs() < 0.01,
                "{found:?}"
            );
            let worst = worst_error(
                &stars,
                found.transform,
                bin(factor),
                SimilarityTransform::IDENTITY,
            );
            assert!(worst < 0.5, "binned {factor}: {worst} px, {found:?}");
        }
        // One after another, against one reference.
        let (two, three) = (channel.binned(2).unwrap(), channel.binned(3).unwrap());
        let registered = register_channels(
            (StackColorRole::Ha, &reference),
            &[
                (StackColorRole::Oiii, &two),
                (StackColorRole::Sii, &channel),
                (StackColorRole::Red, &three),
            ],
            &GpuOptions::cpu(),
            |_, _| Ok(()),
        )
        .unwrap();
        let scales: Vec<f64> = registered
            .iter()
            .map(|(_, found)| found.transform.scale.round())
            .collect();
        assert_eq!(scales, [2.0, 1.0, 3.0]);
    }

    #[test]
    fn an_unbinned_channel_is_registered_to_a_binned_reference() {
        let stars = star_field(54_321, FIELD);
        let reference = draw(&stars, FIELD, SimilarityTransform::IDENTITY);
        let channel = draw(&stars, FIELD, MOVED);
        for factor in BINNING_RATIOS {
            let binned = reference.binned(factor).unwrap();
            let found = register_one(&binned, &channel).unwrap();
            let worst = worst_error(
                &stars,
                found.transform,
                SimilarityTransform::IDENTITY,
                bin(factor),
            );
            assert!(worst < 0.5, "binned {factor}: {worst} px, {found:?}");
        }
    }

    #[test]
    fn a_binned_channel_that_was_cropped_is_registered() {
        let stars = star_field(777, FIELD);
        let reference = draw(&stars, FIELD, SimilarityTransform::IDENTITY);
        let binned = draw(&stars, FIELD, MOVED).binned(2).unwrap();
        let (left, top) = (70, 50);
        let cropped = binned
            .crop(seiza_stacking::ReferenceRegion {
                x: left,
                y: top,
                width: 400,
                height: 330,
            })
            .unwrap();
        let found = register_one(&reference, &cropped).unwrap();
        let crop = SimilarityTransform {
            translation_x: -(left as f64),
            translation_y: -(top as f64),
            ..SimilarityTransform::IDENTITY
        };
        let worst = worst_error(
            &stars,
            found.transform,
            bin(2).then(crop),
            SimilarityTransform::IDENTITY,
        );
        assert!(worst < 0.5, "{worst} px, {found:?}");
    }

    #[test]
    fn channels_of_different_fields_do_not_match_across_binning() {
        let gpu = GpuOptions::cpu();
        for seed in 1..9 {
            let field = |seed| {
                draw(
                    &star_field(seed, FIELD),
                    FIELD,
                    SimilarityTransform::IDENTITY,
                )
            };
            let (reference, other) = (field(seed * 101), field(seed * 7_919));
            let mut across = AcrossBinning::new(&reference, &gpu);
            for channel in [other.binned(2).unwrap(), other] {
                for (coarser, factor) in across.attempts(&channel) {
                    let found = across.register(&channel, coarser, factor);
                    assert!(found.is_none(), "{coarser:?} {factor}: {found:?}");
                }
            }
        }
    }

    #[test]
    fn the_size_of_the_stacks_sets_which_binning_is_tried_first() {
        let gpu = GpuOptions::cpu();
        let blank =
            |width, height| LinearImage::new(width, height, 1, vec![0.0; width * height]).unwrap();
        let reference = blank(400, 300);
        let first =
            |width, height| AcrossBinning::new(&reference, &gpu).attempts(&blank(width, height))[0];
        assert_eq!(first(200, 150), (Coarser::Channel, 2));
        assert_eq!(first(133, 100), (Coarser::Channel, 3));
        assert_eq!(first(1600, 1200), (Coarser::Reference, 4));
        assert_eq!(
            AcrossBinning::new(&reference, &gpu)
                .attempts(&blank(200, 150))
                .len(),
            6
        );
    }

    #[test]
    fn a_stopped_registration_tries_no_further_binning() {
        let stars = star_field(99, FIELD);
        let reference = draw(&stars, FIELD, SimilarityTransform::IDENTITY);
        let other = draw(
            &star_field(4_242, FIELD),
            FIELD,
            SimilarityTransform::IDENTITY,
        );
        let mut heard = 0;
        let error = register_channels(
            (StackColorRole::Ha, &reference),
            &[(StackColorRole::Oiii, &other)],
            &GpuOptions::cpu(),
            |_, event| match event {
                RegistrationEvent::Registering => {
                    heard += 1;
                    if heard == 2 {
                        Err("stopped".to_string())
                    } else {
                        Ok(())
                    }
                }
                _ => Ok(()),
            },
        )
        .unwrap_err();
        assert_eq!((error.as_str(), heard), ("stopped", 2));
    }

    #[test]
    fn a_channel_placed_on_a_coarser_grid_averages_its_pixels() {
        // Alternating columns: their mean is 0.5, and a plain resample at
        // half the scale can read one kind of column alone.
        let (width, height) = (64, 48);
        let striped = LinearImage::new(
            width,
            height,
            1,
            (0..width * height)
                .map(|index| ((index % width / 2) % 2) as f32)
                .collect(),
        )
        .unwrap();
        let placed = resample_onto(&striped, (16, 12), bin(4), &GpuOptions::cpu()).unwrap();
        assert_eq!((placed.width, placed.height), (16, 12));
        assert!(
            placed.data.iter().all(|value| (value - 0.5).abs() < 1.0e-6),
            "{:?}",
            &placed.data[..16]
        );
    }
}
