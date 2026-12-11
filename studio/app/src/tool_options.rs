//! Controls that belong to the tool in hand or to the view, and not to the
//! selected row.
//!
//! The inspector shows the selected row's controls and nothing else. Two
//! kinds of control are drawn apart from it, so a person can tell what
//! each changes:
//!
//! - **The tool options bar** runs above the canvas from the tool strip's
//!   edge. It starts with the icon and name of the tool in hand and lists
//!   that tool's settings: the brushes' Size and Feather, the mask brush's
//!   Paint or Erase and Opacity, the heal brush's Source and Copy, the
//!   Crop tool's Ratio, Guides and Angle (see `crop_tool.rs`). A tool
//!   with no settings shows what it does. Each setting's tooltip explains
//!   it.
//! - **The View stretch panel** floats under its button in the top bar. It
//!   changes how the panes draw a row that is not stretched yet, which the
//!   document does not keep, so it is not shown among a row's controls. It
//!   closes with its button, its close button or Escape.
//!
//! The selected row's painted mask (its Blur, its overlay, Undo stroke) is
//! part of the document and stays in the inspector, under **Painted mask**.

use super::heal::{offset_words, HealPick};
use super::panes::{
    new_stretch, stretch_settings, BACKGROUND, CONTROL, PANE, QUIET, STRETCHES, TEXT, VIEW_ONLY,
};
use super::top_bar::{icon, tip};
use super::{icons, SliderId, Studio, Tool};
use crate::studio_model::{Place, StretchShown};
use gpui::{canvas, div, prelude::*, px, rgb, AnyElement, Context, SharedString, Window};

/// The width of a slider in the tool options bar.
const BAR_SLIDER: f32 = 96.0;
/// The width of the View stretch panel.
const PANEL: f32 = 300.0;
/// The width and height of the larger histogram's chart.
const LARGE_HISTOGRAM: (f32, f32) = (640.0, 260.0);
/// The gap between the View stretch button and its panel, and between the
/// panel and the window's edge.
const GAP: f32 = 6.0;

/// The left edge of a panel `width` wide that opens under a button whose
/// left edge is at `button`, kept inside a window `window` wide.
fn panel_left(button: f32, width: f32, window: f32) -> f32 {
    button.min(window - width - GAP).max(GAP)
}

/// A panel under one of the top bar's buttons: see [`Studio::panel_under`].
pub(super) struct ButtonPanel {
    pub id: &'static str,
    /// The element that closes it.
    pub close_id: &'static str,
    pub title: &'static str,
    /// Where its button is in the window.
    pub button: gpui::Bounds<gpui::Pixels>,
    /// Closes it.
    pub close: fn(&mut Studio),
}

impl Studio {
    /// One setting of the tool options bar: its label with the value, then
    /// its slider. `what` is the tooltip's sentence.
    #[allow(clippy::too_many_arguments)]
    fn bar_slider(
        &self,
        key: &'static str,
        name: &'static str,
        label: String,
        label_width: f32,
        id: SliderId,
        position: f32,
        what: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(key)
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .w(px(label_width))
                    .text_xs()
                    .whitespace_nowrap()
                    .child(label),
            )
            .child(
                div()
                    .w(px(BAR_SLIDER))
                    .flex()
                    .child(self.slider(id, position, cx)),
            )
            .tooltip(tip(name, what))
            .into_any_element()
    }

    /// A choice of the tool options bar: a quiet label, then its buttons.
    fn bar_choice(
        key: &'static str,
        name: &'static str,
        what: impl Into<SharedString>,
        buttons: gpui::Div,
    ) -> AnyElement {
        div()
            .id(key)
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(QUIET))
                    .whitespace_nowrap()
                    .child(name),
            )
            .child(buttons)
            .tooltip(tip(name, what))
            .into_any_element()
    }

    /// Where the heal brush's next stroke copies from, as the bar's Source
    /// tooltip explains it.
    fn heal_source_words(&self) -> String {
        let key = if cfg!(windows) { "Alt" } else { "Option" };
        if self.heal_pick == Some(HealPick::Next) {
            "Click the picture where the next stroke should copy from.".to_string()
        } else if self.heal_source.is_some() {
            "The next stroke copies from the cross on the picture. Later strokes copy from the same distance and direction.".to_string()
        } else if let Some(offset) = self.heal_offset {
            match offset_words(offset) {
                Some(words) => format!(
                    "Strokes copy from {words} of the brush. The second circle at the pointer shows where."
                ),
                None => "Strokes copy from the healed pixels themselves.".to_string(),
            }
        } else {
            format!(
                "Studio chooses where each stroke copies from: a nearby area like the stroke's surroundings, with no star in it. To choose the source yourself, click Pick a point and then the picture, or {key}-click the picture."
            )
        }
    }

    /// The settings both brushes have.
    fn brush_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let feather = self.brush_feather;
        vec![
            self.bar_slider(
                "tool-size",
                "Size",
                format!("Size {:.0} px", self.brush_size),
                70.0,
                SliderId::BrushSize,
                super::brush::size_position(self.brush_size),
                "The brush's radius on screen, so the brush covers more of the picture when the view is zoomed out. Press [ or ] to change it.",
                cx,
            ),
            self.bar_slider(
                "tool-feather",
                "Feather",
                format!("Feather {:.0}%", feather * 100.0),
                84.0,
                SliderId::BrushFeather,
                feather,
                "The share of the brush's radius over which a stroke's edge fades. The inner circle at the pointer marks where the fade starts. Press Shift with [ or ] to change it.",
                cx,
            ),
        ]
    }

    /// The heal brush's own settings: where a stroke copies from, and
    /// whether the copy is matched to the place healed.
    fn heal_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let picking = self.heal_pick == Some(HealPick::Next);
        let set = self.heal_source.is_some() || self.heal_offset.is_some();
        let automatic = !set && !picking;
        let matches = self.heal_matches;
        vec![
            Self::bar_choice(
                "tool-heal-source",
                "Source",
                self.heal_source_words(),
                Self::segmented()
                    .child(Self::act(
                        "Automatic",
                        "heal-source-automatic",
                        automatic,
                        cx,
                        |this| {
                            this.heal_source = None;
                            this.heal_offset = None;
                            this.heal_pick = None;
                        },
                    ))
                    .child(Self::act(
                        "Pick a point",
                        "heal-source-pick",
                        !automatic,
                        cx,
                        |this| this.heal_pick = Some(HealPick::Next),
                    )),
            ),
            Self::bar_choice(
                "tool-heal-copy",
                "Copy",
                "Matched: the copy keeps the source's grain, and PSF Studio adjusts it to the brightness and color around the stroke, along its whole length. Exact: the copy is the source unchanged, as with a clone brush.",
                Self::segmented()
                    .child(Self::act(
                        "Matched",
                        "heal-copy-matched",
                        matches,
                        cx,
                        |this| this.heal_matches = true,
                    ))
                    .child(Self::act("Exact", "heal-copy-exact", !matches, cx, |this| {
                        this.heal_matches = false
                    })),
            ),
        ]
    }

    /// The mask brush's own settings: whether a stroke paints or erases,
    /// and how strongly.
    fn mask_brush_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let removes = self.brush_removes;
        vec![
            Self::bar_choice(
                "tool-brush-mode",
                "Stroke",
                "Paint raises the mask, so what the mask limits applies there. Erase lowers it.",
                Self::segmented()
                    .child(Self::act("Paint", "brush-paints", !removes, cx, |this| {
                        this.brush_removes = false
                    }))
                    .child(Self::act("Erase", "brush-erases", removes, cx, |this| {
                        this.brush_removes = true
                    })),
            ),
            self.bar_slider(
                "tool-opacity",
                "Opacity",
                format!("Opacity {:.0}%", self.brush_opacity * 100.0),
                88.0,
                SliderId::BrushOpacity,
                self.brush_opacity,
                if removes {
                    "How far a stroke lowers the mask: at 100% to none, at 40% to 60% at most. A stroke is that strong along its whole length, and a second stroke at the same Opacity over it changes nothing more."
                } else {
                    "The level a stroke raises the mask to: at 40%, what is behind the mask applies at 40% there. A stroke is that strong along its whole length, and it lowers nothing that is fuller already."
                },
                cx,
            ),
        ]
    }

    /// The Gradient tool's settings: the shape it draws, and whether its
    /// gradients add to the mask or take away from it.
    fn gradient_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (radial, removes) = (self.gradient_radial, self.gradient_removes);
        vec![
            Self::bar_choice(
                "tool-gradient-shape",
                "Shape",
                "Linear covers the picture past a line. Radial covers the inside of an ellipse.",
                Self::segmented()
                    .child(Self::act(
                        "Linear",
                        "gradient-linear",
                        !radial,
                        cx,
                        |this| this.gradient_radial = false,
                    ))
                    .child(Self::act("Radial", "gradient-radial", radial, cx, |this| {
                        this.gradient_radial = true
                    })),
            ),
            Self::bar_choice(
                "tool-gradient-mode",
                "Gradient",
                "Add raises the mask, so what the mask limits applies there. Subtract lowers it.",
                Self::segmented()
                    .child(Self::act("Add", "gradient-adds", !removes, cx, |this| {
                        this.gradient_removes = false
                    }))
                    .child(Self::act(
                        "Subtract",
                        "gradient-subtracts",
                        removes,
                        cx,
                        |this| this.gradient_removes = true,
                    )),
            ),
            self.bar_slider(
                "tool-gradient-strength",
                "Strength",
                format!("Strength {:.0}%", self.gradient_strength * 100.0),
                88.0,
                SliderId::NewGradientStrength,
                self.gradient_strength,
                if removes {
                    "How far the next gradient lowers the mask where it is full: at 100% to none, at 40% to 60% at most. Each gradient's own Strength is in the inspector."
                } else {
                    "The level the next gradient raises the mask to where it is full: at 40%, what is behind the mask applies at 40% there. Each gradient's own Strength is in the inspector."
                },
                cx,
            ),
        ]
    }

    /// The tool options bar: the tool in hand, then its settings. It is
    /// always there, so the canvas keeps its size when the tool changes.
    pub(super) fn tool_options_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tool = self.tool;
        let settings: Vec<AnyElement> = match tool {
            Tool::Heal => {
                let mut settings = self.brush_settings(cx);
                settings.extend(self.heal_settings(cx));
                settings
            }
            Tool::Brush if self.can_mask() => {
                let mut settings = self.brush_settings(cx);
                settings.extend(self.mask_brush_settings(cx));
                settings
            }
            // The row selected after the brush was taken has no mask.
            Tool::Brush => vec![Self::note(
                "Select a layer, a layer's adjustment, a Finish step or a mask to paint.",
            )
            .into_any_element()],
            Tool::Gradient if self.gradient_target().is_some() => self.gradient_settings(cx),
            Tool::Gradient => vec![Self::note(
                "Select a layer, a layer's adjustment or a Finish step to add a gradient to its mask.",
            )
            .into_any_element()],
            Tool::Crop => self.crop_settings(cx),
            Tool::Highlight => self.highlight_settings(cx),
            Tool::Pan | Tool::Protect => {
                vec![Self::note(tool.what()).into_any_element()]
            }
        };
        // What the tool does and, for the heal brush, what its strokes
        // become steps of.
        let in_hand = match tool {
            Tool::Heal => format!(
                "{} Each stroke becomes a Heal step of {}.",
                tool.what(),
                self.heal_target()
            ),
            _ => tool.what().to_string(),
        };
        div()
            .id("tool-options")
            .flex_none()
            .w_full()
            .min_h(px(34.0))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_4()
            .gap_y_1()
            .px_2()
            .py_1()
            .bg(rgb(PANE))
            .border_b_1()
            .border_color(rgb(BACKGROUND))
            .child(
                div()
                    .id("tool-in-hand")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pr_2()
                    .child(icon(tool.icon(), TEXT))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .child(tool.name()),
                    )
                    .tooltip(tip(tool.name(), in_hand)),
            )
            .children(settings)
    }

    /// The selected row's painted mask, for the inspector: its Blur,
    /// whether the overlay marks it on the picture, and Undo stroke.
    /// `None` for a row with no mask to paint and no stroke to show.
    pub(super) fn painted_mask_block(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let can_mask = self.can_mask();
        let blur = self.brush_blur();
        if !can_mask && !self.has_strokes() && blur.is_none() {
            return None;
        }
        let has_mask = self.mask_blur().is_some();
        let target = self.mask_target();
        let shown = self.mask_shown;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::heading(if can_mask {
                    "Painted mask"
                } else {
                    "Stroke"
                }))
                .when_some(blur, |block, blur| {
                    block
                        .child(self.labelled_slider(
                            format!("Blur {blur:.0} px"),
                            SliderId::MaskBlur,
                            super::brush::blur_position(blur),
                            cx,
                        ))
                        .children(Self::help(if has_mask {
                            "Blur softens the edge of every stroke of this mask, by this many pixels of the picture. The strokes are kept as painted."
                        } else {
                            "Blur softens the edge of every stroke of a mask, by this many pixels of the picture. This row has no painted mask yet: its first stroke makes one with this Blur."
                        }))
                })
                .child(Self::field(
                    "Overlay",
                    Self::segmented()
                        .child(Self::act("On", "mask-shown", shown, cx, |this| {
                            this.mask_shown = true
                        }))
                        .child(Self::act("Off", "mask-hidden", !shown, cx, |this| {
                            this.mask_shown = false
                        })),
                ))
                .children(Self::help(
                    "The overlay marks on the picture where the selected row's mask is painted. Turning it off does not change the mask.",
                ))
                .when(self.can_undo_stroke(), |block| {
                    block.child(Self::field(
                        "",
                        Self::act("Undo stroke", "undo-stroke", false, cx, move |this| {
                            if let Some(target) = target {
                                this.document.remove_last_stroke(target);
                            }
                        }),
                    ))
                }),
        )
    }

    /// A pane's marker of the stretch it is drawn with: the document's,
    /// the view stretch, or both. A marker of the view stretch stands out
    /// and opens the View stretch panel. `None` for a pane that draws no
    /// input, such as a mask.
    pub(super) fn stretch_marker(
        &self,
        pane: usize,
        place: &Place,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shown = place.stretch_shown(&self.document)?;
        let of_view = shown != StretchShown::Document;
        let marker = div()
            .id(("stretch-shown", pane))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .rounded_sm()
            .text_xs()
            .whitespace_nowrap()
            .text_color(rgb(if of_view { TEXT } else { QUIET }))
            .when(of_view, |marker| marker.bg(rgb(VIEW_ONLY)).cursor_pointer())
            .child(icon(icons::STRETCH, if of_view { TEXT } else { QUIET }).size(px(13.0)))
            .child(shown.words())
            .tooltip(tip(shown.words(), shown.explained()));
        Some(if of_view {
            marker
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.view_stretch_open {
                        this.toggle_view_stretch();
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .into_any_element()
        } else {
            marker.into_any_element()
        })
    }

    /// The larger histogram, floating over the canvas beside the
    /// inspector while the pointer is over the inspector's chart: the same
    /// counts in four times as many bins, with a scale along the bottom,
    /// the median and mean luminance and the clipped shares. `None` while
    /// the pointer is elsewhere or there is no histogram.
    pub(super) fn histogram_popover(&self) -> Option<AnyElement> {
        if !self.histogram_hovered || self.start_shown() || self.settings_shown() {
            return None;
        }
        let place = self.histogram_place()?;
        let histogram = self.histogram.clone()?;
        let log = self.histogram_log;
        let canvas_bounds = self.canvas_bounds.get();
        let left = f32::from(canvas_bounds.origin.x + canvas_bounds.size.width)
            - LARGE_HISTOGRAM.0
            - GAP
            - 24.0;
        let top = f32::from(canvas_bounds.origin.y) + GAP;
        let counts = histogram.clone();
        let chart = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let peak = counts.fine_peak() as f32;
                let width = f32::from(bounds.size.width);
                let height = f32::from(bounds.size.height);
                // SDR white, where the range goes above it.
                if let Some(white) = counts.white_at() {
                    window.paint_quad(gpui::fill(
                        gpui::Bounds::new(
                            gpui::point(bounds.origin.x + px(width * white), bounds.origin.y),
                            gpui::size(px(1.0), px(height)),
                        ),
                        rgb(QUIET),
                    ));
                }
                // Quarter lines behind the bars.
                for quarter in 1..4 {
                    let x = bounds.origin.x + px(width * quarter as f32 / 4.0);
                    window.paint_quad(gpui::fill(
                        gpui::Bounds::new(
                            gpui::point(x, bounds.origin.y),
                            gpui::size(px(1.0), px(height)),
                        ),
                        rgb(CONTROL),
                    ));
                }
                let step = width / crate::histogram::FINE_BINS as f32;
                // Luminance first, in gray, then each channel over it; a
                // gray picture has the luminance alone.
                for (channel, color) in counts.drawn().iter().copied() {
                    for (index, count) in counts.fine[channel].iter().enumerate() {
                        let tall = crate::histogram::bar_height(*count as f32, peak, log) * height;
                        if tall <= 0.0 {
                            continue;
                        }
                        window.paint_quad(gpui::fill(
                            gpui::Bounds::new(
                                gpui::point(
                                    bounds.origin.x + px(index as f32 * step),
                                    bounds.origin.y + px(height - tall),
                                ),
                                // A hair wider than its share, so no
                                // seam shows between two bars.
                                gpui::size(px(step + 0.5), px(tall)),
                            ),
                            gpui::rgba(color),
                        ));
                    }
                }
            },
        )
        .w_full()
        .h(px(LARGE_HISTOGRAM.1));
        let percent = |share: f32| format!("{:.2}%", share * 100.0);
        let mut counted = vec![
            format!("Median {:.3}", histogram.median()),
            format!("Mean {:.3}", histogram.mean),
            format!("To black {}", percent(histogram.black)),
            format!("To white {}", percent(histogram.white)),
        ];
        if histogram.above > 0.0 {
            counted.push(format!("Above SDR white {}", percent(histogram.above)));
        }
        if histogram.range > 1.0 {
            counted.push("SDR white is the line at 1.00".to_string());
        }
        Some(
            div()
                .absolute()
                .left(px(left.max(GAP)))
                .top(px(top))
                .w(px(LARGE_HISTOGRAM.0 + 24.0))
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_md()
                .bg(rgb(PANE))
                .border_1()
                .border_color(rgb(CONTROL))
                .shadow_lg()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(format!("Histogram · {}", place.name(&self.document))),
                        )
                        .child(Self::note(if log { "Log scale" } else { "Linear scale" })),
                )
                .child(div().bg(rgb(0x111316)).child(chart))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .children(
                            [0.0, 0.25, 0.5, 0.75, 1.0]
                                .map(|share| Self::note(format!("{:.2}", share * histogram.range))),
                        ),
                )
                .child(Self::note(counted.join(" · ")))
                .child(Self::note(format!(
                    "{} pixels counted, from patches across the picture at full resolution{}.{}",
                    histogram.pixels,
                    if histogram.masked {
                        ", inside the mask"
                    } else {
                        ""
                    },
                    if histogram.smoothed {
                        " Smoothed, because the canvas uses 16-bit samples. To show every sample, set Samples to 32-bit in Settings."
                    } else {
                        ""
                    }
                )))
                .into_any_element(),
        )
    }

    /// An element that records where the View stretch button is, so its
    /// panel opens under it.
    pub(super) fn view_stretch_anchor(&self) -> impl IntoElement {
        let place = self.view_stretch_button.clone();
        canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {})
            .absolute()
            .size_full()
    }

    /// A panel floating under its button in the top bar, with a title and
    /// a button that closes it.
    pub(super) fn panel_under(
        &self,
        panel: ButtonPanel,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let ButtonPanel {
            id,
            close_id,
            title,
            button,
            close,
        } = panel;
        let left = panel_left(
            f32::from(button.origin.x),
            PANEL,
            f32::from(window.viewport_size().width),
        );
        let top = f32::from(button.origin.y + button.size.height) + GAP;
        div()
            .id(id)
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(PANEL))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(rgb(PANE))
            .border_1()
            .border_color(rgb(CONTROL))
            .shadow_lg()
            // The panel covers the picture: the mouse goes no further.
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                    .child(
                        div()
                            .id(close_id)
                            .px_2()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_color(rgb(QUIET))
                            .hover(|button| button.bg(rgb(CONTROL)))
                            .role(gpui::Role::Button)
                            .aria_label(format!("Close {title}"))
                            .child("✕")
                            .tooltip(tip("Close", "Closes this panel. Escape closes it too."))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                close(this);
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    ),
            )
    }

    /// The View stretch panel, floating under its button: the stretch the
    /// panes draw a row with while nothing in the document stretches it.
    /// `None` while it is closed.
    pub(super) fn view_stretch_panel(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.view_stretch_open || self.start_shown() || self.settings_shown() {
            return None;
        }
        let kind = self.view_stretch["type"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let kinds = STRETCHES
            .iter()
            .enumerate()
            .map(|(index, (name, label))| {
                let name = *name;
                Self::pick(
                    *label,
                    ("view-stretch-kind", index),
                    name == kind,
                    cx,
                    move |this| this.view_stretch = new_stretch(name),
                )
            })
            .collect::<Vec<_>>();
        let mut panel = self
            .panel_under(
                ButtonPanel {
                    id: "view-stretch-panel",
                    close_id: "view-stretch-close",
                    title: "View stretch",
                    button: self.view_stretch_button.get(),
                    close: |this| this.view_stretch_open = false,
                },
                window,
                cx,
            )
            .child(Self::note(
                "For looking only. It is not saved with the picture or exported.",
            ))
            .child(Self::field(
                "Stretch",
                self.menu("view-stretch-kind", "Kind", kinds, cx),
            ));
        for (index, (key, label, low, high)) in stretch_settings(&kind).iter().enumerate() {
            // A view stretch has no HDR settings of its own.
            if super::panes::is_hdr_setting(key) {
                continue;
            }
            let value = super::panes::stretch_value(&self.view_stretch, key, *low);
            panel = panel.child(self.value_slider(
                label.to_string(),
                value,
                *low,
                *high,
                false,
                SliderId::ViewStretchParam(index),
                500 + index,
                cx,
            ));
        }
        Some(
            panel
                .children(Self::help(
                    "The view stretch draws a channel that nothing in the view stretches yet: before the Stretch stage, or a channel with no Stretch step. A channel the document stretches is always drawn with the document's stretch. An export leaves a channel with no Stretch step linear.",
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_stretch_panel_opens_under_its_button_inside_the_window() {
        // Under the button where there is room.
        assert_eq!(panel_left(400.0, PANEL, 1400.0), 400.0);
        // Moved left where the window ends.
        assert_eq!(panel_left(1300.0, PANEL, 1400.0), 1400.0 - PANEL - GAP);
        // A window narrower than the panel keeps the panel's left edge in
        // view.
        assert_eq!(panel_left(100.0, PANEL, 200.0), GAP);
    }
}
