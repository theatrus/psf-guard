//! The color picker a layer's swatch opens: a field of hues across and
//! saturations up, at the layer's brightness.
//!
//! A layer's color is in Rec. 2020, which holds more saturated colors than
//! most screens and files show. Settings › Colors › Picker sets the colors
//! the field offers ([`ColorRange`]): by default only those inside the
//! picture's Color space, its hues and saturations read in that space, so
//! full saturation is the space's edge; or all of Rec. 2020. The hue and
//! saturation sliders read colors the same way. The picker checks a color
//! against two gamuts:
//!
//! - the picture's **Color space**, set under Export, which its PNG and
//!   JPEG files are saved in. A color outside it is out of gamut: the field
//!   hatches those colors and a solid line marks the gamut's edge.
//! - the screen's: sRGB, or Display P3 on a wide-gamut screen. Where the
//!   screen shows less than the picture's Color space, a dotted line marks
//!   its edge.
//!
//! The canvas and every export bring each finished pixel into gamut,
//! desaturating it toward the gray of its own luminance. **Fit output**
//! and **Fit screen** give a layer the color its pixels are shown in when it lights
//! them alone. A layer's color is one part of each pixel's mix, though:
//! the color brought inside gains some of the other primaries, and red,
//! green and blue layers no longer add up to white, so pixels the layer
//! shares with others shift too. A primary out of gamut often leaves every
//! pixel of the picture inside; **Gamut** in the top bar marks the
//! pixels that are not.

use super::panes::{swatch, CONTROL, PANE, QUIET, SELECTED, TEXT, WARNING};
use super::{Drag, Studio};
use crate::studio_model::layer_color::{color_from_tone_in, hue_shown, hue_to_a_tenth, tone_in};
use crate::studio_model::{layer_name, outside_gamut, within_gamut, LayerSource};
use gpui::{canvas, div, prelude::*, px, rgb, AnyElement, Context, Pixels, Point, Window};
pub(super) use psf_studio_core::color::space_name;
use seiza_compose::space::{OutputSpace, WorkingSpace};
use uuid::Uuid;

/// The field's size in pixels.
const WIDTH: f32 = 240.0;
const HEIGHT: f32 = 120.0;
/// The side of one cell of the field, in pixels.
const CELL: f32 = 4.0;
/// Room for the whole picker, in pixels down the window.
const TALL: f32 = 290.0;

/// The output space with `space`'s primaries.
pub(super) fn output_space(space: WorkingSpace) -> OutputSpace {
    match space {
        WorkingSpace::Srgb => OutputSpace::Srgb,
        WorkingSpace::DisplayP3 => OutputSpace::DisplayP3,
        WorkingSpace::Rec2020 => OutputSpace::Rec2020,
    }
}

/// For each column of the field, whose hues and saturations are read in
/// `field`, the lowest saturation, from 0 to 1, at which that hue leaves
/// `space`: more than 1 when the whole column is inside.
fn edges(space: OutputSpace, field: OutputSpace) -> Vec<f32> {
    let columns = (WIDTH / CELL) as usize;
    let color = |hue: f32, saturation: f32| color_from_tone_in(hue, saturation, 1.0, field);
    (0..columns)
        .map(|column| {
            let hue = (column as f32 + 0.5) / columns as f32 * 360.0;
            if !outside_gamut(color(hue, 1.0), space) {
                return 1.5;
            }
            let (mut inside, mut outside) = (0.0_f32, 1.0_f32);
            for _ in 0..16 {
                let middle = (inside + outside) / 2.0;
                if outside_gamut(color(hue, middle), space) {
                    outside = middle;
                } else {
                    inside = middle;
                }
            }
            outside
        })
        .collect()
}

/// Which gamuts a color is out of.
#[derive(Clone, Copy)]
pub(super) struct GamutCheck {
    /// The picture's Color space.
    pub output: OutputSpace,
    pub out_of_output: bool,
    /// The screen's space.
    pub screen: OutputSpace,
    pub out_of_screen: bool,
}

impl GamutCheck {
    /// The short note beside a swatch, when the color is out of a gamut.
    pub fn note(self) -> Option<&'static str> {
        if self.out_of_output {
            Some("Out of gamut")
        } else if self.out_of_screen {
            Some("Off screen")
        } else {
            None
        }
    }
}

impl Studio {
    /// The space the picker's field and the hue and saturation sliders read
    /// colors in, as Settings › Colors › Picker sets it.
    pub(super) fn picker_space(&self) -> OutputSpace {
        self.canvas_settings
            .picker_colors
            .space(self.document.output_space())
    }

    /// A layer's color as hue in degrees, saturation and brightest
    /// component, read in [`Self::picker_space`].
    pub(super) fn layer_tone(&self, color: [f32; 3]) -> (f32, f32, f32) {
        tone_in(color, self.picker_space())
    }

    /// The layer's color of this hue, saturation and brightest component,
    /// read in [`Self::picker_space`].
    pub(super) fn tone_color(&self, hue: f32, saturation: f32, value: f32) -> [f32; 3] {
        color_from_tone_in(hue, saturation, value, self.picker_space())
    }

    /// The space the canvas's screen shows: the space the canvas maps the
    /// picture into, sRGB until the canvas has drawn.
    pub(super) fn screen_space(&self) -> OutputSpace {
        output_space(
            self.canvas
                .read(|shared| shared.readout.display_space)
                .unwrap_or(WorkingSpace::Srgb),
        )
    }

    /// Marks the pixels out of gamut on the canvas, or stops: the picture's
    /// Color space is the gamut checked, beside the screen's. Clipping and
    /// HDR range go off, as the canvas marks one thing at a time.
    pub(super) fn toggle_gamut(&mut self) {
        let output = self.document.output_space();
        self.canvas.edit(|canvas| {
            canvas.show_gamut = match canvas.show_gamut {
                Some(_) => None,
                None => Some(output),
            };
            canvas.show_clipping = false;
            canvas.show_hdr_range = false;
        });
    }

    /// Keeps the canvas's gamut marks on the picture's Color space when it
    /// changes.
    pub(super) fn follow_output_space(&mut self) {
        let output = self.document.output_space();
        if self.canvas.read(|shared| {
            shared
                .canvas
                .show_gamut
                .is_some_and(|space| space != output)
        }) {
            self.canvas.edit(|canvas| canvas.show_gamut = Some(output));
        }
    }

    /// Which gamuts `color`, a layer's color, is out of.
    pub(super) fn gamut_check(&self, color: [f32; 3]) -> GamutCheck {
        let (output, screen) = (self.document.output_space(), self.screen_space());
        GamutCheck {
            output,
            out_of_output: outside_gamut(color, output),
            screen,
            out_of_screen: outside_gamut(color, screen),
        }
    }

    /// Opens the picker for layer `id` at window point `at`, or closes it
    /// with no layer.
    pub(super) fn open_color_picker(&mut self, layer: Option<(Uuid, Point<Pixels>)>) {
        self.color_picker = layer;
        self.layer_menu = None;
        self.step_menu = None;
    }

    /// The hue, in degrees, and the saturation at window point `position`
    /// in the field as it was last drawn.
    fn field_tone(&self, position: Point<Pixels>) -> Option<(f32, f32)> {
        let bounds = self.color_field_bounds.get();
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        (width > 0.0 && height > 0.0).then(|| {
            let across = (f32::from(position.x - bounds.origin.x) / width).clamp(0.0, 1.0);
            let up = 1.0 - (f32::from(position.y - bounds.origin.y) / height).clamp(0.0, 1.0);
            (hue_to_a_tenth(across * 359.9), up)
        })
    }

    /// A press or a drag on the field at `position`: layer `id` takes the
    /// hue and saturation there. One drag is one step of Undo.
    pub(super) fn color_field_moved(&mut self, id: Uuid, position: Point<Pixels>) {
        let Some((hue, saturation)) = self.field_tone(position) else {
            return;
        };
        self.edit_continues(("color field", self.color_press));
        self.set_layer_tone(id, hue, saturation);
        self.refresh_canvas();
    }

    /// Moves layer `id`'s color inside `space` as a screen in that space
    /// shows it ([`within_gamut`]): desaturated toward its own luminance.
    pub(super) fn bring_color_inside(&mut self, id: Uuid, space: OutputSpace) {
        let Some(layer) = self.document.layer_mut(id) else {
            return;
        };
        let Some(color) = layer.color else {
            return;
        };
        let inside = within_gamut(color, space);
        layer.color = Some(inside);
        if let LayerSource::Band { band } = &layer.source {
            layer.name = layer_name(band, inside, layer.blend);
        }
    }

    /// What the picker reports of layer `id`'s color, for the control
    /// socket.
    pub(super) fn color_report(&self, id: Uuid) -> Option<serde_json::Value> {
        let color = self.layer(id)?.color?;
        let (hue, saturation, _) = self.layer_tone(color);
        let check = self.gamut_check(color);
        Some(serde_json::json!({
            "hue": hue,
            "saturation": saturation,
            "picker": self.canvas_settings.picker_colors.as_word(),
            "output": space_name(check.output),
            "out_of_gamut": check.out_of_output,
            "screen": space_name(check.screen),
            "out_of_screen_gamut": check.out_of_screen,
        }))
    }

    /// The picker, at the point it was opened from, over a backdrop that
    /// closes it on a click.
    pub(super) fn color_picker_popup(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (id, at) = self.color_picker?;
        let layer = self.layer(id)?;
        let color = layer.color?;
        let (hue, saturation, _) = self.layer_tone(color);
        let hue = if saturation > 0.0 {
            hue
        } else {
            self.gray_hues.get(&id).copied().unwrap_or(hue)
        };
        let check = self.gamut_check(color);
        let field_space = self.picker_space();
        let output_edges = edges(check.output, field_space);
        let screen_edges = edges(check.screen, field_space);
        // The screen's edge is drawn only where the screen shows less than
        // the picture's Color space.
        let screen_marked = output_edges
            .iter()
            .zip(&screen_edges)
            .any(|(output, screen)| screen + 1e-3 < *output);
        let bounds = self.color_field_bounds.clone();
        let held = matches!(self.drag, Some(Drag::ColorField(_)));
        let field = canvas(
            move |measured, _, _| bounds.set(measured),
            move |bounds, (), window, _| {
                let quad = |x: f32, y: f32, w: f32, h: f32, color: gpui::Rgba| {
                    gpui::fill(
                        gpui::Bounds::new(
                            gpui::point(bounds.origin.x + px(x), bounds.origin.y + px(y)),
                            gpui::size(px(w), px(h)),
                        ),
                        color,
                    )
                };
                let columns = (WIDTH / CELL) as usize;
                let rows = (HEIGHT / CELL) as usize;
                for column in 0..columns {
                    let cell_hue = (column as f32 + 0.5) / columns as f32 * 360.0;
                    let edge = output_edges[column];
                    for row in 0..rows {
                        let up = 1.0 - (row as f32 + 0.5) / rows as f32;
                        let cell = color_from_tone_in(cell_hue, up, 1.0, field_space);
                        let (x, y) = (column as f32 * CELL, row as f32 * CELL);
                        window.paint_quad(quad(x, y, CELL, CELL, swatch(cell, 1.0)));
                        // Hatched: out of the picture's gamut.
                        if up >= edge && (column + row) % 2 == 0 {
                            window.paint_quad(quad(x, y, CELL, CELL, gpui::rgba(0x00000070)));
                        }
                    }
                    // The gamut's edge: a solid line.
                    if edge <= 1.0 {
                        let y = (1.0 - edge) * HEIGHT;
                        window.paint_quad(quad(
                            column as f32 * CELL,
                            y - 0.5,
                            CELL,
                            1.0,
                            gpui::rgba(0xffffffd0),
                        ));
                    }
                    // The screen's edge: a dotted line.
                    let screen_edge = screen_edges[column];
                    if screen_marked && screen_edge <= 1.0 && column % 2 == 0 {
                        let y = (1.0 - screen_edge) * HEIGHT;
                        window.paint_quad(quad(
                            column as f32 * CELL,
                            y - 1.0,
                            2.0,
                            2.0,
                            gpui::rgba(0x000000e0),
                        ));
                    }
                }
                // The layer's color, kept inside the field.
                let size = if held { 11.0 } else { 9.0 };
                let x = (hue / 360.0 * WIDTH).clamp(size / 2.0, WIDTH - size / 2.0);
                let y = ((1.0 - saturation) * HEIGHT).clamp(size / 2.0, HEIGHT - size / 2.0);
                window.paint_quad(
                    quad(
                        x - size / 2.0,
                        y - size / 2.0,
                        size,
                        size,
                        swatch(color, 1.0),
                    )
                    .border_widths(2.0)
                    .border_color(rgb(TEXT)),
                );
            },
        )
        .size_full();
        // One line per gamut: its name and whether the color is in it.
        let status = |label: &'static str, space: OutputSpace, out: bool| {
            div()
                .flex()
                .gap_2()
                .child(div().w(px(52.0)).text_color(rgb(QUIET)).child(label))
                .child(div().flex_1().child(space_name(space)))
                .child(
                    div()
                        .px_1()
                        .rounded_sm()
                        .when(out, |chip| chip.bg(rgb(WARNING)))
                        .child(if out { "Out of gamut" } else { "In gamut" }),
                )
        };
        // The picker opens to the left of the press, as the inspector is at
        // the window's right edge.
        let left = (f32::from(at.x) - WIDTH - 24.0).max(8.0);
        // And higher than the press near the window's bottom edge, so its
        // buttons stay inside the window.
        let lowest = f32::from(window.viewport_size().height) - TALL;
        let top = f32::from(at.y).min(lowest).max(8.0);
        let picker = div()
            .id("color-picker")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(WIDTH + 16.0))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .bg(rgb(PANE))
            .border_1()
            .border_color(rgb(CONTROL))
            .shadow_lg()
            .text_xs()
            .text_color(rgb(TEXT))
            .role(gpui::Role::Dialog)
            .aria_label(format!("{}: color", layer.name))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(16.0))
                            .h(px(16.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(QUIET))
                            .bg(swatch(color, 1.0)),
                    )
                    .child(format!(
                        "Hue {}°, saturation {:.0}%",
                        hue_shown(hue),
                        saturation * 100.0
                    )),
            )
            .child(
                div()
                    .id("color-field")
                    .w(px(WIDTH))
                    .h(px(HEIGHT))
                    .cursor_crosshair()
                    .role(gpui::Role::Slider)
                    .aria_label("Hue across, saturation up")
                    .child(field)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            this.color_press += 1;
                            this.drag = Some(Drag::ColorField(id));
                            this.color_field_moved(id, event.position);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(div().text_color(rgb(QUIET)).child(if screen_marked {
                "Hatched: out · Dotted: screen"
            } else {
                "Hatched: out"
            }))
            .child(status("Output", check.output, check.out_of_output))
            .child(status("Screen", check.screen, check.out_of_screen))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .pt_1()
                    .when(check.out_of_output, |row| {
                        let output = check.output;
                        row.child(Self::act(
                            "Fit output",
                            "color-into-output",
                            false,
                            cx,
                            move |this| this.bring_color_inside(id, output),
                        ))
                    })
                    .when(!check.out_of_output && check.out_of_screen, |row| {
                        let screen = check.screen;
                        row.child(Self::act(
                            "Fit screen",
                            "color-into-screen",
                            false,
                            cx,
                            move |this| this.bring_color_inside(id, screen),
                        ))
                    })
                    .child(div().flex_1())
                    .child(
                        Self::button("Done", "color-done", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.color_picker = None;
                                cx.stop_propagation();
                                cx.notify();
                            },
                        )),
                    ),
            );
        Some(
            div()
                .id("color-picker-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.color_picker = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(picker)
                .into_any_element(),
        )
    }

    /// The swatch beside a layer's Color heading, which opens the picker.
    pub(super) fn color_swatch_button(
        &self,
        id: Uuid,
        color: [f32; 3],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let note = self.gamut_check(color).note();
        div()
            .id("layer-color-swatch")
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .bg(rgb(CONTROL))
            .hover(|button| button.bg(rgb(SELECTED)))
            .role(gpui::Role::Button)
            .aria_label("Pick color")
            .child(
                div()
                    .w(px(28.0))
                    .h(px(14.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(QUIET))
                    .bg(swatch(color, 1.0)),
            )
            .child("Pick color")
            .children(note.map(|note| {
                div()
                    .px_1()
                    .rounded_sm()
                    .text_xs()
                    .bg(rgb(WARNING))
                    .child(note)
            }))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                this.open_color_picker(Some((id, event.position())));
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }
}
