//! The Tone curve step's controls: a square editor that draws the curve
//! over a faint histogram of the brightness the step receives, with control
//! points a person adds, drags and removes; the four region sliders and
//! their three splits; and the choice of what the curve maps.
//!
//! A press on the editor takes the control point under it, or adds one on
//! the curve at that brightness, and a drag moves the point. A point
//! dragged well out of the square is removed. One press and its drag are
//! one edit to undo.

use super::panes::{QUIET, TEXT};
use super::{Drag, SliderId, Studio};
use crate::studio_model::StepKind;
use crate::tone_curve_step::{
    from_settings, places, point_near, received_histogram, slider, to_settings, with_point_moved,
    with_point_on_curve, without_point, OPERATION,
};
use gpui::{canvas, div, prelude::*, px, rgb, Context, MouseButton, MouseDownEvent, Pixels, Point};
use seiza_compose::curve::{CurveChannels, ToneCurve, MAX_POINTS};
use uuid::Uuid;

/// The side of the editor's square, in pixels.
const SIDE: f32 = 256.0;
/// How near a press must be to a control point to take it, in pixels.
const GRAB: f32 = 9.0;
/// How far out of the square a point is dragged before it is removed, in
/// pixels.
const OUT: f32 = 28.0;
/// The places along the curve the editor draws it from.
const SAMPLES: usize = 256;

const GROUND: u32 = 0x111316;
const GRID: u32 = 0x2a2e34;
const DIAGONAL: u32 = 0x3a3f47;

fn column() -> gpui::Div {
    div().flex().flex_col().gap_1()
}

impl Studio {
    /// The selected step's curve, when the step is a Tone curve.
    fn selected_curve(&self) -> Option<(Uuid, ToneCurve)> {
        let id = self.selected_step()?;
        let (_, step) = self.document.step(id)?;
        match &step.kind {
            StepKind::Operation {
                operation,
                settings,
                ..
            } if operation == OPERATION => Some((id, from_settings(settings))),
            _ => None,
        }
    }

    /// Writes `curve` to step `id` and draws it.
    fn set_curve(&mut self, id: Uuid, curve: &ToneCurve) {
        self.document.set_step_settings(id, to_settings(curve));
        self.refresh_canvas();
    }

    /// The place on the curve's graph under `position`: the brightness
    /// received across, the curve's value up, each 0 to 1 inside the
    /// square and beyond that outside it.
    fn curve_place(&self, position: Point<Pixels>) -> Option<[f32; 2]> {
        let bounds = self.curve_bounds.get();
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        (width > 0.0 && height > 0.0).then(|| {
            [
                f32::from(position.x - bounds.origin.x) / width,
                1.0 - f32::from(position.y - bounds.origin.y) / height,
            ]
        })
    }

    /// A press on the editor: takes the control point under it, or adds
    /// one on the curve at that brightness, and starts dragging it.
    pub(super) fn curve_pressed(&mut self, position: Point<Pixels>) {
        let (Some((id, curve)), Some(at)) = (self.selected_curve(), self.curve_place(position))
        else {
            return;
        };
        self.curve_press += 1;
        if let Some(index) = point_near(&curve, at, GRAB / SIDE) {
            self.drag = Some(Drag::CurvePoint(index));
            return;
        }
        let Some((added, index)) = with_point_on_curve(&curve, at[0]) else {
            if curve.points.len() >= MAX_POINTS {
                self.say(&format!(
                    "A tone curve has at most {MAX_POINTS} points. Drag one out of the square to remove it."
                ));
            }
            return;
        };
        self.edit_continues(("curve point", self.curve_press));
        self.set_curve(id, &added);
        self.drag = Some(Drag::CurvePoint(index));
    }

    /// A drag of control point `index` to `position`: the point moves
    /// there, between the points beside it, or is removed once it is well
    /// out of the square.
    pub(super) fn curve_dragged(&mut self, index: usize, position: Point<Pixels>) {
        let (Some((id, curve)), Some(at)) = (self.selected_curve(), self.curve_place(position))
        else {
            self.drag = None;
            return;
        };
        let far = OUT / SIDE;
        let out = at.iter().any(|value| *value < -far || *value > 1.0 + far);
        self.edit_continues(("curve point", self.curve_press));
        if out {
            self.set_curve(id, &without_point(&curve, index));
            self.drag = None;
        } else {
            self.set_curve(id, &with_point_moved(&curve, index, at));
        }
    }

    /// A press on the editor at `from` and a drag through `to`, places on
    /// the curve's graph, for the control socket: the same handlers the
    /// pointer calls, with the editor as it was last drawn. Gives the
    /// curve's points afterwards.
    #[cfg(target_os = "macos")]
    pub(super) fn control_curve_drag(
        &mut self,
        from: [f32; 2],
        to: &[[f32; 2]],
    ) -> Result<serde_json::Value, String> {
        if self.selected_curve().is_none() {
            return Err("the selected row is not a Tone curve".to_string());
        }
        let bounds = self.curve_bounds.get();
        if f32::from(bounds.size.width) <= 0.0 {
            return Err("the Tone curve's editor has not been drawn yet".to_string());
        }
        let position = |[x, y]: [f32; 2]| {
            gpui::point(
                bounds.origin.x + bounds.size.width * x,
                bounds.origin.y + bounds.size.height * (1.0 - y),
            )
        };
        self.curve_pressed(position(from));
        for place in to {
            let Some(Drag::CurvePoint(index)) = self.drag else {
                break;
            };
            self.curve_dragged(index, position(*place));
        }
        self.drag = None;
        let points = self.selected_curve().map(|(_, curve)| curve.points);
        Ok(serde_json::json!({ "points": points }))
    }

    /// EYEDROPPER HOOK. Adds a control point to Tone curve step `step` at
    /// `brightness`, the brightness the step receives at a picked pixel,
    /// on the curve as it is. Returns whether a point was added: not when
    /// the curve is full or has a point there already.
    ///
    /// `eyedropper.rs` (commit 2b950d4f, after this branch's base) arms a
    /// pick for a `SliderId` and reads the brightness the selected step
    /// receives. To wire it: add a `SliderId` for this pick, return its
    /// label from `Studio::pickable`, give it the step's place before it in
    /// `picked_place`, call this where a pick sets a slider, and put
    /// `pick_button` beside the editor in [`Self::curve_controls`].
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn add_curve_point_at_brightness(&mut self, step: Uuid, brightness: f32) -> bool {
        let Some((_, record)) = self.document.step(step) else {
            return false;
        };
        let StepKind::Operation {
            operation,
            settings,
            ..
        } = &record.kind
        else {
            return false;
        };
        if operation != OPERATION {
            return false;
        }
        let Some((added, _)) = with_point_on_curve(&from_settings(settings), brightness) else {
            return false;
        };
        self.set_curve(step, &added);
        true
    }

    /// The square editor: the histogram of what the step receives, the
    /// splits, the diagonal, the curve and its control points.
    fn curve_editor(&self, curve: &ToneCurve, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let bounds = self.curve_bounds.clone();
        let samples: Vec<f32> = (0..=SAMPLES)
            .map(|at| curve.map(at as f32 / SAMPLES as f32))
            .collect();
        let points = places(curve);
        let splits = curve.splits;
        let held = match self.drag {
            Some(Drag::CurvePoint(index)) => Some(index),
            _ => None,
        };
        // The histogram of what the step receives, from the histogram of
        // its result: the luminance, or red, green and blue when the curve
        // maps them.
        let opacity = self
            .selected_step_layer()
            .map_or(1.0, |(layer, _)| layer.opacity);
        let log = self.histogram_log;
        let bars: Vec<(u32, Vec<f32>)> =
            self.histogram.as_ref().map_or_else(Vec::new, |histogram| {
                let channels: &[(usize, u32)] = match curve.channels {
                    CurveChannels::Luminance => &[(3, 0x9a9a9a50)],
                    CurveChannels::Rgb => &[(0, 0xe0505040), (1, 0x50d05040), (2, 0x5080f040)],
                };
                channels
                    .iter()
                    .map(|(channel, color)| {
                        (
                            *color,
                            received_histogram(&histogram.bins[*channel], curve, opacity),
                        )
                    })
                    .collect()
            });
        let chart = canvas(
            move |measured, _, _| bounds.set(measured),
            move |bounds, (), window, _| {
                let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let quad = |x: f32, y: f32, w: f32, h: f32, color: gpui::Hsla| {
                    gpui::fill(
                        gpui::Bounds::new(
                            gpui::point(bounds.origin.x + px(x), bounds.origin.y + px(y)),
                            gpui::size(px(w), px(h)),
                        ),
                        color,
                    )
                };
                let across = |x: f32| x * width;
                let down = |y: f32| (1.0 - y.clamp(0.0, 1.0)) * height;
                for (color, bins) in &bars {
                    let peak = bins.iter().copied().fold(0.0_f32, f32::max);
                    let bar = width / bins.len().max(1) as f32;
                    for (index, count) in bins.iter().enumerate() {
                        let tall = crate::histogram::bar_height(*count, peak, log) * height;
                        if tall > 0.0 {
                            window.paint_quad(quad(
                                index as f32 * bar,
                                height - tall,
                                bar,
                                tall,
                                gpui::rgba(*color).into(),
                            ));
                        }
                    }
                }
                // Where each region ends.
                for split in splits {
                    window.paint_quad(quad(across(split), 0.0, 1.0, height, rgb(GRID).into()));
                }
                // The diagonal: the curve that changes nothing.
                let dots = (width / 4.0) as usize;
                for dot in 0..dots {
                    let x = (dot as f32 + 0.5) / dots as f32;
                    window.paint_quad(quad(across(x), down(x), 1.5, 1.5, rgb(DIAGONAL).into()));
                }
                // The curve: for each pixel across, from its value there to
                // its value at the next.
                let value = |x: f32| {
                    let place = x.clamp(0.0, 1.0) * SAMPLES as f32;
                    let at = (place.floor() as usize).min(SAMPLES - 1);
                    samples[at] + (samples[at + 1] - samples[at]) * (place - at as f32)
                };
                let columns = width.max(1.0) as usize;
                for pixel in 0..columns {
                    let (from, to) = (
                        down(value(pixel as f32 / columns as f32)),
                        down(value((pixel + 1) as f32 / columns as f32)),
                    );
                    let top = from.min(to);
                    window.paint_quad(quad(
                        pixel as f32,
                        top - 0.75,
                        1.0,
                        (from - to).abs() + 1.5,
                        rgb(TEXT).into(),
                    ));
                }
                for (index, [x, y]) in points.iter().enumerate() {
                    let (size, color) = if held == Some(index) {
                        (9.0, rgb(super::panes::SELECTED))
                    } else {
                        (7.0, rgb(TEXT))
                    };
                    window.paint_quad(
                        quad(
                            across(*x) - size / 2.0,
                            down(*y) - size / 2.0,
                            size,
                            size,
                            color.into(),
                        )
                        .border_widths(1.0)
                        .border_color(rgb(GROUND)),
                    );
                }
            },
        )
        .size_full();
        div()
            .id("tone-curve-editor")
            .w(px(SIDE))
            .h(px(SIDE))
            .flex_none()
            .bg(rgb(GROUND))
            .cursor_crosshair()
            .child(chart)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.curve_pressed(event.position);
                    cx.notify();
                }),
            )
    }

    /// A Tone curve step's controls.
    pub(super) fn curve_controls(
        &self,
        id: Uuid,
        settings: &serde_json::Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let curve = from_settings(settings);
        let count = curve.points.len();
        let mut block = column()
            .child(self.curve_editor(&curve, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(QUIET))
                            .child(match count {
                                0 => "No points".to_string(),
                                1 => "1 point".to_string(),
                                count => format!("{count} points"),
                            }),
                    )
                    .when(count > 0, |row| {
                        let cleared = ToneCurve {
                            points: Vec::new(),
                            ..curve.clone()
                        };
                        row.child(Self::act(
                            "Remove all points",
                            "curve-clear-points",
                            false,
                            cx,
                            move |this| this.set_curve(id, &cleared),
                        ))
                    }),
            )
            .children(Self::help(format!(
                "The curve shows what each brightness the layer receives becomes: across, the brightness received, with its histogram behind; up, the result. Click the curve to add a point, drag a point to move it, and drag it out of the square to remove it. A point stays between the points beside it, so the curve never turns back. A curve has at most {MAX_POINTS} points."
            )));
        block = block.child(Self::heading("Regions"));
        for index in 0..7 {
            let Some((label, low, high, value)) = slider(&curve, index) else {
                continue;
            };
            if index == 4 {
                block = block
                    .children(Self::help(
                        "Each region brightens, above 0, or darkens, below 0, one part of the range and leaves the rest as it is. The vertical lines in the editor are where the parts meet.",
                    ))
                    .child(Self::heading("Where the regions meet"));
            }
            let label = if index < 4 {
                format!("{label} {value:+.2}")
            } else {
                format!("{label} {value:.2}")
            };
            block = block.child(self.labelled_slider(
                label,
                SliderId::FinishParam(index),
                (value - low) / (high - low),
                cx,
            ));
        }
        block = block.children(Self::help(
            "Shadows end, Darks end and Lights end set the brightness where one region stops and the next starts. Each stays between the two beside it.",
        ));
        let mut choices = Self::segmented();
        for (index, (channels, label)) in [
            (CurveChannels::Luminance, "Luminance"),
            (CurveChannels::Rgb, "RGB"),
        ]
        .into_iter()
        .enumerate()
        {
            let chosen = ToneCurve {
                channels,
                ..curve.clone()
            };
            choices = choices.child(Self::act(
                label,
                ("curve-channels", index),
                curve.channels == channels,
                cx,
                move |this| this.set_curve(id, &chosen),
            ));
        }
        block
            .child(Self::field("Applies to", choices))
            .children(Self::help(
                "Luminance: the curve changes each pixel's brightness and keeps its color. RGB: the curve changes red, green and blue alike, which also changes how vivid colors are. In an HDR picture, brightness above SDR white continues along the curve's slope at white and is not clipped.",
            ))
    }
}
