//! Gradients of a painted mask, drawn on the canvas: a linear gradient,
//! which covers the picture past a line and nothing before another, and a
//! radial gradient, which covers the inside of an ellipse.
//!
//! A gradient belongs to the painted mask of the selected layer or step,
//! beneath the mask's brush strokes. The Gradient tool draws one: for a
//! linear gradient, press where the mask starts and drag to where it is
//! full; for a radial one, press at the centre and drag out to set the
//! width and height. The canvas outlines the selected row's gradients
//! while the tool is in hand or the mask's overlay is on.

use super::{SliderId, Studio, Tool};
use crate::studio_model::{GradientShape, MaskGradient, Row, StrokeMode};
use gpui::{div, prelude::*, Context};
use seiza_compose::picture::{MaskPart, Segment, SegmentBlend};
use uuid::Uuid;

/// How many straight pieces an ellipse's outline is drawn with.
const OUTLINE_PIECES: usize = 64;

/// The shortest drag, in document pixels, that makes a gradient; a click
/// with no drag makes none.
const SHORTEST_DRAG: f64 = 4.0;

impl Studio {
    /// The layer or the step whose painted mask takes a gradient: the
    /// selected row's, when it can have a painted mask. A shared mask's
    /// touch-ups are strokes alone.
    pub(super) fn gradient_target(&self) -> Option<Uuid> {
        if !self.can_mask() || matches!(self.selected, Row::Mask(_)) {
            return None;
        }
        // An adjustment layer is limited by its layer's mask, so a
        // gradient for the layer's step goes on the layer.
        let target = self.mask_target()?;
        Some(self.document.layer_of_adjustment(target).unwrap_or(target))
    }

    /// The gradients of the selected row's painted mask.
    pub(super) fn selected_gradients(&self) -> Vec<MaskGradient> {
        self.gradient_target()
            .and_then(|id| self.document.mask_gradients(id))
            .map(<[MaskGradient]>::to_vec)
            .unwrap_or_default()
    }

    /// The gradient a drag from `from` to `to` draws, both in document
    /// pixels, with the tool's shape and mode. `None` for a drag too short
    /// to see.
    pub(super) fn drawn_gradient(&self, from: [f64; 2], to: [f64; 2]) -> Option<MaskGradient> {
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        if dx.hypot(dy) < SHORTEST_DRAG {
            return None;
        }
        let at = |point: [f64; 2]| [point[0] as f32, point[1] as f32];
        let mut gradient = if self.gradient_radial {
            // A drag along one axis makes a circle.
            let radii = [dx.abs().max(dy.abs() * 0.1), dy.abs().max(dx.abs() * 0.1)];
            MaskGradient::radial(at(from), [radii[0] as f32, radii[1] as f32])
        } else {
            MaskGradient::linear(at(from), at(to))
        };
        if self.gradient_removes {
            gradient.mode = StrokeMode::Subtract;
        }
        gradient.opacity = self.gradient_strength;
        Some(gradient)
    }

    /// Adds the gradient a drag from `from` to `to` draws to the selected
    /// row's painted mask. A gradient the document refuses is explained
    /// beside the tool's line.
    pub(super) fn add_drawn_gradient(&mut self, from: [f64; 2], to: [f64; 2]) {
        let Some(gradient) = self.drawn_gradient(from, to) else {
            return;
        };
        self.stroke_refused = match self.gradient_target() {
            Some(target) => self
                .document
                .add_mask_gradient(target, gradient)
                .err()
                .map(|error| format!("Not added: {error}.")),
            None => Some("Not added: the selected row takes no gradient.".to_string()),
        };
    }

    /// How far a linear gradient's guide lines reach either side of its
    /// points: the picture's diagonal, so a line crosses the whole picture.
    fn guide_reach(&self) -> f32 {
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        (width as f32).hypot(height as f32)
    }

    /// The outlines of the selected row's gradients, in document pixels,
    /// `line` wide, for the canvas to show.
    pub(super) fn gradient_outlines(&self, line: f32) -> Vec<Segment> {
        let reach = self.guide_reach();
        self.selected_gradients()
            .iter()
            .flat_map(|gradient| outline(gradient, reach, line))
            .collect()
    }

    /// The outline of a gradient being drawn from `from` to `to`, with the
    /// selected row's others.
    pub(super) fn gradient_outlines_with(
        &self,
        from: [f64; 2],
        to: [f64; 2],
        line: f32,
    ) -> Vec<Segment> {
        let mut outlines = self.gradient_outlines(line);
        if let Some(drawn) = self.drawn_gradient(from, to) {
            outlines.extend(outline(&drawn, self.guide_reach(), line));
        }
        outlines
    }

    /// Changes the gradient at `index` of the selected row's mask.
    fn change_gradient(&mut self, index: usize, change: impl FnOnce(&mut MaskGradient)) {
        let Some(target) = self.gradient_target() else {
            return;
        };
        let Some(mut gradient) = self.selected_gradients().get(index).copied() else {
            return;
        };
        change(&mut gradient);
        // The index was read from this mask, so the document has it.
        let _ = self.document.set_mask_gradient(target, index, gradient);
    }

    /// Sets the strength of the gradient at `index` from a slider's
    /// position.
    pub(super) fn set_gradient_strength(&mut self, index: usize, position: f32) {
        self.change_gradient(index, |gradient| gradient.opacity = strength_at(position));
    }

    /// Sets the feather of the radial gradient at `index` from a slider's
    /// position.
    pub(super) fn set_gradient_feather(&mut self, index: usize, position: f32) {
        self.change_gradient(index, |gradient| {
            if let GradientShape::Radial { feather, .. } = &mut gradient.shape {
                *feather = (position.clamp(0.0, 1.0) * 100.0).round() / 100.0;
            }
        });
    }

    /// The selected row's gradients, each with its controls, and how to
    /// draw one. `None` for a row that takes no gradient.
    pub(super) fn gradient_block(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let target = self.gradient_target()?;
        let gradients = self.selected_gradients();
        if gradients.is_empty() && self.tool != Tool::Gradient {
            return None;
        }
        let rows = gradients.iter().enumerate().map(|(index, gradient)| {
            let buttons = div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().text_xs().child(describe(gradient)))
                .child(Self::act(
                    "Invert",
                    ("gradient-invert", index),
                    false,
                    cx,
                    move |this| {
                        this.change_gradient(index, |gradient| *gradient = inverted(*gradient))
                    },
                ))
                .child(Self::act(
                    "Remove",
                    ("gradient-remove", index),
                    false,
                    cx,
                    move |this| {
                        // The index was read from this mask.
                        let _ = this.document.remove_mask_gradient(target, index);
                    },
                ));
            let feather = match gradient.shape {
                GradientShape::Radial { feather, .. } => Some(self.labelled_slider(
                    format!("Feather {:.0}%", feather * 100.0),
                    SliderId::GradientFeather(index),
                    feather,
                    cx,
                )),
                GradientShape::Linear { .. } => None,
            };
            let strength = self.labelled_slider(
                format!("Strength {:.0}%", strength_of(gradient) * 100.0),
                SliderId::GradientStrength(index),
                strength_of(gradient),
                cx,
            );
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(buttons)
                .child(strength)
                .children(feather)
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::heading("Gradients"))
                .when(gradients.is_empty(), |block| {
                    block.child(Self::note("None drawn."))
                })
                .children(rows)
                .child(Self::act(
                    "Draw a gradient",
                    "gradient-draw",
                    self.tool == Tool::Gradient,
                    cx,
                    |this| this.pick_tool(Tool::Gradient),
                ))
                .children(Self::help(
                    "A gradient limits where this row applies, as a painted stroke does, and is drawn beneath the strokes: paint or erase over a gradient to refine it. A linear gradient applies the row in full past its end line and not at all before its start line. A radial gradient applies it inside an ellipse; Feather is how much of the ellipse the fall to its edge takes. Strength is how strongly a gradient applies where it is full: at 40%, a gradient that adds raises the mask to 40% there, and one that subtracts lowers it to 60%. Invert exchanges where a gradient applies and where it does not.",
                )),
        )
    }
}

/// The gradient that covers what `gradient` does not.
fn inverted(gradient: MaskGradient) -> MaskGradient {
    MaskGradient {
        shape: match gradient.shape {
            GradientShape::Linear { start, end } => GradientShape::Linear {
                start: end,
                end: start,
            },
            GradientShape::Radial {
                center,
                radii,
                rotation,
                feather,
                inverted,
            } => GradientShape::Radial {
                center,
                radii,
                rotation,
                feather,
                inverted: !inverted,
            },
        },
        ..gradient
    }
}

/// A gradient in a few words, for its row in the inspector.
fn describe(gradient: &MaskGradient) -> String {
    let shape = match gradient.shape {
        GradientShape::Linear { start, end } => format!(
            "Linear, {:.0} px long",
            (end[0] - start[0]).hypot(end[1] - start[1])
        ),
        GradientShape::Radial {
            radii, inverted, ..
        } => format!(
            "Radial, {:.0} × {:.0} px, {}",
            radii[0] * 2.0,
            radii[1] * 2.0,
            if inverted { "outside" } else { "inside" }
        ),
    };
    match gradient.mode {
        StrokeMode::Add => format!("{shape}, adds"),
        StrokeMode::Subtract => format!("{shape}, subtracts"),
    }
}

/// A gradient's strength as its slider shows it: 1 for a strength that is
/// not a number, as the mask draws it.
fn strength_of(gradient: &MaskGradient) -> f32 {
    if gradient.opacity.is_finite() {
        gradient.opacity.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The strength a slider's position gives, in whole percent, down to 1%:
/// at none, a gradient would change nothing.
pub(super) fn strength_at(position: f32) -> f32 {
    ((position.clamp(0.0, 1.0) * 100.0).round() / 100.0).max(0.01)
}

/// A gradient's guides in document pixels, as thin segments: a linear
/// gradient's start line, end line and the line between its points; a
/// radial gradient's ellipse and the inner edge where its fall begins.
pub(super) fn outline(gradient: &MaskGradient, reach: f32, line: f32) -> Vec<Segment> {
    let piece = |from: [f32; 2], to: [f32; 2], value: f32| Segment {
        from,
        to,
        radius: line,
        hardness: 1.0,
        value,
        blend: SegmentBlend::Raise,
    };
    match gradient.part() {
        MaskPart::Linear(linear) => {
            let [start, end] = linear.lines(reach);
            vec![
                // The start line is fainter than the end line, where the
                // mask is full.
                piece(start[0], start[1], 0.5),
                piece(end[0], end[1], 1.0),
                piece(linear.start, linear.end, 0.5),
            ]
        }
        MaskPart::Radial(radial) => {
            let ring = |share: f32, value: f32| -> Vec<Segment> {
                let at = |piece: usize| {
                    radial.edge_point(
                        piece as f32 / OUTLINE_PIECES as f32 * std::f32::consts::TAU,
                        share,
                    )
                };
                (0..OUTLINE_PIECES)
                    .map(|index| piece(at(index), at(index + 1), value))
                    .collect()
            };
            let mut rings = ring(1.0, 1.0);
            let inner = 1.0 - radial.feather.clamp(0.0, 1.0);
            if inner > 0.0 && inner < 1.0 {
                rings.extend(ring(inner, 0.5));
            }
            rings
        }
        MaskPart::Stroke(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gradient_s_outline_follows_its_shape() {
        let linear = MaskGradient::linear([10.0, 20.0], [110.0, 20.0]);
        let lines = outline(&linear, 50.0, 1.5);
        assert_eq!(lines.len(), 3);
        // The start line and the end line stand at right angles to the
        // gradient, through its points.
        assert_eq!((lines[0].from[0], lines[0].to[0]), (10.0, 10.0));
        assert_eq!((lines[1].from[0], lines[1].to[0]), (110.0, 110.0));
        assert!((lines[1].from[1] - lines[1].to[1]).abs() > 99.0);
        assert_eq!((lines[2].from, lines[2].to), ([10.0, 20.0], [110.0, 20.0]));

        let radial = MaskGradient::radial([50.0, 50.0], [30.0, 20.0]);
        let rings = outline(&radial, 50.0, 1.5);
        // The ellipse, and the inner edge at half of each radius.
        assert_eq!(rings.len(), OUTLINE_PIECES * 2);
        assert!((rings[0].from[0] - 80.0).abs() < 1e-3 && (rings[0].from[1] - 50.0).abs() < 1e-3);
        assert!((rings[OUTLINE_PIECES].from[0] - 65.0).abs() < 1e-3);
    }

    #[test]
    fn inverting_a_gradient_exchanges_where_it_applies() {
        let linear = MaskGradient::linear([0.0, 0.0], [10.0, 0.0]);
        assert_eq!(
            inverted(linear).shape,
            GradientShape::Linear {
                start: [10.0, 0.0],
                end: [0.0, 0.0]
            }
        );
        let radial = MaskGradient::radial([5.0, 5.0], [4.0, 2.0]);
        let outside = inverted(radial);
        assert!(matches!(
            outside.shape,
            GradientShape::Radial { inverted: true, .. }
        ));
        assert_eq!(inverted(outside), radial);
        assert_eq!(describe(&radial), "Radial, 8 × 4 px, inside, adds");
        assert_eq!(describe(&linear), "Linear, 10 px long, adds");
    }

    #[test]
    fn a_strength_is_whole_percent_and_never_none() {
        assert_eq!(strength_at(0.0), 0.01);
        assert_eq!(strength_at(0.404), 0.4);
        assert_eq!(strength_at(2.0), 1.0);
        let mut gradient = MaskGradient::linear([0.0, 0.0], [10.0, 0.0]);
        assert_eq!(strength_of(&gradient), 1.0);
        gradient.opacity = 0.4;
        assert_eq!(strength_of(&gradient), 0.4);
        gradient.opacity = f32::NAN;
        assert_eq!(strength_of(&gradient), 1.0);
    }
}
