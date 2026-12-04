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

/// The part of a picture a result is measured over (x, y, width and
/// height): the rectangle every input covers, which the store records as
/// its automatic crop, or all of a picture `width` by `height` whose store
/// records none. Outside that rectangle some input has no pixel, and the
/// picture there is not a result of the expressions.
pub fn measured_region(automatic: Option<[u32; 4]>, (width, height): (u32, u32)) -> [u32; 4] {
    match automatic {
        Some([x, y, w, h]) if w > 0 && h > 0 && x + w <= width && y + h <= height => [x, y, w, h],
        _ => [0, 0, width, height],
    }
}

/// Square patches that together cover `region` (x, y, width, height), for
/// a canvas that reads the picture back from the GPU a patch at a time:
/// their top-left corners and their side, `side` or the region's shorter
/// side when that is less. The last patch of a row or a column lies
/// against the region's edge, over part of the patch before it.
pub fn patches_over(region: [u32; 4], side: u32) -> (Vec<[u32; 2]>, u32) {
    let [left, top, width, height] = region;
    let side = side.min(width).min(height).max(1);
    let along = |from: u32, length: u32| -> Vec<u32> {
        let count = length.div_ceil(side).max(1);
        (0..count)
            .map(|at| from + (at * side).min(length.saturating_sub(side)))
            .collect()
    };
    let columns = along(left, width);
    let patches = along(top, height)
        .into_iter()
        .flat_map(|y| columns.iter().map(move |x| [*x, y]))
        .collect();
    (patches, side)
}

/// The lowest and the highest of `samples` that are numbers, with
/// `so_far`.
pub fn extremes_of(samples: &[f32], so_far: Option<[f32; 2]>) -> Option<[f32; 2]> {
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    for value in samples.iter().filter(|value| value.is_finite()) {
        low = low.min(*value);
        high = high.max(*value);
    }
    if low > high {
        return so_far;
    }
    Some(match so_far {
        Some([least, most]) => [least.min(low), most.max(high)],
        None => [low, high],
    })
}

/// The lowest and the highest value of red, green and blue a sink is
/// handed.
#[derive(Default)]
struct Extremes(Mutex<Option<[f32; 2]>>);

impl Sink for Extremes {
    fn put(&self, _: ReferenceRegion, rgb: &[f32]) -> Result<(), seiza_compose::Error> {
        // A pixel no input covers is not a number, and is no result.
        let mut extremes = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        *extremes = extremes_of(rgb, *extremes);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_cover_a_region_and_stay_inside_it() {
        let (patches, side) = patches_over([10, 20, 1100, 700], 512);
        assert_eq!(side, 512);
        assert_eq!(
            patches,
            [
                [10, 20],
                [522, 20],
                [598, 20],
                [10, 208],
                [522, 208],
                [598, 208]
            ]
        );
        // A region smaller than a patch is one patch of its shorter side.
        assert_eq!(
            patches_over([0, 0, 300, 200], 512),
            (vec![[0, 0], [100, 0]], 200)
        );
        assert_eq!(
            extremes_of(&[f32::NAN, 0.5, -1.0], Some([0.0, 0.2])),
            Some([-1.0, 0.5])
        );
        assert_eq!(extremes_of(&[f32::NAN], None), None);
    }
}
