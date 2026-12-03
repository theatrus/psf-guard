//! The eyedropper: a setting that is a brightness of the picture can be
//! set by clicking the picture.
//!
//! A setting with an eyedropper button is measured in the brightness its
//! step receives: a generalized hyperbolic stretch's symmetry point, the
//! two brightnesses it protects and, in an HDR picture, the brightness
//! where it leaves for the headroom, the ends of a mask by brightness,
//! where a Multiscale HDR or HDR to SDR step starts, and a
//! new point of a Tone curve, which a pick adds at that brightness. The
//! button arms the pick; the next click on the canvas reads the picture
//! there and sets the setting, and Escape gives the pick up. While a pick
//! is armed the pointer over the canvas is a crosshair and the loupe is
//! on.
//!
//! What is read is the picture the step works on, not what a pane shows:
//! the input before its Stretch step with no view stretch, the layers
//! beneath an adjustment, or a layer on its own for the layer's own mask.
//! It is rendered on the CPU as an export renders it, a few pixels around
//! the click, and their mean is the brightness.

use super::panes::{stretch_settings, QUIET, SELECTED, TEXT};
use super::top_bar::{icon, tip};
use super::{icons, SliderId, Studio};
use crate::studio_model::{MaskRecord, Place, Row, StepKind};
use gpui::{div, prelude::*, px, rgb, Context, Role};
use seiza_compose::ReferenceRegion;

/// The side of the square of pixels a pick reads: their mean is taken, so
/// one hot pixel or one grain of noise does not set the value.
const SIDE: usize = 5;

/// The settings of a generalized hyperbolic stretch that are a brightness
/// of what the stretch receives.
const GHS_BRIGHTNESSES: [&str; 4] = [
    "symmetry_point",
    "protect_shadows",
    "protect_highlights",
    super::panes::GHS_HEADROOM_START,
];

/// The brightness of rendered pixels: the mean of a gray picture's
/// samples, or of each pixel's luminance in the working space. `None` for
/// no finite sample.
pub(super) fn brightness(samples: &[f32], channels: usize) -> Option<f32> {
    let values: Vec<f32> = match channels {
        3 => samples
            .as_chunks::<3>()
            .0
            .iter()
            .map(|pixel| crate::canvas::WORKING_SPACE.luma(*pixel))
            .collect(),
        _ => samples.to_vec(),
    };
    let finite: Vec<f32> = values
        .into_iter()
        .filter(|value| value.is_finite())
        .collect();
    (!finite.is_empty()).then(|| finite.iter().sum::<f32>() / finite.len() as f32)
}

/// The square of [`SIDE`] pixels about `at`, kept inside a picture of
/// `size`.
pub(super) fn region_about(at: [f64; 2], size: (u32, u32)) -> Option<ReferenceRegion> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    if width == 0 || height == 0 || at.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let side = SIDE.min(width).min(height);
    let corner = |center: f64, length: usize| {
        ((center.round() as i64 - (side / 2) as i64).max(0) as usize).min(length - side)
    };
    Some(ReferenceRegion {
        x: corner(at[0], width),
        y: corner(at[1], height),
        width: side,
        height: side,
    })
}

impl Studio {
    /// The name of the setting `slider` changes, when a click on the
    /// picture can set it: its label, as the inspector shows it.
    pub(super) fn pickable(&self, slider: SliderId) -> Option<&'static str> {
        match slider {
            SliderId::StretchParam(index) => {
                let (_, step) = self.document.step(self.selected_step()?)?;
                let StepKind::Operation { settings, .. } = &step.kind else {
                    return None;
                };
                let kind = settings["model"]["type"].as_str()?;
                let (key, label, _, _) = stretch_settings(kind).get(index)?;
                // An HDR setting is set only while the picture is HDR.
                let shown = !super::panes::is_hdr_setting(key) || self.document.headroom.is_some();
                (kind == "ghs" && GHS_BRIGHTNESSES.contains(key) && shown).then_some(*label)
            }
            SliderId::CurvePoint => {
                let (_, step) = self.document.step(self.selected_step()?)?;
                (step.kind.name() == crate::tone_curve_step::OPERATION).then_some("A curve point")
            }
            SliderId::FinishParam(index) => {
                let (_, step) = self.document.step(self.selected_step()?)?;
                (crate::multiscale_step::starts_at_index(step.kind.name()) == Some(index))
                    .then_some("Starts at")
            }
            SliderId::RangeLow => Some("From"),
            SliderId::RangeHigh => Some("To"),
            _ => None,
        }
    }

    /// The picture a pick for `slider` reads, and whether it is read with
    /// no view stretch: what the selected step receives.
    fn picked_place(&self, slider: SliderId) -> Option<Place> {
        match slider {
            // A stretch, a tone curve or a multiscale step receives the row
            // before it.
            SliderId::StretchParam(_) | SliderId::CurvePoint | SliderId::FinishParam(_) => {
                let place = self.selected.place(false);
                let before = place.before(&self.document);
                // A place with nothing before it is the stretch's own.
                (before != place).then_some(before)
            }
            SliderId::RangeLow | SliderId::RangeHigh => match &self.selected {
                // A layer that shows an input reads its own brightness.
                Row::Layer(id) if self.selected_step().is_none() => Some(Place::Layer {
                    layer: *id,
                    alone: true,
                }),
                // An adjustment or a step reads the picture it changes.
                _ => {
                    let place = self.selected.place(false);
                    let before = place.before(&self.document);
                    (before != place).then_some(before)
                }
            },
            _ => None,
        }
    }

    /// Arms the eyedropper of `slider`, or with `None` ends the pick. While
    /// a pick is armed the loupe is on, so the pointer over the picture
    /// shows the pixels about to be read and a person sees the eyedropper
    /// is in hand; ending the pick puts the loupe back as it was.
    pub(super) fn arm_pick(&mut self, slider: Option<SliderId>) {
        match (self.picking.is_some(), slider.is_some()) {
            (false, true) => {
                self.loupe_before_pick = Some(self.loupe_on);
                self.set_loupe(true);
            }
            (true, false) => {
                if let Some(before) = self.loupe_before_pick.take() {
                    self.set_loupe(before);
                }
            }
            _ => {}
        }
        self.picking = slider;
    }

    /// The eyedropper button of `slider`, for the end of its row: lit while
    /// its pick is armed. `None` for a setting a click cannot set.
    pub(super) fn pick_button(
        &self,
        slider: SliderId,
        key: usize,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let label = self.pickable(slider)?;
        let armed = self.picking == Some(slider);
        Some(
            div()
                .id(("pick", key))
                .flex_none()
                .w(px(22.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(format!("Pick {label} from the picture"))
                .when(armed, |button| button.bg(rgb(SELECTED)))
                .child(icon(icons::EYEDROPPER, if armed { TEXT } else { QUIET }).size(px(14.0)))
                .tooltip(tip(
                    "Pick from the picture",
                    if slider == SliderId::CurvePoint {
                        "Click this button, then click a point of the picture. Studio adds a curve point at the brightness of that point, as this step receives it. Press Escape to cancel.".to_string()
                    } else {
                        format!(
                            "Click this button, then click a point of the picture. Studio sets {label} to the brightness of that point, as this step receives it. Press Escape to cancel."
                        )
                    },
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.arm_pick((!armed).then_some(slider));
                    cx.stop_propagation();
                    cx.notify();
                })),
        )
    }

    /// The eyedropper of `slider` at the end of its slider row, in the
    /// place every row keeps for one, so the values of rows with and
    /// without an eyedropper line up.
    pub(super) fn pick_in_row(
        &self,
        slider: SliderId,
        key: usize,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        Some(
            div()
                .absolute()
                .right_0()
                .top_0()
                .child(self.pick_button(slider, key, cx)?),
        )
    }

    /// What the line above the canvas says while a pick is armed.
    pub(super) fn picking_words(&self) -> Option<String> {
        let label = self.pickable(self.picking?)?;
        Some(if self.picking == Some(SliderId::CurvePoint) {
            "Click the picture to add a curve point at the brightness there. Press Escape to cancel.".to_string()
        } else {
            format!(
                "Click the picture to set {label} from the brightness there. Press Escape to cancel."
            )
        })
    }

    /// Sets the armed setting from the picture at the document pixel `at`,
    /// and ends the pick. Returns the brightness read, or why none was.
    pub(super) fn pick_at(&mut self, at: [f64; 2]) -> Result<f32, String> {
        let slider = self.picking.ok_or("no pick is armed")?;
        self.arm_pick(None);
        let label = self.pickable(slider).ok_or("the setting is gone")?;
        let place = self
            .picked_place(slider)
            .ok_or("this step has no picture before it to read")?;
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        let region = region_about(at, size).ok_or("the click is not on the picture")?;
        // Read with no view stretch: a stretch receives the samples as
        // they are, not as a pane shows them.
        let (samples, channels) = self
            .rendered_place(&place, region, &[])
            .ok_or("the picture could not be read there")?;
        let value = brightness(&samples, channels).ok_or("the picture has no value there")?;
        // A curve point is added at the brightness, not set on a slider.
        if slider == SliderId::CurvePoint {
            let step = self.selected_step().ok_or("no step is selected")?;
            if !self.add_curve_point_at_brightness(step, value.clamp(0.0, 1.0)) {
                return Err(
                    "the curve is full, or has a point at that brightness already".to_string(),
                );
            }
            self.refresh_canvas();
            self.say(&format!(
                "Added a curve point at {:.3}, the brightness at {:.0}, {:.0}.",
                value.clamp(0.0, 1.0),
                at[0],
                at[1]
            ));
            return Ok(value);
        }
        let position = match slider {
            SliderId::StretchParam(index) => {
                let ranges = self
                    .document
                    .step(self.selected_step().ok_or("no step is selected")?)
                    .and_then(|(_, step)| match &step.kind {
                        StepKind::Operation { settings, .. } => settings["model"]["type"]
                            .as_str()
                            .and_then(|kind| stretch_settings(kind).get(index)),
                        StepKind::Heal { .. } => None,
                    })
                    .ok_or("the setting is gone")?;
                let (_, _, low, high) = *ranges;
                ((f64::from(value) - low) / (high - low)) as f32
            }
            SliderId::FinishParam(index) => self
                .document
                .step(self.selected_step().ok_or("no step is selected")?)
                .and_then(|(_, step)| {
                    crate::multiscale_step::controls(step.kind.name())
                        .into_iter()
                        .nth(index)
                })
                .ok_or("the setting is gone")?
                .position(value),
            // From and To run to the picture's peak.
            SliderId::RangeLow | SliderId::RangeHigh => value / self.document.peak(),
            _ => value,
        };
        if matches!(slider, SliderId::RangeLow | SliderId::RangeHigh)
            && !matches!(self.range_mask_mut(), Some(Some(MaskRecord::Range { .. })))
        {
            return Err("this row has no mask by brightness".to_string());
        }
        self.slider_moved(slider, position.clamp(0.0, 1.0));
        self.refresh_canvas();
        self.say(&format!(
            "{label} set to {:.3}, the brightness at {:.0}, {:.0}.",
            value.max(0.0),
            at[0],
            at[1]
        ));
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_is_the_mean_of_gray_samples_or_of_luminance() {
        assert_eq!(brightness(&[0.2, 0.4], 1), Some(0.3));
        // Gray in color is its own luminance.
        let gray = brightness(&[0.5, 0.5, 0.5, 0.1, 0.1, 0.1], 3).unwrap();
        assert!((gray - 0.3).abs() < 1e-6, "{gray}");
        // A sample that is not a number is left out; with none left there
        // is no brightness.
        assert_eq!(brightness(&[f32::NAN, 0.4], 1), Some(0.4));
        assert_eq!(brightness(&[f32::NAN], 1), None);
        assert_eq!(brightness(&[], 3), None);
    }

    #[test]
    fn the_pixels_read_stay_inside_the_picture() {
        let middle = region_about([100.2, 50.7], (400, 300)).unwrap();
        assert_eq!(
            (middle.x, middle.y, middle.width, middle.height),
            (98, 49, SIDE, SIDE)
        );
        let corner = region_about([0.0, 299.9], (400, 300)).unwrap();
        assert_eq!((corner.x, corner.y), (0, 300 - SIDE));
        let far = region_about([5000.0, -20.0], (400, 300)).unwrap();
        assert_eq!((far.x, far.y), (400 - SIDE, 0));
        // A picture smaller than the square is read whole.
        let small = region_about([1.0, 1.0], (3, 2)).unwrap();
        assert_eq!((small.x, small.y, small.width, small.height), (0, 0, 2, 2));
        assert!(region_about([f64::NAN, 1.0], (400, 300)).is_none());
        assert!(region_about([1.0, 1.0], (0, 300)).is_none());
    }
}
