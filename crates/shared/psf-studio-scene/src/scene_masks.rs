//! How a scene reads the masks and heals of a document's layers and
//! steps: their strokes, what kind of mask each is, and where a heal
//! copies from.

use super::*;

/// Whether the canvas draws a step's mask: none, a painted one or a range
/// mask. A shared mask on a step is kept in the document, and the step is
/// left out rather than drawn over the whole picture.
pub(super) fn draws_step_mask(mask: &Option<MaskRecord>) -> bool {
    matches!(
        mask,
        None | Some(MaskRecord::Painted(_)) | Some(MaskRecord::Range { .. })
    )
}

/// A record's range mask as Seiza draws it.
pub(super) fn range_of(mask: &Option<MaskRecord>) -> Option<seiza_compose::picture::RangeMask> {
    match mask {
        Some(MaskRecord::Range { low, high, feather }) => Some(seiza_compose::picture::RangeMask {
            low: *low,
            high: *high,
            feather: *feather,
        }),
        Some(MaskRecord::Painted(_) | MaskRecord::Shared { .. }) | None => None,
    }
}

/// The parts of the mask that limits a layer, gradients first and then
/// strokes: its painted mask, or the mask painted behind its shared mask.
pub fn layer_strokes(layer: &LayerRecord) -> Vec<MaskPart> {
    match (&layer.mask, &layer.painted_too) {
        (Some(MaskRecord::Shared { .. }), Some(too)) => {
            mask_strokes(&Some(MaskRecord::Painted(too.clone())))
        }
        _ => mask_strokes(&layer.mask),
    }
}

pub(super) fn mask_strokes(mask: &Option<MaskRecord>) -> Vec<MaskPart> {
    match mask {
        Some(MaskRecord::Painted(mask)) => mask.parts(),
        Some(MaskRecord::Range { .. } | MaskRecord::Shared { .. }) | None => Vec::new(),
    }
}

/// The strokes that limit a step: its painted mask, or a heal's own stroke.
pub fn step_strokes(step: &StepRecord) -> Vec<MaskPart> {
    match &step.kind {
        StepKind::Heal { stroke, .. } => segments(stroke).into_iter().map(Into::into).collect(),
        StepKind::Operation { .. } => mask_strokes(&step.mask),
    }
}

/// The strokes of a heal of one layer or of an input, each as strong as the
/// step's opacity. Such a heal copies as much as its mask covers, so a
/// stroke at half strength heals by half.
pub(super) fn heal_strokes(step: &StepRecord) -> Vec<MaskPart> {
    let strength = step.opacity.clamp(0.0, 1.0);
    step_strokes(step)
        .into_iter()
        .map(|part| part.with(part.value() * strength, part.blend()))
        .collect()
}

/// What kind of mask a step has, in a word or two.
pub(super) fn mask_kind(mask: &Option<MaskRecord>) -> &'static str {
    match mask {
        Some(MaskRecord::Painted(_)) => "painted mask",
        Some(MaskRecord::Range { .. }) => "range mask",
        Some(MaskRecord::Shared { .. }) => "shared mask",
        None => "mask",
    }
}

/// Adds a heal of one layer to a scene.
pub(super) fn push_heal(
    heals: &mut Vec<LayerHeal>,
    layer: usize,
    before_stretch: bool,
    step: &StepRecord,
    mask: Option<usize>,
) {
    let StepKind::Heal {
        offset,
        shift,
        matched,
        ..
    } = &step.kind
    else {
        return;
    };
    // A heal with no stroke heals nothing.
    if let Some(mask) = mask {
        heals.push(LayerHeal {
            layer,
            before_transfer: before_stretch,
            offset: *offset,
            shift: shift.first().copied().unwrap_or(0.0),
            matched: heal_match(matched),
            mask,
        });
    }
}

/// What a heal adds along its stroke, as the compositor reads it.
pub(super) fn heal_match(
    matched: &Option<crate::studio_model::HealSurface>,
) -> Option<std::sync::Arc<seiza_compose::heal::HealMatch>> {
    matched
        .as_ref()
        .map(|surface| std::sync::Arc::new(surface.to_match()))
}

/// The offset a heal of `stroke` copies from, with its whole source inside
/// an image of `size`. A source outside the image has nothing to copy: the
/// canvas would copy what is around the image, and an export would leave
/// the pixels as they are.
///
/// `wanted` is the offset an Option-click set, moved inside the image when
/// its source is not. Without one, the source is three radii away: to the
/// right, or the first of left, below and above that fits.
pub fn heal_offset_inside(stroke: &Stroke, wanted: Option<[i64; 2]>, size: (u32, u32)) -> [i64; 2] {
    let reach = stroke.radius.max(0.0);
    // For each axis, the offsets whose source stays inside the image.
    let range = |axis: usize, limit: u32| -> Option<(i64, i64)> {
        let (low, high) = stroke
            .points
            .iter()
            .map(|point| point[axis])
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), value| {
                (low.min(value), high.max(value))
            });
        if limit == 0 || !low.is_finite() || !high.is_finite() {
            return None;
        }
        let least = (reach - low).ceil() as i64;
        let most = (limit as f32 - reach - high).floor() as i64;
        (least <= most).then_some((least, most))
    };
    let ranges = [range(0, size.0), range(1, size.1)];
    let fits = |offset: [i64; 2]| {
        ranges
            .iter()
            .zip(offset)
            .all(|(range, value)| range.is_none_or(|(least, most)| (least..=most).contains(&value)))
    };
    let inside = |offset: [i64; 2]| -> [i64; 2] {
        std::array::from_fn(|axis| match ranges[axis] {
            Some((least, most)) => offset[axis].clamp(least, most),
            // A stroke as wide as the image: the source is left as set.
            None => offset[axis],
        })
    };
    match wanted {
        Some(offset) => inside(offset),
        None => {
            let away = (stroke.radius * 3.0) as i64;
            let tries = [[away, 0], [-away, 0], [0, away], [0, -away]];
            tries
                .into_iter()
                .find(|offset| fits(*offset))
                .unwrap_or_else(|| inside(tries[0]))
        }
    }
}
