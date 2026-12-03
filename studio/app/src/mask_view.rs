//! The masks of single layers: their rows in the Masks list, the inspector
//! for one, and painting a mask stroke without a pointer.
//!
//! The tree's Masks section lists the masks layers share and, after them,
//! every layer or group that a mask limits: one with a mask of its own,
//! and one clipped to the layer beneath it. Selecting such a row
//! ([`Row::LayerMask`]) draws the mask in gray as the compositor applies
//! it to the layer, the layer's own mask times the mask it is clipped by,
//! and edits made with the row selected are edits of the layer: the mask
//! brush paints the layer's own mask.

use super::Studio;
#[cfg(target_os = "macos")]
use crate::studio_model::{layer_masks, StrokeMode};
use crate::studio_model::{Document, LayerMask, Row, Stroke};
use gpui::{div, prelude::*, AnyElement, Context};
#[cfg(target_os = "macos")]
use serde_json::{json, Value};
use uuid::Uuid;

/// A layer's mask for the line above the canvas: whose mask it is, then
/// what it is.
pub(super) fn context_words(document: &Document, layer: Uuid) -> (String, String) {
    match LayerMask::of(document, layer) {
        Some(mask) => (mask.title(), "mask of one layer".to_string()),
        None => (
            "No mask".to_string(),
            "this layer applies everywhere".to_string(),
        ),
    }
}

/// The smallest radius of a stroke the control socket asks for, in
/// document pixels.
const LEAST_RADIUS: f32 = 0.5;

/// The radius of a stroke the control socket asks for, in document
/// pixels: `asked` when it is a positive number, at least
/// [`LEAST_RADIUS`], and 20 when none is given or it is not a number.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn stroke_radius(asked: Option<f64>) -> f32 {
    match asked.map(|radius| radius as f32) {
        Some(radius) if radius.is_finite() => radius.max(LEAST_RADIUS),
        _ => 20.0,
    }
}

/// A stroke the control socket asks for, as the mask brush would make it:
/// `points` in document pixels, `radius`, `hardness`, `opacity` and
/// `erase`. `None` when there are no points.
///
/// The brush's own radius is always positive. A radius that is not a
/// positive number, which only the control socket can send, becomes
/// [`LEAST_RADIUS`] or the brush's usual 20 pixels.
#[cfg(target_os = "macos")]
pub(super) fn stroke_from(params: &Value, hardness: f32) -> Option<Stroke> {
    let points: Vec<[f32; 2]> = serde_json::from_value(params["points"].clone()).ok()?;
    if points.is_empty() {
        return None;
    }
    Some(Stroke {
        points,
        radius: stroke_radius(params["radius"].as_f64()),
        hardness: params["hardness"]
            .as_f64()
            .map_or(hardness, |hardness| (hardness as f32).clamp(0.0, 1.0)),
        mode: if params["erase"].as_bool().unwrap_or(false) {
            StrokeMode::Subtract
        } else {
            StrokeMode::Add
        },
        // The brush paints at an opacity; with none given, in full.
        opacity: Some(
            params["opacity"]
                .as_f64()
                .map_or(1.0, |opacity| (opacity as f32).clamp(0.01, 1.0)),
        ),
    })
}

impl Studio {
    /// Paints one stroke of the mask brush on the selected row's mask: a
    /// layer's (with the layer or its mask selected), a step's, or a
    /// shared mask's touch-ups. A row's first stroke makes its mask with
    /// the blur chosen before there was a mask to hold it. Returns why the
    /// document refused the stroke, when it did.
    pub(super) fn paint_mask_stroke(&mut self, stroke: Stroke) -> Result<(), String> {
        let new_mask = self.mask_blur().is_none();
        let painted = match &self.selected {
            // With a layer's mask in view, the brush paints that layer's
            // own mask, as it does with the layer selected.
            Row::Layer(id) | Row::LayerMask(id) => self.document.paint_layer_mask(*id, stroke),
            Row::LayerStep { step, .. } | Row::Finish(step) => {
                self.document.paint_step_mask(*step, stroke)
            }
            Row::InputStep { step, .. } if self.input_step_masks(*step) => {
                self.document.paint_step_mask(*step, stroke)
            }
            Row::Mask(mask) => {
                self.document.touch_up_mask(*mask, stroke);
                Ok(())
            }
            _ => return Err("the selected row has no mask to paint".to_string()),
        };
        if painted.is_ok()
            && new_mask
            && self.pending_mask_blur > 0.0
            && !matches!(self.selected, Row::Mask(_))
            && let Some(target) = self.mask_target()
        {
            self.document.set_mask_blur(target, self.pending_mask_blur);
        }
        painted.map_err(|error| error.to_string())
    }

    /// The control socket's `paint`: one stroke of the mask brush on the
    /// selected row.
    #[cfg(target_os = "macos")]
    pub(super) fn control_paint(&mut self, params: &Value) -> Result<Value, String> {
        let Some(stroke) = stroke_from(params, self.brush_hardness()) else {
            return Err("`points` (a list of [x, y]) is needed".to_string());
        };
        if !self.can_mask() {
            return Err("the selected row has no mask to paint".to_string());
        }
        self.paint_mask_stroke(stroke)?;
        self.refresh_canvas();
        Ok(json!({
            "selected": self.selected,
            "strokes": self
                .mask_target()
                .map(|target| self.document.stroke_count(target)),
        }))
    }

    /// The masks of single layers as the control socket's `state` lists
    /// them: the row to select, the row's name, and what the mask is made
    /// of.
    #[cfg(target_os = "macos")]
    pub(super) fn control_layer_masks(&self) -> Vec<Value> {
        layer_masks(&self.document)
            .into_iter()
            .map(|mask| {
                json!({
                    "row": Row::LayerMask(mask.layer),
                    "layer": mask.layer.to_string(),
                    "name": mask.title(),
                    "made_of": mask.made_of(),
                    "clipped_to": mask.clip.as_ref().map(|clip| clip.base.to_string()),
                })
            })
            .collect()
    }

    /// The inspector for a layer's mask: whose it is, what it is made of,
    /// and the way to the layers that hold its parts.
    pub(super) fn inspect_layer_mask(&self, id: Uuid, cx: &mut Context<Self>) -> AnyElement {
        let Some(mask) = LayerMask::of(&self.document, id) else {
            return div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::note(
                    "No mask limits this layer any more: it applies everywhere.",
                ))
                .child(Self::act(
                    "Select the layer",
                    "layer-mask-layer",
                    false,
                    cx,
                    move |this| this.selected = Row::Layer(id),
                ))
                .into_any_element();
        };
        let layer_name = mask.layer_name.clone();
        let own = mask.own.words();
        let ranged = mask.own.range;
        let clip = mask.clip.clone();
        // The mask computed from inputs that the layer is behind, with
        // whether the layer takes its inverse and how many layers use it.
        let shared = self
            .document
            .layers()
            .iter()
            .find(|layer| layer.id == id)
            .and_then(|layer| match &layer.mask {
                Some(crate::studio_model::MaskRecord::Shared { mask, inverted }) => {
                    self.document.mask(*mask).map(|_| (*mask, *inverted))
                }
                _ => None,
            });
        let shared = shared.map(|(mask, inverted)| {
            let users = self.document.layers_using_mask(mask).count();
            (mask, inverted, users)
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(format!("Mask: {}", mask.title()))
            .children(Self::help(
                "What limits where this layer applies, drawn as the picture uses it: white where the layer applies in full, black where it does not apply. The mask brush paints the layer's own mask.",
            ))
            .child(Self::heading("View"))
            .child(
                Self::segmented()
                    .child(Self::act(
                        "Mask",
                        "layer-mask-view-mask",
                        !self.mask_shows_picture,
                        cx,
                        |this| this.mask_shows_picture = false,
                    ))
                    .child(Self::act(
                        "Picture",
                        "layer-mask-view-picture",
                        self.mask_shows_picture,
                        cx,
                        |this| this.mask_shows_picture = true,
                    )),
            )
            .children(Self::help(
                "Picture shows the final picture in place of the mask while you paint, with one pane. The With final view shows both side by side.",
            ))
            .child(Self::heading(format!("{layer_name}'s own mask")))
            .child(div().text_xs().child(if own.is_empty() {
                format!("None. Paint one with the mask brush, or select {layer_name} to give it a shared mask or a range of brightness.")
            } else {
                format!("{}.", capitalized(&own.join(", ")))
            }))
            .when(ranged, |pane| {
                pane.child(Self::note(
                    "The range of brightness follows the picture beneath the layer, so the mask view does not show it.",
                ))
            })
            .when_some(shared, |pane, (mask, inverted, users)| {
                let name = self
                    .document
                    .mask(mask)
                    .map(|mask| mask.name.clone())
                    .unwrap_or_default();
                let set = move |this: &mut Self, inverted: bool| {
                    this.document
                        .set_layer_shared_mask(id, Some((mask, inverted)));
                };
                pane.child(Self::heading("How this layer uses the mask"))
                    .child(div().text_xs().child(if inverted {
                        format!("This layer's mask = 1 - ({name}). The layer shows where {name} is black.")
                    } else {
                        format!("This layer's mask = {name}. The layer shows where {name} is white.")
                    }))
                    .child(Self::field(
                        "Shows where",
                        Self::segmented()
                            .child(Self::act(
                                "Strong",
                                "layer-mask-strong",
                                !inverted,
                                cx,
                                move |this| set(this, false),
                            ))
                            .child(Self::act(
                                "Weak",
                                "layer-mask-weak",
                                inverted,
                                cx,
                                move |this| set(this, true),
                            )),
                    ))
                    .children(Self::help(
                        "Strong uses the mask as it is. Weak uses its inverse, 1 - the mask, after the mask's Reach, Smoothing and touch-ups. The inverse is this layer's setting and is not written in the pixel math, so two layers that use one mask, one Strong and one Weak, always cover the picture between them.",
                    ))
                    .child(Self::heading(format!("{name} · pixel math")))
                    .child(self.mask_math_field(mask, cx))
                    .when(users > 1, |pane| {
                        pane.child(Self::note(format!(
                            "{users} layers use {name}. If you edit the expression, the mask changes for all of them."
                        )))
                    })
                    .child(Self::act(
                        format!("Edit {name}"),
                        "layer-mask-shared",
                        false,
                        cx,
                        move |this| this.selected = Row::Mask(mask),
                    ))
                    .children(Self::help(
                        "Edit selects the mask itself, where you can also set its Reach and Smoothing and touch it up by hand.",
                    ))
            })
            .child(Self::act(
                format!("Select {layer_name}"),
                "layer-mask-layer",
                false,
                cx,
                move |this| this.selected = Row::Layer(id),
            ))
            .children(Self::help(
                "The layer's inspector has the rest of its mask's controls: a shared mask, a range of brightness, and removing the mask.",
            ))
            .when_some(clip, |pane, clip| {
                let base = clip.base;
                let words = if clip.hidden {
                    format!(
                        "{} is hidden, so {layer_name} does not show at all.",
                        clip.base_name
                    )
                } else if clip.parts.is_empty() && own.is_empty() {
                    format!(
                        "{} has no mask, so the clip lets {layer_name} apply everywhere.",
                        clip.base_name
                    )
                } else if clip.parts.is_empty() {
                    format!(
                        "{} has no mask, so the clip limits {layer_name} no further: its own mask alone limits it.",
                        clip.base_name
                    )
                } else {
                    format!(
                        "{layer_name} applies only inside {}'s mask: {}.",
                        clip.base_name,
                        clip.parts.words().join(", ")
                    )
                };
                pane.child(Self::heading(format!("Clipped to {}", clip.base_name)))
                    .child(div().text_xs().child(words))
                    .child(
                        Self::segmented()
                            .child(Self::act(
                                format!("Select {}", clip.base_name),
                                "layer-mask-base",
                                false,
                                cx,
                                move |this| this.selected = Row::Layer(base),
                            ))
                            .child(Self::act(
                                "Stop clipping",
                                "layer-mask-unclip",
                                false,
                                cx,
                                move |this| {
                                    if let Some(layer) = this.document.layer_mut(id) {
                                        layer.clipped = false;
                                    }
                                    // Without a mask of its own, the layer
                                    // has no mask row left.
                                    if LayerMask::of(&this.document, id).is_none() {
                                        this.selected = Row::Layer(id);
                                    }
                                },
                            )),
                    )
                    .children(Self::help(
                        "To change the mask that limits a clipped layer, select the layer it is clipped to and paint that layer's mask.",
                    ))
            })
            .into_any_element()
    }
}

/// `text` with its first letter a capital.
fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stroke_s_radius_is_a_positive_number() {
        assert_eq!(stroke_radius(Some(35.0)), 35.0);
        assert_eq!(stroke_radius(None), 20.0);
        // The control socket can send what the brush never has.
        assert_eq!(stroke_radius(Some(0.0)), LEAST_RADIUS);
        assert_eq!(stroke_radius(Some(-12.0)), LEAST_RADIUS);
        assert_eq!(stroke_radius(Some(f64::NAN)), 20.0);
        assert_eq!(stroke_radius(Some(f64::INFINITY)), 20.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_stroke_asked_for_is_the_mask_brush_s() {
        let stroke = stroke_from(
            &json!({ "points": [[10, 20], [30, 20]], "radius": 8, "opacity": 0.4 }),
            0.6,
        )
        .unwrap();
        assert_eq!(stroke.points, [[10.0, 20.0], [30.0, 20.0]]);
        assert_eq!(stroke.radius, 8.0);
        assert_eq!(stroke.hardness, 0.6);
        assert_eq!(stroke.mode, StrokeMode::Add);
        assert_eq!(stroke.opacity, Some(0.4));
        // An eraser, with a hardness of its own; no opacity paints in full.
        let erase = stroke_from(
            &json!({ "points": [[1, 2]], "erase": true, "hardness": 1.0 }),
            0.6,
        )
        .unwrap();
        assert_eq!(erase.mode, StrokeMode::Subtract);
        assert_eq!(erase.hardness, 1.0);
        assert_eq!(erase.opacity, Some(1.0));
        assert_eq!(erase.radius, 20.0);
        // No points is no stroke.
        assert!(stroke_from(&json!({ "points": [] }), 0.6).is_none());
        assert!(stroke_from(&json!({}), 0.6).is_none());
    }

    #[test]
    fn a_layer_s_mask_is_named_in_the_context_strip() {
        let mut document = super::super::panes::flow_document(&[
            "red".to_string(),
            "green".to_string(),
            "blue".to_string(),
        ]);
        let ids: Vec<Uuid> = document.layers().iter().map(|layer| layer.id).collect();
        assert_eq!(context_words(&document, ids[0]).0, "No mask");
        document.layer_mut(ids[1]).unwrap().clipped = true;
        let (name, what) = context_words(&document, ids[1]);
        assert!(name.contains("clipped to"), "{name}");
        assert_eq!(what, "mask of one layer");
        assert_eq!(capitalized("2 strokes painted"), "2 strokes painted");
        assert_eq!(capitalized("the shared mask Ha"), "The shared mask Ha");
    }

    #[test]
    fn a_layer_s_mask_is_drawn_as_white_behind_everything_that_limits_the_layer() {
        use super::super::panes::{flow_document, scene};
        use crate::canvas::Mark;
        use crate::store_tiles::Bands;
        use crate::studio_model::{MaskRecord, Place};
        use seiza_compose::picture::SegmentBlend;
        let inputs = ["red".to_string(), "green".to_string(), "blue".to_string()];
        let mut document = flow_document(&inputs);
        // The layers that show pixels, bottom first.
        let ids: Vec<Uuid> = document
            .layers()
            .iter()
            .filter(|layer| layer.source.shows_pixels())
            .map(|layer| layer.id)
            .collect();
        let mut bands = Bands::default();
        bands.names = inputs.to_vec();
        bands.tile_band = vec![0, 1, 2];
        bands.steps = vec![Vec::new(); 3];
        let draw = |document: &Document, layer: Uuid| {
            scene(
                document,
                &bands,
                &Place::LayerMask(layer).view(),
                0,
                None,
                &mut Default::default(),
                &[],
            )
            .0
        };
        let stroke = |x: f32, opacity: f32| Stroke {
            points: vec![[x, 10.0], [x + 30.0, 10.0], [x + 60.0, 20.0]],
            radius: 6.0,
            hardness: 0.5,
            mode: crate::studio_model::StrokeMode::Add,
            opacity: Some(opacity),
        };
        // A layer that nothing limits is white everywhere: one solid entry
        // with no mask.
        let open = draw(&document, ids[0]);
        assert_eq!(open.layers.len(), 1);
        assert_eq!(open.layers[0].mark, Mark::Solid);
        assert!(open.layers[0].mask.is_none() && open.layers[0].clip.is_none());
        assert!(open.omitted.is_empty(), "{:?}", open.omitted);

        // The bottom layer painted at 40%, and the layer above clipped to
        // it with a stroke of its own: the solid entry is behind both.
        document
            .paint_layer_mask(ids[0], stroke(10.0, 0.4))
            .unwrap();
        document.layer_mut(ids[1]).unwrap().clipped = true;
        document
            .paint_layer_mask(ids[1], stroke(40.0, 1.0))
            .unwrap();
        let clipped = draw(&document, ids[1]);
        assert_eq!(clipped.layers.len(), 1);
        let entry = clipped.layers[0];
        assert_eq!((entry.mark, entry.opacity), (Mark::Solid, 1.0));
        let (own, base) = (entry.mask.unwrap(), entry.clip.unwrap());
        assert_ne!(own, base);
        // Its own strokes in full, the base's at 40%, each raising the mask
        // once along the stroke.
        assert_eq!(clipped.masks[own].len(), 2);
        assert!(clipped.masks[own]
            .iter()
            .all(|segment| segment.value() == 1.0 && segment.blend() == SegmentBlend::Raise));
        assert!(clipped.masks[base]
            .iter()
            .all(|segment| segment.value() == 0.4 && segment.blend() == SegmentBlend::Raise));
        // The base's own mask view has its strokes and no clip.
        let base_view = draw(&document, ids[0]);
        assert!(base_view.layers[0].mask.is_some() && base_view.layers[0].clip.is_none());

        // Clipped to a hidden layer, the layer does not show: the view is
        // black.
        document.layer_mut(ids[0]).unwrap().visible = false;
        assert_eq!(draw(&document, ids[1]).layers[0].opacity, 0.0);
        document.layer_mut(ids[0]).unwrap().visible = true;

        // A range of brightness follows the picture beneath, which the
        // view does not draw: it is left out, and the pane says so.
        document.layer_mut(ids[2]).unwrap().mask = Some(MaskRecord::Range {
            low: 0.2,
            high: 0.8,
            feather: 0.1,
        });
        let ranged = draw(&document, ids[2]);
        assert!(ranged.layers[0].range.is_none());
        assert!(
            ranged
                .omitted
                .iter()
                .any(|words| words.contains("brightness range")),
            "{:?}",
            ranged.omitted
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_stroke_painted_through_the_command_changes_the_layer_s_mask() {
        use crate::studio_model::MaskRecord;
        let mut document = super::super::panes::flow_document(&[
            "red".to_string(),
            "green".to_string(),
            "blue".to_string(),
        ]);
        let id = document.layers()[0].id;
        let paint = |document: &mut Document, params: Value| {
            document.paint_layer_mask(id, stroke_from(&params, 0.6).unwrap())
        };
        paint(
            &mut document,
            json!({ "points": [[10, 10], [40, 10]], "radius": 6, "opacity": 0.4 }),
        )
        .unwrap();
        paint(
            &mut document,
            json!({ "points": [[20, 0], [20, 30]], "radius": 6, "erase": true, "opacity": 0.5 }),
        )
        .unwrap();
        let Some(MaskRecord::Painted(mask)) = &document.layers()[0].mask else {
            panic!("a painted mask");
        };
        assert_eq!(mask.strokes.len(), 2);
        assert_eq!(mask.strokes[0].opacity, Some(0.4));
        assert_eq!(
            (mask.strokes[1].mode, mask.strokes[1].opacity),
            (StrokeMode::Subtract, Some(0.5))
        );
        // The layer now has a row in the Masks list.
        assert_eq!(layer_masks(&document).len(), 1);
        assert_eq!(layer_masks(&document)[0].made_of(), ["2 strokes painted"]);
    }
}
