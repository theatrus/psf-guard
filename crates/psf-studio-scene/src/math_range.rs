//! The range of a Pixel math step's result over the whole picture, which
//! the step needs when it rescales a result that leaves the picture's
//! range: the lowest and the highest value its expressions give anywhere.
//!
//! The range is measured, not estimated: the picture is rendered on the
//! CPU up to the step, with the step's result left as computed and shown
//! everywhere, and every pixel is read. A scene keeps the ranges measured
//! for it by a key of everything beneath the step, so a change beneath
//! the step, or to its expressions, measures again.

use seiza_compose::picture::{FinishKind, LayerKind, Picture};
use seiza_compose::render::{render, RenderOptions, Sink, Source};
use seiza_compose::ReferenceRegion;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The ranges measured so far, by [`crate::scene::Scene::range_key`].
pub type Ranges = Arc<Mutex<HashMap<u64, [f32; 2]>>>;

/// Where a step is in a picture: among its layers, or its Finish steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StepAt {
    Layer(usize),
    Finish(usize),
}

/// A range not measured yet. A step with it is drawn as computed.
pub const NOT_MEASURED: [f32; 2] = [f32::NAN, f32::NAN];

/// `picture` ending at the Pixel math step `at`, with the step's result as
/// computed and shown everywhere: at full opacity, behind no mask. `None`
/// when `at` is no Pixel math step.
pub fn unscaled_up_to(picture: &Picture, at: StepAt) -> Option<Picture> {
    let unscaled = |kind: &FinishKind| match kind {
        FinishKind::PixelMath(step) => Some(FinishKind::PixelMath(Arc::new(step.unscaled()))),
        _ => None,
    };
    let mut ending = picture.clone();
    match at {
        StepAt::Layer(index) => {
            ending.layers.truncate(index + 1);
            ending.finish.clear();
            let layer = ending.layers.last_mut()?;
            let LayerKind::Step(kind) = &layer.kind else {
                return None;
            };
            layer.kind = LayerKind::Step(unscaled(kind)?);
            layer.opacity = 1.0;
            layer.mask = None;
            layer.clip = None;
            layer.computed = None;
            layer.range = None;
        }
        StepAt::Finish(index) => {
            ending.finish.truncate(index + 1);
            let step = ending.finish.last_mut()?;
            step.kind = unscaled(&step.kind)?;
            step.opacity = 1.0;
            step.mask = None;
            step.range = None;
        }
    }
    Some(ending)
}

/// The lowest and the highest value of red, green and blue a sink is
/// handed.
#[derive(Default)]
struct Extremes(Mutex<Option<[f32; 2]>>);

impl Sink for Extremes {
    fn put(&self, _: ReferenceRegion, rgb: &[f32]) -> Result<(), seiza_compose::Error> {
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        // A pixel no input covers is not a number, and is no result.
        for value in rgb.iter().filter(|value| value.is_finite()) {
            low = low.min(*value);
            high = high.max(*value);
        }
        if low <= high {
            let mut extremes = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
            *extremes = Some(match *extremes {
                Some([least, most]) => [least.min(low), most.max(high)],
                None => [low, high],
            });
        }
        Ok(())
    }
}

/// The lowest and the highest value of `picture` over `region`, every
/// pixel read. `None` for a picture with no pixel that is a number.
pub fn extremes(
    picture: &Picture,
    source: &dyn Source,
    region: ReferenceRegion,
    options: &RenderOptions<'_>,
) -> Result<Option<[f32; 2]>, seiza_compose::Error> {
    let sink = Extremes::default();
    render(picture, source, region, &sink, options)?;
    Ok(sink
        .0
        .into_inner()
        .unwrap_or_else(|poison| poison.into_inner()))
}
