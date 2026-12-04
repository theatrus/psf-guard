//! Highlights: ellipses a person draws on the canvas to point at part of the
//! picture, for an assistant that drives Studio through its control channel
//! to read. An assistant may add highlights too, to point something out.
//! The control channel is built on macOS only, so what only it calls is
//! unused elsewhere.
//!
//! A highlight is a note about the picture, not part of it: it is kept for
//! the window, not in the document, changes no pixel, and is not undone or
//! saved. Opening another picture removes every highlight. Every pane
//! outlines each highlight in yellow over a dark line, with its number,
//! whichever tool is in hand. The window draws the outlines over the canvas,
//! so they stand out on a picture of any color and are not part of what the
//! canvas itself draws.
//! With the Highlight tool, press at a highlight's centre and drag out to
//! set its width and height.

use super::Studio;
use crate::studio_model::turned;
use gpui::{div, prelude::*, px, AnyElement, Context};
use serde_json::{json, Value};

/// How many straight pieces a highlight's outline is drawn with.
const OUTLINE_PIECES: usize = 64;

/// The smallest radius, in document pixels, that makes a highlight; a click
/// with no drag makes none.
const SMALLEST_RADIUS: f64 = 4.0;

/// The most highlights a window keeps. One more replaces the oldest.
const MOST: usize = 16;

/// The most dots one outline is drawn with in one pane.
const MOST_DOTS: usize = 720;

/// The color of a highlight's outline and of its number's ground.
pub(super) const MARK: u32 = 0xffd60a;

/// The color under the outline and of the number, so both read on a bright
/// part of the picture too.
pub(super) const MARK_EDGE: u32 = 0x101010;

/// A highlight as one pane shows it: the dots of its outline that are in
/// the pane, and its number with where the number goes, all in window
/// points from the canvas's corner. A highlight being drawn has no number.
pub(super) struct Mark {
    pub(super) outline: Vec<[f32; 2]>,
    pub(super) label: Option<(usize, [f32; 2])>,
}

/// Who drew a highlight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum By {
    /// A person, with the Highlight tool.
    Person,
    /// An assistant, through the control channel.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Assistant,
}

/// An ellipse over part of the picture, in document pixels.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Highlight {
    pub(super) center: [f64; 2],
    pub(super) radii: [f64; 2],
    pub(super) by: By,
    /// What an assistant said the highlight shows, if it said.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) note: Option<String>,
}

impl Highlight {
    /// The ellipse centred at `center` that reaches `edge`. A drag too short
    /// to see makes none, and a drag along one axis makes a narrow ellipse
    /// rather than a line.
    pub(super) fn drawn(center: [f64; 2], edge: [f64; 2], by: By) -> Option<Self> {
        let radii = [(edge[0] - center[0]).abs(), (edge[1] - center[1]).abs()];
        if radii[0].max(radii[1]) < SMALLEST_RADIUS {
            return None;
        }
        Some(Self {
            center,
            radii: [radii[0].max(radii[1] * 0.1), radii[1].max(radii[0] * 0.1)],
            by,
            note: None,
        })
    }

    /// The document point of the outline `share` of the way round, from
    /// the right end and through the bottom.
    fn point(&self, share: f64) -> [f64; 2] {
        let angle = share * std::f64::consts::TAU;
        [
            self.center[0] + self.radii[0] * angle.cos(),
            self.center[1] + self.radii[1] * angle.sin(),
        ]
    }

    /// The highlight for an assistant: its number from 1, its centre, and
    /// the rectangle around it, kept inside a picture `width` by `height`,
    /// as `sample` takes a region.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn report(&self, number: usize, width: u32, height: u32) -> Value {
        let (width, height) = (f64::from(width), f64::from(height));
        let left = (self.center[0] - self.radii[0]).clamp(0.0, width);
        let top = (self.center[1] - self.radii[1]).clamp(0.0, height);
        let right = (self.center[0] + self.radii[0]).clamp(0.0, width);
        let bottom = (self.center[1] + self.radii[1]).clamp(0.0, height);
        json!({
            "number": number,
            "by": match self.by {
                By::Person => "person",
                By::Assistant => "assistant",
            },
            "note": self.note,
            "center": [self.center[0].round(), self.center[1].round()],
            "x": left.round(),
            "y": top.round(),
            "width": (right - left).round(),
            "height": (bottom - top).round(),
        })
    }
}

impl Studio {
    /// Keeps a highlight. Past the most a window keeps, the oldest goes.
    pub(super) fn add_highlight(&mut self, highlight: Highlight) {
        if self.highlights.len() >= MOST {
            self.highlights.remove(0);
        }
        self.highlights.push(highlight);
    }

    /// Every highlight as each pane shows it, with the one being drawn,
    /// for the window to draw over the canvas.
    pub(super) fn highlight_marks(&self) -> Vec<Mark> {
        let scale = f64::from(self.scale_factor.max(1.0));
        let drawing = self
            .highlight_from
            .zip(self.highlight_edge)
            .and_then(|(center, edge)| Highlight::drawn(center, edge, By::Person));
        self.canvas.read(|shared| {
            let canvas = &shared.canvas;
            let mut marks = Vec::new();
            for index in 0..canvas.scenes.len() {
                let (whole, part) = canvas.pane_rects(index);
                let middle = [
                    f64::from(whole[0]) + f64::from(whole[2]) / 2.0,
                    f64::from(whole[1]) + f64::from(whole[3]) / 2.0,
                ];
                // A document point in window points from the canvas's
                // corner, the other way round from `document_at`.
                let on_canvas = |at: [f64; 2]| {
                    let across = turned(
                        [
                            (at[0] - canvas.view.center[0]) * canvas.view.zoom,
                            (at[1] - canvas.view.center[1]) * canvas.view.zoom,
                        ],
                        canvas.turn,
                    );
                    [
                        ((middle[0] + across[0]) / scale) as f32,
                        ((middle[1] + across[1]) / scale) as f32,
                    ]
                };
                let clip = part.map(|edge| (f64::from(edge) / scale) as f32);
                let numbered = self
                    .highlights
                    .iter()
                    .enumerate()
                    .map(|(at, each)| (Some(at + 1), each));
                for (number, highlight) in numbered.chain(drawing.iter().map(|each| (None, each))) {
                    // A dot about every two points along the outline.
                    let longest =
                        highlight.radii[0].max(highlight.radii[1]) * canvas.view.zoom / scale;
                    let dots = ((longest * std::f64::consts::TAU / 2.0) as usize)
                        .clamp(OUTLINE_PIECES, MOST_DOTS);
                    let outline: Vec<[f32; 2]> = (0..dots)
                        .map(|dot| on_canvas(highlight.point(dot as f64 / dots as f64)))
                        .filter(|at| {
                            at[0] >= clip[0]
                                && at[0] < clip[0] + clip[2]
                                && at[1] >= clip[1]
                                && at[1] < clip[1] + clip[3]
                        })
                        .collect();
                    if outline.is_empty() {
                        continue;
                    }
                    // The number sits at the top of the outline.
                    let top = on_canvas(highlight.point(0.75));
                    let label = number.filter(|_| {
                        top[0] >= clip[0]
                            && top[0] < clip[0] + clip[2]
                            && top[1] >= clip[1]
                            && top[1] < clip[1] + clip[3]
                    });
                    marks.push(Mark {
                        outline,
                        label: label.map(|number| (number, top)),
                    });
                }
            }
            marks
        })
    }

    /// The highlights' numbers, each at the top of its outline.
    pub(super) fn highlight_labels(marks: &[Mark]) -> Vec<AnyElement> {
        marks
            .iter()
            .filter_map(|mark| mark.label)
            .map(|(number, at)| {
                div()
                    .absolute()
                    .left(px(at[0] - 8.0))
                    .top(px((at[1] - 20.0).max(0.0)))
                    .min_w(px(16.0))
                    .h(px(16.0))
                    .px_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .bg(gpui::rgb(MARK))
                    .text_color(gpui::rgb(MARK_EDGE))
                    .text_xs()
                    .child(number.to_string())
                    .into_any_element()
            })
            .collect()
    }

    /// The highlights for an assistant, in the order they were drawn, with
    /// the size of the picture their pixels are of.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_highlights(&self) -> Value {
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        let highlights: Vec<Value> = self
            .highlights
            .iter()
            .enumerate()
            .map(|(at, highlight)| highlight.report(at + 1, width, height))
            .collect();
        json!({ "picture": [width, height], "highlights": highlights })
    }

    /// Adds a highlight an assistant asked for: the ellipse inside the
    /// rectangle at `x`, `y`, `width` by `height`, in document pixels.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_highlight(&mut self, params: &Value) -> Result<Value, String> {
        let number = |name: &str| {
            params[name]
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| format!("highlight needs `{name}`, a number in picture pixels"))
        };
        let (x, y, width, height) = (
            number("x")?,
            number("y")?,
            number("width")?,
            number("height")?,
        );
        if width.min(height) < 2.0 * SMALLEST_RADIUS {
            return Err(format!(
                "a highlight is at least {} pixels wide and high",
                2.0 * SMALLEST_RADIUS
            ));
        }
        self.add_highlight(Highlight {
            center: [x + width / 2.0, y + height / 2.0],
            radii: [width / 2.0, height / 2.0],
            by: By::Assistant,
            note: params["note"].as_str().map(str::to_string),
        });
        self.refresh_canvas();
        Ok(self.control_highlights())
    }

    /// Removes the highlight `number` (from 1), or every highlight when no
    /// number is given.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_clear_highlights(&mut self, params: &Value) -> Result<Value, String> {
        match params["number"].as_u64() {
            Some(number) if number >= 1 && number as usize <= self.highlights.len() => {
                self.highlights.remove(number as usize - 1);
            }
            Some(number) => return Err(format!("there is no highlight {number}")),
            None => self.highlights.clear(),
        }
        self.refresh_canvas();
        Ok(self.control_highlights())
    }

    /// The Highlight tool's settings in the bar above the canvas: how many
    /// highlights there are, and buttons to remove them.
    pub(super) fn highlight_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = self.highlights.len();
        let words = match count {
            0 => "No highlights".to_string(),
            1 => "1 highlight".to_string(),
            more => format!("{more} highlights"),
        };
        let mut settings = vec![Self::note(words).into_any_element()];
        if count > 0 {
            settings.push(
                Self::act("Remove last", "highlight-remove-last", false, cx, |this| {
                    this.highlights.pop();
                })
                .into_any_element(),
            );
            settings.push(
                Self::act("Remove all", "highlight-remove-all", false, cx, |this| {
                    this.highlights.clear();
                })
                .into_any_element(),
            );
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_makes_an_ellipse_and_a_click_makes_none() {
        assert_eq!(
            Highlight::drawn([100.0, 100.0], [102.0, 101.0], By::Person),
            None
        );
        let drawn = Highlight::drawn([100.0, 50.0], [140.0, 30.0], By::Person).unwrap();
        assert_eq!(drawn.radii, [40.0, 20.0]);
        // A drag along one axis still has some height.
        let flat = Highlight::drawn([100.0, 50.0], [200.0, 50.0], By::Person).unwrap();
        assert_eq!(flat.radii, [100.0, 10.0]);
        // The outline starts at the right end and is at the top three
        // quarters of the way round.
        assert_eq!(drawn.point(0.0), [140.0, 50.0]);
        let top = drawn.point(0.75);
        assert!((top[0] - 100.0).abs() < 1e-9 && (top[1] - 30.0).abs() < 1e-9);
    }

    #[test]
    fn a_report_is_a_rectangle_inside_the_picture() {
        let highlight = Highlight {
            center: [20.0, 480.0],
            radii: [50.0, 40.0],
            by: By::Person,
            note: None,
        };
        let report = highlight.report(2, 1000, 500);
        assert_eq!(report["number"], 2);
        assert_eq!(report["by"], "person");
        assert_eq!(report["center"], json!([20.0, 480.0]));
        // Cut at the picture's left and bottom edges.
        assert_eq!(report["x"], 0.0);
        assert_eq!(report["y"], 440.0);
        assert_eq!(report["width"], 70.0);
        assert_eq!(report["height"], 60.0);
    }
}
