//! The steps of color processing, each as one function that PSF Guard's
//! color previews and PSF-Studio both call.
//!
//! A step here holds the order of the Seiza calls and the rules around
//! them. It knows nothing of jobs, caches or progress bars: a caller passes
//! a function that hears what the step is doing, and may stop it.
//!
//! Registration, the processing tools of one channel, the background step
//! and the measuring of color calibration gains are here. The rest of the color pipeline still lives in
//! `server::stack_preview::color` and moves here step by step.

use crate::server::stack_preview::color_calibration::interleave;
use crate::server::stack_preview::rc_astro::{self, RcAstroOutcome};
use crate::server::workers::rc_astro::RcAstroRunner;
use seiza_stacking::{CancelSignal, LinearImage};
use std::path::Path;
// Registration, background extraction and display stretches are shared
// with PSF Studio.
pub use psf_studio_core::color::{
    correct_channel_backgrounds, fit_channel_background, fit_continuum_line, fit_uses_model,
    place_on_reference, refit_channel_background, register_channels, stretch_for_display, unscreen,
    BackgroundEvent, DisplayStretch, RegistrationEvent, MAX_REGISTRATION_RMS_PIXELS,
};

/// What a chain of processing tools is doing.
pub enum ToolEvent<'a> {
    /// A tool is running: its name as a person reads it, and how far the
    /// whole chain has got, from 0 to 1.
    Running { label: &'a str, fraction: f32 },
}

// A chain resolved against the tools a host offers is shared with PSF
// Studio; PSF Guard resolves one against its workers.
pub use psf_studio_core::tools::host::ToolChain;

/// Runs a chain of processing tools on one linear image: sharpening, noise
/// reduction and star removal, each by the provider the chain names
/// (RC-Astro's BlurXTerminator, NoiseXTerminator and StarXTerminator, or
/// Seiza's noise model or sharpen model).
///
/// Each step's result is kept under `cache`, so a chain that ran before
/// returns at once, and a chain that grew by one tool runs only that tool.
/// `before_step` is read before each tool starts; an error ends the chain
/// there. `cancel` stops the tool in hand.
///
/// Returns the processed image, and the stars when star removal kept them.
#[allow(clippy::too_many_arguments)]
pub fn run_tool_chain(
    runner: RcAstroRunner<'_>,
    cache: &Path,
    chain: &ToolChain,
    image: &LinearImage,
    headers: &[(String, seiza_fits::HeaderValue)],
    cancel: Option<&CancelSignal>,
    mut observe: impl FnMut(ToolEvent<'_>),
    before_step: &mut dyn FnMut() -> Result<(), String>,
) -> Result<RcAstroOutcome, String> {
    rc_astro::apply_rc_astro(
        runner,
        cache,
        &chain.ids,
        &chain.config,
        &chain.schemas,
        image,
        headers,
        &mut |label, fraction| observe(ToolEvent::Running { label, fraction }),
        cancel,
        before_step,
    )
}

// Deconvolution of one channel, with the identity its result is kept
// under, is shared with PSF Studio.
pub use psf_studio_core::tools::deconvolution::{
    apply_deconvolution as deconvolve, ChannelDeconvolution,
};

/// Stretches the stars of calibrated red, green and blue into one display
/// layer, with Seiza's star stretch: the step PSF Guard's RGB stars use.
///
/// `original` holds the three channels with their stars and `starless` the
/// same channels after star removal, both linear and with the same
/// calibration. `amount` is from 0 to 8. The result is each channel's stars
/// from 0 to 1, ready to screen over a picture; the three share one scale,
/// so the stars keep their colors.
pub fn stretch_star_layer(
    original: [&LinearImage; 3],
    starless: [&LinearImage; 3],
    amount: f64,
) -> Result<[Vec<f32>; 3], String> {
    let original = interleave(original[0], original[1], original[2])?;
    let starless = interleave(starless[0], starless[1], starless[2])?;
    let layer = seiza_compose::stretch_rgb_stars(&original, &starless, amount)
        .map_err(|error| error.to_string())?;
    let pixels = layer.data.len() / 3;
    let mut channels = [
        Vec::with_capacity(pixels),
        Vec::with_capacity(pixels),
        Vec::with_capacity(pixels),
    ];
    for pixel in layer.data.as_chunks::<3>().0 {
        for (channel, value) in channels.iter_mut().zip(pixel) {
            channel.push(*value);
        }
    }
    Ok(channels)
}
