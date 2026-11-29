//! How a slider is dragged and typed into.
//!
//! - **A drag** moves the slider with the pointer. A slider whose value is
//!   shown to two decimals lands on values of two decimals, so what is
//!   shown is what is set.
//! - **A drag with Shift held** moves it a tenth as far as the pointer and
//!   lands on any value, so a setting near an end of its range can be
//!   placed finely. Pressing or letting go of Shift part way through a
//!   drag carries on from where the slider is.
//! - **A click on the number** of such a slider makes it a field: type a
//!   value with as many digits as wanted and press Return. Escape leaves
//!   the value as it was.
//!
//! A value with more than two decimals is shown with them, up to four.

use super::panes::{CONTROL, SELECTED};
use super::{SliderId, Studio};
use gpui::{div, prelude::*, px, rgb, Context, Pixels, SharedString};

/// How much slower a fine drag moves than the pointer.
const FINE: f32 = 0.1;
/// The decimals a drag lands on, and the most a value is shown with.
const DRAG_DECIMALS: i32 = 2;
const MOST_DECIMALS: usize = 4;

/// Where a drag of a slider was last anchored: the pointer there, the
/// slider's position there, and whether it was a fine drag.
#[derive(Clone, Copy, Debug)]
pub(super) struct Grab {
    x: Pixels,
    position: f32,
    fine: bool,
}

/// The range of a slider whose value is a number over a straight scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ValueRange {
    low: f64,
    high: f64,
}

/// `value` as a slider shows it: two decimals, or as many as it has up to
/// four. `signed` puts a plus before a value above zero.
pub(super) fn shown(value: f64, signed: bool) -> String {
    let mut text = format!("{value:.MOST_DECIMALS$}");
    while text.ends_with('0')
        && text
            .split('.')
            .nth(1)
            .is_some_and(|decimals| decimals.len() > 2)
    {
        text.pop();
    }
    if signed && value > 0.0 {
        text.insert(0, '+');
    }
    text
}

/// The position a drag lands on: `position` moved to the nearest value of
/// two decimals in `range`, kept inside it.
pub(super) fn landed(position: f32, range: ValueRange) -> f32 {
    let span = range.high - range.low;
    if !(span.is_finite() && span > 0.0) {
        return position;
    }
    let scale = 10f64.powi(DRAG_DECIMALS);
    let value = range.low + span * f64::from(position);
    let rounded = ((value * scale).round() / scale).clamp(range.low, range.high);
    ((rounded - range.low) / span) as f32
}

/// A typed value as a position in `range`: `None` for text that is not a
/// number. A value outside the range is held at its end.
pub(super) fn typed_position(text: &str, range: ValueRange) -> Option<f32> {
    let value: f64 = text.trim().trim_start_matches('+').parse().ok()?;
    let span = range.high - range.low;
    (value.is_finite() && span.is_finite() && span > 0.0)
        .then(|| ((value.clamp(range.low, range.high) - range.low) / span) as f32)
}

impl Studio {
    /// Starts a drag of the slider `id` with the pointer at `x`. A plain
    /// press puts the slider under the pointer; with `fine`, it stays
    /// where it is and moves from there.
    pub(super) fn grab_slider(&mut self, id: SliderId, x: Pixels, fine: bool) {
        self.slider_entry = None;
        let position = if fine {
            self.slider_positions.borrow().get(&id).copied()
        } else {
            self.pointed_position(id, x)
        };
        let Some(position) = position else {
            return;
        };
        self.slider_grab = Some(Grab { x, position, fine });
        if !fine {
            self.place_slider(id, position, false);
        }
    }

    /// Carries a drag of the slider `id` on, with the pointer now at `x`.
    pub(super) fn drag_slider(&mut self, id: SliderId, x: Pixels, fine: bool) {
        let Some(width) = self.slider_width(id) else {
            return;
        };
        let Some(mut grab) = self.slider_grab else {
            return self.grab_slider(id, x, fine);
        };
        // Shift pressed or let go part way: carry on from where the
        // slider is, at the other pace.
        if grab.fine != fine {
            let now = self
                .slider_positions
                .borrow()
                .get(&id)
                .copied()
                .unwrap_or(grab.position);
            grab = Grab {
                x,
                position: now,
                fine,
            };
            self.slider_grab = Some(grab);
        }
        let pace = if fine { FINE } else { 1.0 };
        let position = (grab.position + f32::from(x - grab.x) / width * pace).clamp(0.0, 1.0);
        self.place_slider(id, position, fine);
    }

    /// The slider's width on screen.
    fn slider_width(&self, id: SliderId) -> Option<f32> {
        let bounds = self.slider_bounds.borrow().get(&id)?.get();
        Some(f32::from(bounds.size.width).max(1.0))
    }

    /// The position under the pointer at `x`.
    fn pointed_position(&self, id: SliderId, x: Pixels) -> Option<f32> {
        let bounds = self.slider_bounds.borrow().get(&id)?.get();
        Some(
            (f32::from(x - bounds.origin.x) / f32::from(bounds.size.width).max(1.0))
                .clamp(0.0, 1.0),
        )
    }

    /// Sets the slider `id` to `position`. A plain drag of a slider with a
    /// value range lands on two decimals.
    fn place_slider(&mut self, id: SliderId, position: f32, fine: bool) {
        let range = self.slider_ranges.borrow().get(&id).copied();
        let position = match range {
            Some(range) if !fine => landed(position, range),
            _ => position,
        };
        self.slider_positions.borrow_mut().insert(id, position);
        // A drag of one slider is one edit to undo.
        self.edit_continues(id);
        self.slider_moved(id, position);
        self.refresh_canvas();
    }

    /// A slider of a number over a straight scale from `low` to `high`:
    /// its name, its value as a number that can be clicked and typed
    /// over, and the slider.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn value_slider(
        &self,
        name: impl Into<SharedString>,
        value: impl Into<f64>,
        low: impl Into<f64>,
        high: impl Into<f64>,
        signed: bool,
        id: SliderId,
        key: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (value, low, high) = (value.into(), low.into(), high.into());
        let range = ValueRange { low, high };
        self.slider_ranges.borrow_mut().insert(id, range);
        let span = high - low;
        let position = if span > 0.0 {
            ((value - low) / span) as f32
        } else {
            0.0
        };
        let typing = self
            .slider_entry
            .as_ref()
            .filter(|(typed, _)| *typed == id)
            .map(|(_, text)| text.clone());
        let number = match typing {
            Some(text) => {
                let focus = self
                    .entry_focus
                    .clone()
                    .unwrap_or_else(|| cx.focus_handle());
                div()
                    .id(("slider-entry", key))
                    .track_focus(&focus)
                    .min_w(px(44.0))
                    .px_1()
                    .rounded_sm()
                    .bg(rgb(CONTROL))
                    .border_1()
                    .border_color(rgb(SELECTED))
                    .cursor_text()
                    .child(format!("{text}▏"))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                        this.type_in_slider(id, range, &event.keystroke, window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }))
            }
            None => div()
                .id(("slider-value", key))
                .px_1()
                .rounded_sm()
                .cursor_text()
                .hover(|number| number.bg(rgb(CONTROL)))
                .child(shown(value, signed))
                .tooltip(super::top_bar::tip(
                    "Type a value",
                    "Click to type a value, with as many digits as you want, then press Return. Hold Shift while dragging the slider to move it finely.",
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let focus = this
                        .entry_focus
                        .get_or_insert_with(|| cx.focus_handle())
                        .clone();
                    this.slider_entry = Some((id, shown(value, false)));
                    focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                })),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(104.0))
                    .text_xs()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(name.into())
                    .child(number),
            )
            .child(self.slider(id, position, cx))
    }

    /// A key typed into a slider's value field.
    fn type_in_slider(
        &mut self,
        id: SliderId,
        range: ValueRange,
        keystroke: &gpui::Keystroke,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, text)) = self.slider_entry.as_mut() else {
            return;
        };
        if keystroke.modifiers.secondary(cx) && keystroke.key == "v" {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|item| item.text()) {
                text.push_str(pasted.trim());
            }
        } else if keystroke.key == "backspace" {
            if keystroke.modifiers.alt || keystroke.modifiers.secondary(cx) {
                text.clear();
            } else {
                text.pop();
            }
        } else if keystroke.key == "enter" {
            let typed = text.clone();
            self.slider_entry = None;
            match typed_position(&typed, range) {
                Some(position) => {
                    self.slider_positions.borrow_mut().insert(id, position);
                    self.slider_moved(id, position);
                    self.refresh_canvas();
                }
                None => self.say(&format!(
                    "“{typed}” is not a number, so the value was left."
                )),
            }
            self.focus.focus(window, cx);
        } else if keystroke.key == "escape" {
            self.slider_entry = None;
            self.focus.focus(window, cx);
        } else if !keystroke.modifiers.secondary(cx)
            && !keystroke.modifiers.control
            && let Some(letters) = &keystroke.key_char
        {
            // Only what a number is written with.
            text.extend(
                letters
                    .chars()
                    .filter(|letter| letter.is_ascii_digit() || ".-+eE".contains(*letter)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: ValueRange = ValueRange {
        low: -5.0,
        high: 15.0,
    };

    #[test]
    fn a_value_shows_two_decimals_or_the_ones_it_has() {
        assert_eq!(shown(0.2, false), "0.20");
        assert_eq!(shown(4.0, false), "4.00");
        assert_eq!(shown(0.0137, false), "0.0137");
        assert_eq!(shown(0.125, false), "0.125");
        assert_eq!(shown(0.123_456, false), "0.1235");
        assert_eq!(shown(0.3, true), "+0.30");
        assert_eq!(shown(-0.3, true), "-0.30");
        assert_eq!(shown(0.0, true), "0.00");
    }

    #[test]
    fn a_plain_drag_lands_on_two_decimals_and_a_typed_value_keeps_its_digits() {
        let value = |position: f32| RANGE.low + (RANGE.high - RANGE.low) * f64::from(position);
        // A pointer at an arbitrary place lands on a value of two decimals.
        let dragged = landed(0.337_19, RANGE);
        let hundredths = value(dragged) * 100.0;
        assert!(
            (hundredths - hundredths.round()).abs() < 1e-3,
            "{}",
            value(dragged)
        );
        // The ends stay the ends.
        assert_eq!(landed(0.0, RANGE), 0.0);
        assert_eq!(landed(1.0, RANGE), 1.0);
        // A typed value is placed as typed, and held inside the range.
        let typed = typed_position("0.0137", RANGE).unwrap();
        assert!((value(typed) - 0.0137).abs() < 1e-5, "{}", value(typed));
        assert_eq!(typed_position("99", RANGE), Some(1.0));
        assert_eq!(typed_position("+2.5", RANGE), typed_position("2.5", RANGE));
        assert_eq!(typed_position("two", RANGE), None);
        assert_eq!(typed_position("", RANGE), None);
    }
}
