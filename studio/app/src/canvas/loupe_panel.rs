//! The loupe as it is drawn: the enlarged pixels, with the pixel's values
//! beside them, and the loupe's numbers in a table beneath.
//!
//! Everything lines up on one grid. The table has a column of labels and
//! [`COLUMNS`] columns of numbers, each number at the right end of its
//! column, in digits of one width. Warnings are last, so one that comes or
//! goes moves nothing above it.

use super::color_picker::space_name;
use super::loupe::{
    hue_and_saturation, swatch, LoupePixels, CLIPPED_BLACK, CLIPPED_WHITE, LOUPE_PIXELS,
};
use super::panes::{PANE, QUIET, TEXT};
use super::signal_noise::{ratio_words, sample_words};
use super::Studio;
use crate::histogram::{clipping, Clipping, CLIPPED};
use crate::studio_model::layer_color::hue_shown;
use gpui::{div, prelude::*, px, rgb, AnyElement, FontFeatures};
use psf_studio_scene::pixel_color::cie;
use seiza_compose::space::OutputSpace;
use std::sync::Arc;

/// The width and height each pixel is drawn at.
const CELL: f32 = 12.0;
/// How far from the pointer the loupe is drawn.
const AWAY: f32 = 18.0;
/// The room inside the panel's edge, its border included.
const PADDING: f32 = 9.0;
/// The room between the pixels and the values beside them.
const GUTTER: f32 = 12.0;
/// The width of the values beside the pixels.
const SIDE: f32 = 150.0;
/// The height of a line.
const LINE: f32 = 16.0;
/// The room between two parts of the panel, with a thin line across its
/// middle.
const GAP: f32 = 13.0;
/// The table's columns of numbers, and the width of each.
const COLUMNS: usize = 3;
const COLUMN: f32 = 64.0;
/// The line between two parts.
const RULE: u32 = 0x3a3f47;
/// The color of a pixel the picture's Color space lacks, as the Gamut view
/// marks it.
const OUT_OF_OUTPUT: u32 = 0x26ff59;
/// The color of a pixel the screen lacks, as the Gamut view marks it.
const OUT_OF_SCREEN: u32 = 0xffd91a;

/// One line of the table.
struct Row {
    label: String,
    cells: [String; COLUMNS],
    /// Whether it heads the lines beneath it.
    heads: bool,
}

impl Row {
    fn head(label: &str, cells: [&str; COLUMNS]) -> Self {
        Self {
            label: label.to_string(),
            cells: cells.map(String::from),
            heads: true,
        }
    }

    fn of(label: impl Into<String>, cells: [String; COLUMNS]) -> Self {
        Self {
            label: label.into(),
            cells,
            heads: false,
        }
    }

    fn draw(self) -> gpui::Div {
        let color = if self.heads { QUIET } else { TEXT };
        div()
            .h(px(LINE))
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(QUIET))
                    .child(self.label),
            )
            .children(self.cells.map(|cell| {
                div()
                    .flex_none()
                    .w(px(COLUMN))
                    .flex()
                    .justify_end()
                    .text_color(rgb(color))
                    .child(cell)
            }))
    }
}

/// A label with its value at the other end of the line.
fn value_line(label: &'static str, value: String, color: u32) -> gpui::Div {
    div()
        .h(px(LINE))
        .flex()
        .justify_between()
        .child(div().text_color(rgb(QUIET)).child(label))
        .child(div().text_color(rgb(color)).child(value))
}

/// A part of the panel beneath the first: `lines` under a thin line.
fn part(lines: Vec<gpui::Div>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(GAP))
                .flex()
                .items_center()
                .child(div().w_full().h(px(1.0)).bg(rgb(RULE))),
        )
        .children(lines)
}

/// The height of parts with these numbers of lines.
fn height_of(parts: impl IntoIterator<Item = usize>) -> f32 {
    parts
        .into_iter()
        .map(|lines| GAP + LINE * lines as f32)
        .sum()
}

impl Studio {
    /// The table of the loupe's numbers, a part at a time: the pixel's
    /// color, its brightness with that of the pixels around it, and each
    /// stack's value and signal to noise.
    fn loupe_table(&self, pixels: &LoupePixels) -> Vec<Vec<Row>> {
        let none = || "–".to_string();
        let blank = String::new;
        let pointed = pixels.pointed();
        let tone = pointed.and_then(hue_and_saturation);
        let cie = pointed.and_then(cie);
        let color = vec![
            Row::of(
                "Hue, saturation",
                [
                    blank(),
                    tone.map_or_else(none, |(hue, _)| format!("{}°", hue_shown(hue))),
                    tone.map_or_else(none, |(_, saturation)| {
                        format!("{:.0}%", saturation * 100.0)
                    }),
                ],
            ),
            Row::of(
                "CIE x, y, Y",
                cie.map_or_else(
                    || [none(), none(), none()],
                    |cie| [cie.xy[0], cie.xy[1], cie.luminance].map(|value| format!("{value:.4}")),
                ),
            ),
            Row::of(
                "CIE L*, a*, b*",
                cie.map_or_else(
                    || [none(), none(), none()],
                    |cie| cie.lab.map(|value| format!("{value:.1}")),
                ),
            ),
        ];
        let spread = pixels.spread();
        let light = |value: Option<f32>| value.map_or_else(none, |value| format!("{value:.4}"));
        let brightness = vec![
            Row::head("", ["Pixel", "Average", "Spread"]),
            Row::of(
                "Brightness",
                [
                    light(pointed.map(|pixel| crate::canvas::WORKING_SPACE.luma(pixel))),
                    light(spread.map(|(mean, _)| mean)),
                    light(spread.map(|(_, spread)| spread)),
                ],
            ),
        ];
        let mut stacks = Vec::new();
        if !pixels.stacks.is_empty() {
            stacks.push(Row::head("Stack", ["Value", "SNR", "Avg. SNR"]));
        } else if self.measuring_noise() {
            stacks.push(Row::head("Measuring…", [""; COLUMNS]));
        } else if self.stack_noise().is_none_or(<[_]>::is_empty) {
            stacks.push(Row::head("No stacks", [""; COLUMNS]));
        }
        stacks.extend(pixels.stacks.iter().map(|square| {
            let [sample, mean] = pixels.stack_samples(square);
            let ratio = |sample: Option<f32>| {
                sample.map_or_else(none, |sample| {
                    ratio_words(square.stack.measured.ratio(sample))
                })
            };
            Row::of(
                self.document.input_label(&square.stack.input),
                [
                    sample.map_or_else(none, sample_words),
                    ratio(sample),
                    ratio(mean),
                ],
            )
        }));
        [color, brightness, stacks]
            .into_iter()
            .filter(|rows| !rows.is_empty())
            .collect()
    }

    /// What the loupe warns of at the pixel under the pointer, each with
    /// its color: clipping, and a color `output`, the picture's Color
    /// space, or `screen` lacks.
    fn loupe_warnings(
        pixels: &LoupePixels,
        output: OutputSpace,
        screen: OutputSpace,
    ) -> Vec<(String, u32)> {
        let Some(pixel) = pixels.pointed() else {
            return Vec::new();
        };
        let mut warnings = Vec::new();
        match clipping(pixel, pixels.peak) {
            Some(Clipping::White) => warnings.push(("Clipped to white".into(), CLIPPED_WHITE)),
            Some(Clipping::Black) => warnings.push(("Clipped to black".into(), CLIPPED_BLACK)),
            None if pixel.iter().any(|channel| *channel > 1.0) => {
                warnings.push(("Above SDR white".into(), QUIET));
            }
            None => {}
        }
        let past = |space| Some((pixels.past(pixel, space)? * 100.0).ceil());
        if let Some(past) = past(output) {
            warnings.push((
                format!("Out of {} by {past:.0}%", space_name(output)),
                OUT_OF_OUTPUT,
            ));
        }
        // A screen in the picture's Color space lacks the same colors.
        if let Some(past) = past(screen).filter(|_| screen != output) {
            warnings.push((format!("Out of screen by {past:.0}%"), OUT_OF_SCREEN));
        }
        warnings
    }

    /// The enlarged pixels, the one under the pointer outlined, and each
    /// that is clipped or out of gamut in its color.
    fn loupe_square(pixels: &LoupePixels, output: OutputSpace, screen: OutputSpace) -> gpui::Div {
        let rows = (0..pixels.size).map(|row| {
            div().flex().children((0..pixels.size).map(|column| {
                let place = [pixels.origin[0] + column, pixels.origin[1] + row];
                let value = pixels.at(place[0], place[1]);
                let pointed = place == pixels.request.pixel;
                let edge = match value.and_then(|value| clipping(value, pixels.peak)) {
                    Some(Clipping::White) => Some(CLIPPED_WHITE),
                    Some(Clipping::Black) => Some(CLIPPED_BLACK),
                    None if pointed => Some(TEXT),
                    None => value.and_then(|value| {
                        if pixels.past(value, output).is_some() {
                            Some(OUT_OF_OUTPUT)
                        } else {
                            pixels.past(value, screen).map(|_| OUT_OF_SCREEN)
                        }
                    }),
                };
                div()
                    .w(px(CELL))
                    .h(px(CELL))
                    .bg(rgb(value.map_or(PANE, swatch)))
                    .when_some(edge, |cell, edge| {
                        cell.border_color(rgb(edge))
                            .when(pointed, |cell| cell.border_2())
                            .when(!pointed, |cell| cell.border_1())
                    })
            }))
        });
        div().flex_none().flex().flex_col().children(rows)
    }

    /// The values beside the enlarged pixels: the pixel's place and color
    /// at the top, and at the foot how many of the pixels are clipped or
    /// out of gamut.
    fn loupe_values(pixels: &LoupePixels, output: OutputSpace) -> gpui::Div {
        let [x, y] = pixels.request.pixel;
        let values = pixels.pointed().into_iter().flat_map(|pixel| {
            ["Red", "Green", "Blue"]
                .into_iter()
                .zip(pixel)
                .map(|(name, value)| {
                    let color = if value >= pixels.peak * (1.0 - CLIPPED) {
                        CLIPPED_WHITE
                    } else if value <= CLIPPED {
                        CLIPPED_BLACK
                    } else {
                        TEXT
                    };
                    value_line(name, format!("{value:.4}"), color)
                })
        });
        let (white, black) = pixels.clipped();
        let counts = [
            ("Clipped white", white, CLIPPED_WHITE),
            ("Clipped black", black, CLIPPED_BLACK),
            ("Out of gamut", pixels.out_of_gamut(output), OUT_OF_OUTPUT),
        ];
        div()
            .flex_1()
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(value_line("Position", format!("{x}, {y}"), TEXT))
                    .children(values),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(counts.map(|(label, count, color)| {
                        value_line(
                            label,
                            count.to_string(),
                            if count > 0 { color } else { QUIET },
                        )
                    })),
            )
    }

    /// The loupe, beside the pointer, or in the canvas's bottom left corner
    /// when the control socket set it.
    pub(super) fn loupe_panel(&self) -> Option<AnyElement> {
        if !self.loupe_on {
            return None;
        }
        let asked = self.canvas.read(|shared| shared.canvas.loupe)?;
        let pixels = self
            .canvas
            .read(|shared| shared.loupe.clone())
            .filter(|pixels| pixels.request.pane == asked.pane)?;
        let (output, screen) = (self.document.output_space(), self.screen_space());
        let table = if self.loupe_numbers {
            self.loupe_table(&pixels)
        } else {
            Vec::new()
        };
        let warnings = Self::loupe_warnings(&pixels, output, screen);
        // As wide and as tall as whole loupes are, for a picture smaller
        // than one too: its values need the room.
        let side = CELL * LOUPE_PIXELS as f32;
        let width = side + GUTTER + SIDE + 2.0 * PADDING;
        let lines = table
            .iter()
            .map(Vec::len)
            .chain((!warnings.is_empty()).then_some(warnings.len()));
        let height = side + height_of(lines) + 2.0 * PADDING;
        // Below and right of the pointer, or on its other side where the
        // canvas ends.
        let bounds = self.canvas_bounds.get();
        let (left, top) = match self.loupe_at {
            Some(at) => {
                let fits = |from: f32, length: f32, room: f32| {
                    if from + AWAY + length <= room {
                        from + AWAY
                    } else {
                        (from - AWAY - length).max(0.0)
                    }
                };
                (
                    fits(
                        f32::from(at.x - bounds.origin.x),
                        width,
                        f32::from(bounds.size.width),
                    ),
                    fits(
                        f32::from(at.y - bounds.origin.y),
                        height,
                        f32::from(bounds.size.height),
                    ),
                )
            }
            None => (6.0, (f32::from(bounds.size.height) - height - 6.0).max(0.0)),
        };
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .flex()
                .flex_col()
                .p(px(PADDING - 1.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(QUIET))
                .bg(gpui::rgba(0x16181cf0))
                .text_xs()
                .line_height(px(LINE))
                // Digits of one width, so a column's decimal points line up.
                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                .child(
                    div()
                        .h(px(side))
                        .flex()
                        .gap(px(GUTTER))
                        .child(
                            div()
                                .flex_none()
                                .w(px(side))
                                .child(Self::loupe_square(&pixels, output, screen)),
                        )
                        .child(Self::loupe_values(&pixels, output)),
                )
                .children(
                    table
                        .into_iter()
                        .map(|rows| part(rows.into_iter().map(Row::draw).collect())),
                )
                .when(!warnings.is_empty(), |panel| {
                    panel.child(part(
                        warnings
                            .into_iter()
                            .map(|(words, color)| {
                                div().h(px(LINE)).text_color(rgb(color)).child(words)
                            })
                            .collect(),
                    ))
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_as_wide_as_what_is_above_it() {
        // The labels keep room for the longest of them.
        let inside = CELL * LOUPE_PIXELS as f32 + GUTTER + SIDE;
        assert!(inside - COLUMN * COLUMNS as f32 >= 100.0);
        // The values fit beside the pixels: four lines above three.
        assert!(LINE * 7.0 <= CELL * LOUPE_PIXELS as f32);
        assert_eq!(height_of([2, 1]), 2.0 * GAP + 3.0 * LINE);
        assert_eq!(height_of([]), 0.0);
    }
}
