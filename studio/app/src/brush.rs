//! The mask brush and the heal brush: their size and feather, the keys that
//! change them, and the outline the canvas draws at the pointer.
//!
//! The outline is part of the stroke overlay. `refresh_canvas` keeps the
//! overlay without it in `Studio::overlay_base`; a pointer move replaces
//! the canvas's strokes with that and the outline, and builds no scene.

use super::{Studio, Tool};
use gpui::{Keystroke, Pixels, Point};
use seiza_compose::picture::Segment;

/// The smallest and largest brush radius, in points on screen.
pub(super) const SMALLEST: f32 = 2.0;
pub(super) const LARGEST: f32 = 200.0;
/// The brush's radius when Studio opens, in points on screen.
pub(super) const DEFAULT_SIZE: f32 = 24.0;
/// The feather when Studio opens: the outer 40% of the radius fades.
pub(super) const DEFAULT_FEATHER: f32 = 0.4;
/// The widest blur the Blur slider gives a painted mask, in document pixels.
pub(super) const WIDEST_BLUR: f32 = 64.0;
/// How much one press of `[` or `]` changes the size by.
const SIZE_STEP: f32 = 1.15;
/// How much one press of `{` or `}` changes the feather by.
const FEATHER_STEP: f32 = 0.1;

/// A stroke's hardness for a feather: where its edge starts to fade, as a
/// share of the radius.
pub(super) fn hardness(feather: f32) -> f32 {
    if feather.is_finite() {
        1.0 - feather.clamp(0.0, 1.0)
    } else {
        1.0 - DEFAULT_FEATHER
    }
}

/// The size one key press larger or smaller, kept between the smallest and
/// the largest.
pub(super) fn stepped_size(size: f32, larger: bool) -> f32 {
    let stepped = if larger {
        size * SIZE_STEP
    } else {
        size / SIZE_STEP
    };
    stepped.clamp(SMALLEST, LARGEST)
}

/// The feather one key press softer or harder: the next tenth, from 0 to 1.
pub(super) fn stepped_feather(feather: f32, softer: bool) -> f32 {
    let tenths = (feather.clamp(0.0, 1.0) / FEATHER_STEP).round();
    let stepped = if softer { tenths + 1.0 } else { tenths - 1.0 };
    (stepped * FEATHER_STEP).clamp(0.0, 1.0)
}

/// The Size slider's position, from 0 to 1, for a size. The slider gives
/// fine brushes most of its travel.
pub(super) fn size_position(size: f32) -> f32 {
    ((size - SMALLEST) / (LARGEST - SMALLEST))
        .clamp(0.0, 1.0)
        .sqrt()
}

/// The size at a position of the Size slider.
pub(super) fn size_at(position: f32) -> f32 {
    let position = position.clamp(0.0, 1.0);
    SMALLEST + position * position * (LARGEST - SMALLEST)
}

/// The Blur slider's position, from 0 to 1, for a blur in document pixels.
pub(super) fn blur_position(blur: f32) -> f32 {
    (blur / WIDEST_BLUR).clamp(0.0, 1.0).sqrt()
}

/// The blur at a position of the Blur slider.
pub(super) fn blur_at(position: f32) -> f32 {
    let position = position.clamp(0.0, 1.0);
    position * position * WIDEST_BLUR
}

/// A circle of `radius` about `center` as overlay segments `line` wide
/// either side, drawn at `value` of the overlay's strength. A larger
/// circle has more sides, so it stays round on screen.
pub(super) fn ring(center: [f32; 2], radius: f32, line: f32, value: f32) -> Vec<Segment> {
    if !(radius.is_finite() && radius > 0.0 && line.is_finite() && line > 0.0) {
        return Vec::new();
    }
    let around = std::f32::consts::TAU * radius;
    let sides = ((around / (line * 6.0)).ceil() as usize).clamp(12, 96);
    let corner = |side: usize| {
        let angle = std::f32::consts::TAU * side as f32 / sides as f32;
        [
            center[0] + radius * angle.cos(),
            center[1] + radius * angle.sin(),
        ]
    };
    (0..sides)
        .map(|side| Segment {
            from: corner(side),
            to: corner(side + 1),
            radius: line,
            hardness: 1.0,
            value,
            blend: Default::default(),
        })
        .collect()
}

/// A brush's outline about `center`: a ring at its radius and, when the
/// brush has a feather, a fainter ring where its edge starts to fade.
pub(super) fn outline(center: [f32; 2], radius: f32, hardness: f32, line: f32) -> Vec<Segment> {
    let mut drawn = ring(center, radius, line, 1.0);
    if hardness < 1.0 && radius * hardness > line * 2.0 {
        drawn.extend(ring(center, radius * hardness, line, 0.5));
    }
    drawn
}

/// What a key does to the brush.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BrushKey {
    Smaller,
    Larger,
    Softer,
    Harder,
}

/// What a key press does to the brush: `[` and `]` change its size, and
/// with Shift (`{` and `}`) its feather. `None` for any other key, and for
/// one held with Command, Control or Option.
pub(super) fn brush_key(keystroke: &Keystroke) -> Option<BrushKey> {
    let modifiers = &keystroke.modifiers;
    if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
        return None;
    }
    match (keystroke.key.as_str(), modifiers.shift) {
        ("[", false) => Some(BrushKey::Smaller),
        ("]", false) => Some(BrushKey::Larger),
        ("[", true) | ("{", _) => Some(BrushKey::Softer),
        ("]", true) | ("}", _) => Some(BrushKey::Harder),
        _ => None,
    }
}

impl Studio {
    /// Whether the tool in hand is a brush: the mask brush or the heal
    /// brush.
    pub(super) fn brushing(&self) -> bool {
        matches!(self.tool, Tool::Brush | Tool::Heal)
    }

    /// The hardness of the strokes the brush makes.
    pub(super) fn brush_hardness(&self) -> f32 {
        hardness(self.brush_feather)
    }

    /// The brush's outline at the pointer, in document pixels: nothing
    /// while a stroke is drawn, with another tool, or with the pointer off
    /// the canvas. With a heal source set, the same outline where the next
    /// stroke copies from, with a cross at its centre.
    fn brush_outline(&self) -> Vec<Segment> {
        let Some(at) = self.brush_at else {
            return Vec::new();
        };
        if !self.brushing() || self.stroke.is_some() {
            return Vec::new();
        }
        let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
        let line = (self.scale_factor as f64 / zoom) as f32;
        let (radius, hardness) = (self.brush_radius(), self.brush_hardness());
        let center = [at[0] as f32, at[1] as f32];
        let mut drawn = outline(center, radius, hardness, line);
        if self.tool == Tool::Heal
            && let Some(offset) = self.heal_offset
        {
            let source = [at[0] + offset[0] as f64, at[1] + offset[1] as f64];
            drawn.extend(outline(
                [source[0] as f32, source[1] as f32],
                radius,
                hardness,
                line,
            ));
            drawn.extend(super::heal::source_cross(source, radius * 0.25, line));
        }
        drawn
    }

    /// The stroke overlay with the brush's outline: what the canvas shows.
    pub(super) fn overlay_with_brush(&self) -> Vec<Segment> {
        let mut overlay = self.overlay_base.clone();
        overlay.extend(self.brush_outline());
        overlay
    }

    /// Draws the overlay again with the brush's outline where the pointer
    /// now is. The scenes are left as they are.
    pub(super) fn show_brush_outline(&mut self) {
        let overlay = self.overlay_with_brush();
        self.canvas.edit(|canvas| {
            canvas.strokes = overlay;
            canvas.strokes_replaced += 1;
        });
    }

    /// Follows the pointer with the brush's outline: `position` is where
    /// the pointer is in the window. The outline goes when the pointer
    /// leaves the canvas. While something is dragged the place is kept and
    /// the overlay left alone, since a stroke being drawn is in it.
    pub(super) fn point_brush(&mut self, position: Point<Pixels>) {
        let over = self.brushing() && self.canvas_bounds.get().contains(&position);
        let at = over.then(|| self.to_document(position));
        if at == self.brush_at {
            return;
        }
        self.brush_at = at;
        if self.drag.is_none() && self.stroke.is_none() {
            self.show_brush_outline();
        }
    }

    /// Draws the brush's outline again after the view moved or zoomed under
    /// a pointer at `position`.
    pub(super) fn brush_view_changed(&mut self, position: Point<Pixels>) {
        if !self.brushing() {
            return;
        }
        let over = self.canvas_bounds.get().contains(&position);
        self.brush_at = over.then(|| self.to_document(position));
        if self.drag.is_none() && self.stroke.is_none() {
            self.show_brush_outline();
        }
    }

    /// Takes the brush's outline off the overlay as a stroke starts, so the
    /// stroke's own segments follow the selected row's mask alone.
    pub(super) fn hide_brush_outline(&mut self) {
        let overlay = self.overlay_base.clone();
        self.canvas.edit(|canvas| {
            canvas.strokes = overlay;
            canvas.strokes_replaced += 1;
        });
    }

    /// Applies a key to the brush in hand. Returns whether the key was the
    /// brush's.
    pub(super) fn press_brush_key(&mut self, keystroke: &Keystroke) -> bool {
        if !self.brushing() {
            return false;
        }
        let Some(key) = brush_key(keystroke) else {
            return false;
        };
        match key {
            BrushKey::Smaller => self.brush_size = stepped_size(self.brush_size, false),
            BrushKey::Larger => self.brush_size = stepped_size(self.brush_size, true),
            BrushKey::Softer => self.brush_feather = stepped_feather(self.brush_feather, true),
            BrushKey::Harder => self.brush_feather = stepped_feather(self.brush_feather, false),
        }
        if self.drag.is_none() && self.stroke.is_none() {
            self.show_brush_outline();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feather_is_the_share_of_the_radius_that_fades() {
        assert!((hardness(0.4) - 0.6).abs() < 1e-6);
        assert_eq!(hardness(0.0), 1.0);
        assert_eq!(hardness(1.0), 0.0);
        // Out of range, or not a number: a usable hardness all the same.
        assert_eq!(hardness(3.0), 0.0);
        assert_eq!(hardness(-1.0), 1.0);
        assert!((hardness(f32::NAN) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn keys_step_the_size_within_its_limits() {
        let larger = stepped_size(24.0, true);
        assert!((larger - 27.6).abs() < 1e-4);
        // One step each way comes back to the size.
        assert!((stepped_size(larger, false) - 24.0).abs() < 1e-4);
        assert_eq!(stepped_size(LARGEST, true), LARGEST);
        assert_eq!(stepped_size(SMALLEST, false), SMALLEST);
    }

    #[test]
    fn keys_step_the_feather_by_tenths() {
        assert!((stepped_feather(0.4, true) - 0.5).abs() < 1e-6);
        assert!((stepped_feather(0.4, false) - 0.3).abs() < 1e-6);
        // From between two tenths, to the tenth beside the nearest.
        assert!((stepped_feather(0.43, true) - 0.5).abs() < 1e-6);
        assert_eq!(stepped_feather(1.0, true), 1.0);
        assert_eq!(stepped_feather(0.0, false), 0.0);
    }

    #[test]
    fn the_sliders_give_back_the_value_at_their_position() {
        for size in [SMALLEST, 24.0, 120.0, LARGEST] {
            assert!((size_at(size_position(size)) - size).abs() < 1e-3);
        }
        for blur in [0.0, 4.0, 30.0, WIDEST_BLUR] {
            assert!((blur_at(blur_position(blur)) - blur).abs() < 1e-3);
        }
        assert_eq!(size_at(2.0), LARGEST);
        assert_eq!(blur_at(-1.0), 0.0);
    }

    #[test]
    fn a_ring_is_closed_and_lies_on_its_circle() {
        let drawn = ring([100.0, 50.0], 20.0, 0.5, 1.0);
        assert!(drawn.len() >= 12);
        for (index, segment) in drawn.iter().enumerate() {
            for point in [segment.from, segment.to] {
                let away = ((point[0] - 100.0).powi(2) + (point[1] - 50.0).powi(2)).sqrt();
                assert!((away - 20.0).abs() < 1e-3, "{point:?}");
            }
            // Each side starts where the one before it ended.
            let before = &drawn[(index + drawn.len() - 1) % drawn.len()];
            assert!((before.to[0] - segment.from[0]).abs() < 1e-3);
            assert!((before.to[1] - segment.from[1]).abs() < 1e-3);
            assert_eq!(segment.radius, 0.5);
        }
        // A larger circle has more sides, up to a limit.
        assert!(ring([0.0, 0.0], 200.0, 0.5, 1.0).len() > drawn.len());
        assert!(ring([0.0, 0.0], 1e6, 0.5, 1.0).len() <= 96);
        // Nothing to draw without a radius or a line.
        assert!(ring([0.0, 0.0], 0.0, 0.5, 1.0).is_empty());
        assert!(ring([0.0, 0.0], 20.0, 0.0, 1.0).is_empty());
        assert!(ring([0.0, 0.0], f32::NAN, 0.5, 1.0).is_empty());
    }

    #[test]
    fn a_feathered_brush_has_a_second_fainter_ring() {
        let hard = outline([0.0, 0.0], 30.0, 1.0, 0.5);
        let soft = outline([0.0, 0.0], 30.0, 0.6, 0.5);
        assert!(hard.iter().all(|segment| segment.value == 1.0));
        let inner: Vec<_> = soft.iter().filter(|segment| segment.value < 1.0).collect();
        assert!(!inner.is_empty());
        for segment in inner {
            let away = (segment.from[0].powi(2) + segment.from[1].powi(2)).sqrt();
            assert!((away - 18.0).abs() < 1e-3);
        }
        // A fully feathered brush fades from its centre: one ring.
        assert_eq!(outline([0.0, 0.0], 30.0, 0.0, 0.5).len(), hard.len());
    }

    #[test]
    fn the_bracket_keys_are_the_brush_keys() {
        let key = |text: &'static str| Keystroke::parse(text).unwrap();
        assert_eq!(brush_key(&key("[")), Some(BrushKey::Smaller));
        assert_eq!(brush_key(&key("]")), Some(BrushKey::Larger));
        assert_eq!(brush_key(&key("shift-[")), Some(BrushKey::Softer));
        assert_eq!(brush_key(&key("shift-]")), Some(BrushKey::Harder));
        assert_eq!(brush_key(&key("{")), Some(BrushKey::Softer));
        assert_eq!(brush_key(&key("}")), Some(BrushKey::Harder));
        assert_eq!(brush_key(&key("cmd-[")), None);
        assert_eq!(brush_key(&key("a")), None);
    }
}
