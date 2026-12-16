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
//! - **Every other slider's number** can be clicked and typed over too.
//!   Such a slider's value is placed where the slider shows the number
//!   typed, to the digits it shows: 40 in "Opacity 40%", 24 in "Size 24
//!   px".
//!
//! A value with more than two decimals is shown with them, up to four.

use super::panes::{CONTROL, SELECTED};
use super::tools::PictureId;
use super::{SliderId, Studio};
use crate::studio_model::layer_color::hue_to_a_tenth;
use crate::studio_model::Row;
use gpui::{div, prelude::*, px, rgb, Context, Pixels, SharedString};

/// The widths of a slider row's name and value columns.
const NAME_COLUMN: f32 = super::widgets::LABEL;
const VALUE_COLUMN: f32 = 54.0;
/// The room a row keeps at its end for an eyedropper.
const PICK_SLOT: f32 = 26.0;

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

/// The number a value slider sets: its name, its value, and the straight
/// scale from `low` to `high` it moves over. A `signed` value shows its
/// sign.
pub(super) struct SliderValue {
    name: SharedString,
    value: f64,
    range: ValueRange,
    signed: bool,
}

impl SliderValue {
    pub(super) fn new(
        name: impl Into<SharedString>,
        value: impl Into<f64>,
        low: impl Into<f64>,
        high: impl Into<f64>,
        signed: bool,
    ) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            range: ValueRange {
                low: low.into(),
                high: high.into(),
            },
            signed,
        }
    }
}

/// The range of a slider whose value is a number over a straight scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ValueRange {
    pub(super) low: f64,
    pub(super) high: f64,
}

/// `value` as a slider shows it: two decimals, or as many as it has up to
/// four. A value of 1000 or more is shown whole, so it fits the value
/// column. `signed` puts a plus before a value above zero.
pub(super) fn shown(value: f64, signed: bool) -> String {
    let mut text = if value.abs() >= 1000.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.MOST_DECIMALS$}")
    };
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

/// A number as a field starts with it: as short as it can be written.
fn shown_plain(value: f64) -> String {
    let mut text = format!("{value:.MOST_DECIMALS$}");
    while text.contains('.') && (text.ends_with('0') || text.ends_with('.')) {
        text.pop();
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

/// The hue, in degrees, a layer's Hue slider sets at `position`: from 0 up
/// to 359.9, in tenths of a degree.
pub(super) fn layer_hue_at(position: f32) -> f32 {
    hue_to_a_tenth(position.clamp(0.0, 1.0) * LAYER_HUE_SPAN)
}

/// The hue, in degrees, a color mask's Hue slider sets at `position`: a
/// whole turn of the color wheel in tenths of a degree, whose end is 0
/// again.
pub(super) fn mask_hue_at(position: f32) -> f32 {
    hue_to_a_tenth(position.clamp(0.0, 1.0) * MASK_HUE_SPAN) % MASK_HUE_SPAN
}

/// The degrees a layer's Hue slider and a color mask's cover.
const LAYER_HUE_SPAN: f32 = 359.9;
const MASK_HUE_SPAN: f32 = 360.0;

/// The position at which a hue slider sets the typed hue `degrees`, for
/// the two sliders that set a hue; `None` for any other slider. A hue
/// outside the color wheel is the same place on it: 387.4 is 27.4.
///
/// A typed hue is placed directly, not by a [`Search`]. A search needs
/// the number a slider shows to rise with its position, and a hue does
/// not always: the color wheel joins at its ends, and a color at the edge
/// of its color space can read back up to a degree from the hue it was
/// set to.
pub(super) fn hue_position(id: SliderId, degrees: f64) -> Option<f32> {
    let span = match id {
        SliderId::Hue => LAYER_HUE_SPAN,
        SliderId::ColorHue => MASK_HUE_SPAN,
        _ => return None,
    };
    let hue = degrees.rem_euclid(360.0).min(f64::from(span));
    Some((hue / f64::from(span)) as f32)
}

/// The last number in a slider's label, such as the 40 of "Opacity 40%":
/// where it starts and ends in the text, and its value. `None` for a
/// label with no number, such as "To the brightest".
pub(super) fn label_number(label: &str) -> Option<(usize, usize, f64)> {
    let bytes = label.as_bytes();
    let mut end = bytes.len();
    while end > 0 && !bytes[end - 1].is_ascii_digit() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
        start -= 1;
    }
    // A sign right before the digits is the number's. The minus may be
    // the typographic one.
    let before = label[..start].chars().next_back();
    if matches!(before, Some('-' | '+' | '−')) {
        start -= before.map_or(0, char::len_utf8);
    }
    let text = label[start..end].replace('−', "-");
    let value = text.trim_start_matches('+').parse().ok()?;
    (start < end).then_some((start, end, value))
}

/// A search for the position at which a slider shows a typed number. The
/// slider's own code turns a position into a value, and its label shows
/// the value, so the position is found by trying: each end first, to
/// learn which way the number runs, then halving between them. One
/// position is tried for each time the window is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Search {
    pub id: SliderId,
    target: f64,
    /// The positions the answer is between.
    low: f32,
    high: f32,
    /// The number shown at position 0, once known, and at position 1.
    at_low: Option<f64>,
    at_high: Option<f64>,
    /// The position last tried, whose label the next step reads.
    tried: f32,
    steps: u8,
    /// Whether the window has been drawn since the first position was
    /// tried: until it has, the label is still the one from before.
    drawn: bool,
}

/// The row and the picture a typed slider value is for. A slider's id is
/// the same on every row that has that slider, such as each layer's
/// Opacity, so a value being typed, or being placed by a [`Search`], is
/// bound to the row that was selected when it started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SliderOwner {
    pub row: Row,
    pub picture: PictureId,
}

/// What becomes of a typed slider value when the selection or the picture
/// may have changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TypedValue {
    /// The row it is for is still selected: it goes on.
    Kept,
    /// Another row of the same picture is selected: the value is dropped,
    /// and a search under way puts its own row's slider back where it was.
    PutBack,
    /// Another picture is open: the value is dropped.
    Dropped,
}

/// What becomes of the typed value that belongs to `owner`, with `now`
/// selected and open.
pub(super) fn typed_value_now(owner: Option<&SliderOwner>, now: &SliderOwner) -> TypedValue {
    match owner {
        None => TypedValue::Kept,
        Some(owner) if owner == now => TypedValue::Kept,
        Some(owner) if owner.picture == now.picture => TypedValue::PutBack,
        Some(_) => TypedValue::Dropped,
    }
}

/// The most halvings a search makes: a position to one part in 65,000.
const SEARCH_STEPS: u8 = 16;

impl Search {
    pub(super) fn new(id: SliderId, target: f64) -> Self {
        Self {
            id,
            target,
            low: 0.0,
            high: 1.0,
            at_low: None,
            at_high: None,
            tried: 0.0,
            steps: 0,
            drawn: false,
        }
    }

    /// Takes the number the slider shows at the position last tried, and
    /// gives the next position to try, or `Err` with the position to end
    /// on.
    pub(super) fn next(&mut self, shown: f64) -> Result<f32, f32> {
        let (Some(at_low), Some(at_high)) = (self.at_low, self.at_high) else {
            // The two ends first.
            if self.at_low.is_none() {
                self.at_low = Some(shown);
                self.tried = 1.0;
                return Ok(1.0);
            }
            self.at_high = Some(shown);
            let (at_low, at_high) = (self.at_low.unwrap_or(shown), shown);
            // A number outside what the slider shows ends at that end.
            let rising = at_high >= at_low;
            if (rising && self.target <= at_low) || (!rising && self.target >= at_low) {
                return Err(0.0);
            }
            if (rising && self.target >= at_high) || (!rising && self.target <= at_high) {
                return Err(1.0);
            }
            self.tried = 0.5;
            return Ok(0.5);
        };
        let rising = at_high >= at_low;
        if shown == self.target || self.steps >= SEARCH_STEPS {
            return Err(self.tried);
        }
        if (shown < self.target) == rising {
            self.low = self.tried;
        } else {
            self.high = self.tried;
        }
        self.steps += 1;
        self.tried = (self.low + self.high) / 2.0;
        Ok(self.tried)
    }
}

impl Studio {
    /// Carries a search for a typed value on by one step, as the window
    /// is drawn: reads what the slider showed for the position last tried
    /// and tries the next. Returns whether a search is under way, so the
    /// window is drawn again.
    pub(super) fn follow_slider_search(&mut self) -> bool {
        self.drop_stale_slider_input();
        let Some(mut search) = self.slider_search else {
            return false;
        };
        if !search.drawn {
            search.drawn = true;
            self.slider_search = Some(search);
            return true;
        }
        let shown = self
            .slider_labels
            .borrow()
            .get(&search.id)
            .and_then(|label| label_number(label))
            .map(|(_, _, value)| value);
        let Some(shown) = shown else {
            // The slider is gone, or shows no number now.
            self.slider_search = None;
            self.refresh_canvas();
            return false;
        };
        match search.next(shown) {
            Ok(position) => {
                self.slider_search = Some(search);
                self.slider_moved(search.id, position);
                true
            }
            Err(position) => {
                self.slider_search = None;
                self.slider_positions
                    .borrow_mut()
                    .insert(search.id, position);
                self.slider_moved(search.id, position);
                self.refresh_canvas();
                false
            }
        }
    }

    /// The row selected and the picture open now: what a typed slider
    /// value started now is for.
    pub(super) fn slider_owner_now(&self) -> SliderOwner {
        SliderOwner {
            row: self.selected.clone(),
            picture: self.picture_id(),
        }
    }

    /// Drops the value being typed into a slider, and the search placing a
    /// typed value, when the row they are for is no longer selected or
    /// another picture is open. Without this, the value would be applied
    /// to whichever row is selected when it arrives.
    ///
    /// A search tries several positions on its row. One dropped part way
    /// puts that row's slider back where it was before the search, so the
    /// row is not left at a position the search tried.
    pub(super) fn drop_stale_slider_input(&mut self) {
        if self.slider_entry.is_none() && self.slider_search.is_none() {
            self.slider_owner = None;
            return;
        }
        let outcome = typed_value_now(self.slider_owner.as_ref(), &self.slider_owner_now());
        if outcome == TypedValue::Kept {
            return;
        }
        let owner = self.slider_owner.take();
        self.slider_entry = None;
        let Some(search) = self.slider_search.take() else {
            return;
        };
        let from = self.slider_search_from.take();
        if let (TypedValue::PutBack, Some(owner), Some(from)) = (outcome, owner, from) {
            let selected = std::mem::replace(&mut self.selected, owner.row);
            self.slider_moved(search.id, from);
            self.selected = selected;
        }
        self.refresh_canvas();
    }

    /// Marks the next change as part of one continuing edit of the slider
    /// `id` on the selected row. The row is part of the edit's key: the
    /// same slider dragged on two rows in quick succession is two edits.
    fn slider_edit_continues(&mut self, id: SliderId) {
        self.edit_continues((format!("{:?}", self.selected), id));
    }

    /// Types `target` into the slider whose label starts with `name`, as
    /// a click on its number, the digits and Return do. Returns the label
    /// it had, or `None` for no such slider on screen.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn type_slider_named(&mut self, name: &str, target: f64) -> Option<String> {
        let found = self
            .slider_labels
            .borrow()
            .iter()
            .find(|(_, label)| label.starts_with(name))
            .map(|(id, label)| (*id, label.clone()));
        let (id, label) = found?;
        self.search_slider(id, target);
        Some(label)
    }

    /// The labels of the sliders on screen that take a typed value by
    /// search.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn slider_labels_shown(&self) -> Vec<String> {
        self.slider_labels.borrow().values().cloned().collect()
    }

    /// Starts placing the slider `id` at the position where it shows
    /// `target`. A hue slider is placed at once ([`hue_position`]).
    fn search_slider(&mut self, id: SliderId, target: f64) {
        self.slider_edit_continues(id);
        if let Some(position) = hue_position(id, target) {
            self.slider_positions.borrow_mut().insert(id, position);
            self.slider_moved(id, position);
            self.refresh_canvas();
            return;
        }
        self.slider_owner = Some(self.slider_owner_now());
        self.slider_search_from = self.slider_positions.borrow().get(&id).copied();
        self.slider_search = Some(Search::new(id, target));
        self.slider_moved(id, 0.0);
    }

    /// One slider's row, in three columns that line up from row to row:
    /// its name, the slider, and its value at the right. A name too long
    /// for its column is cut short, so names are kept to a few words.
    pub(super) fn slider_row(
        name: SharedString,
        slider: gpui::AnyElement,
        value: gpui::AnyElement,
    ) -> gpui::Div {
        div()
            .relative()
            .flex()
            .items_center()
            .gap_2()
            // Room at the end for an eyedropper, in every row alike.
            .pr(px(PICK_SLOT))
            .child(
                div()
                    .flex_none()
                    .w(px(NAME_COLUMN))
                    .text_xs()
                    .text_color(rgb(super::panes::QUIET))
                    .truncate()
                    .child(name),
            )
            .child(slider)
            .child(
                div()
                    .flex_none()
                    .w(px(VALUE_COLUMN))
                    .text_xs()
                    .whitespace_nowrap()
                    .flex()
                    .justify_end()
                    .child(value),
            )
    }

    /// The label of a slider with no value range of its own: its text,
    /// which a click turns into a field for its number.
    pub(super) fn typed_label(
        &self,
        label: String,
        id: SliderId,
        cx: &mut Context<Self>,
    ) -> (String, gpui::AnyElement) {
        use std::hash::{Hash, Hasher};
        self.slider_labels.borrow_mut().insert(id, label.clone());
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        id.hash(&mut hasher);
        let key = hasher.finish() as usize;
        let Some((start, end, value)) = label_number(&label) else {
            return (label, div().into_any_element());
        };
        let typing = self
            .slider_entry
            .as_ref()
            .filter(|(typed, _)| *typed == id)
            .map(|(_, text)| text.clone());
        let (before, after) = (label[..start].to_string(), label[end..].to_string());
        let number = match typing {
            Some(text) => {
                let focus = self
                    .entry_focus
                    .clone()
                    .unwrap_or_else(|| cx.focus_handle());
                div()
                    .id(("slider-typed", key))
                    .track_focus(&focus)
                    .min_w(px(36.0))
                    .px_1()
                    .rounded_sm()
                    .bg(rgb(CONTROL))
                    .border_1()
                    .border_color(rgb(SELECTED))
                    .cursor_text()
                    .child(format!("{text}▏"))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            this.type_in_slider(id, None, &event.keystroke, window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        },
                    ))
            }
            None => div()
                .id(("slider-shown", key))
                .pl_1()
                .rounded_sm()
                .cursor_text()
                .hover(|number| number.bg(rgb(CONTROL)))
                .child(label[start..end].to_string())
                .tooltip(super::top_bar::tip(
                    "Type a value",
                    "Shift-drag the slider for fine steps",
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let focus = this
                        .entry_focus
                        .get_or_insert_with(|| cx.focus_handle())
                        .clone();
                    this.slider_entry = Some((id, shown_plain(value)));
                    this.slider_owner = Some(this.slider_owner_now());
                    focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                })),
        };
        // The name in its column, and the number with its unit in the
        // value's.
        (
            before.trim_end().to_string(),
            div()
                .flex()
                .items_center()
                .child(number)
                .child(div().min_w(px(4.0)).child(after))
                .into_any_element(),
        )
    }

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
        self.slider_edit_continues(id);
        self.slider_moved(id, position);
        self.refresh_canvas();
    }

    /// A slider of a number over a straight scale from `low` to `high`:
    /// its name, its value as a number that can be clicked and typed
    /// over, and the slider.
    pub(super) fn value_slider(
        &self,
        number: SliderValue,
        id: SliderId,
        key: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let SliderValue {
            name,
            value,
            range,
            signed,
        } = number;
        let ValueRange { low, high } = range;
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
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            this.type_in_slider(id, Some(range), &event.keystroke, window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        },
                    ))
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
                    "Shift-drag the slider for fine steps",
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let focus = this
                        .entry_focus
                        .get_or_insert_with(|| cx.focus_handle())
                        .clone();
                    this.slider_entry = Some((id, shown(value, false)));
                    this.slider_owner = Some(this.slider_owner_now());
                    focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                })),
        };
        Self::slider_row(
            name,
            self.slider(id, position, cx),
            number.into_any_element(),
        )
    }

    /// A key typed into a slider's value field.
    pub(super) fn type_in_slider(
        &mut self,
        id: SliderId,
        range: Option<ValueRange>,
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
            let number: Option<f64> = typed.trim().trim_start_matches('+').parse().ok();
            match (range, number.filter(|value| value.is_finite())) {
                // A slider with a range of its own is placed directly.
                (Some(range), Some(_)) => {
                    if let Some(position) = typed_position(&typed, range) {
                        self.slider_positions.borrow_mut().insert(id, position);
                        self.slider_moved(id, position);
                        self.refresh_canvas();
                    }
                }
                // Any other is placed where it shows the number.
                (None, Some(target)) => self.search_slider(id, target),
                (_, None) => {
                    self.say(&format!(
                        "“{typed}” is not a number, so the value was left."
                    ));
                }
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
    fn a_label_s_number_is_found_with_its_sign() {
        assert_eq!(label_number("Opacity 40%"), Some((8, 10, 40.0)));
        assert_eq!(label_number("Size 24 px").map(|found| found.2), Some(24.0));
        assert_eq!(
            label_number("Shadows clip -2.80").map(|found| found.2),
            Some(-2.8)
        );
        assert_eq!(
            label_number("Exposure +0.50").map(|found| found.2),
            Some(0.5)
        );
        assert_eq!(
            label_number("Threshold 80σ").map(|found| found.2),
            Some(80.0)
        );
        assert_eq!(label_number("Hue 240°").map(|found| found.2), Some(240.0));
        assert_eq!(label_number("Hue 27.4°").map(|found| found.2), Some(27.4));
        assert_eq!(label_number("Hue 240.0°").map(|found| found.2), Some(240.0));
        assert_eq!(
            label_number("Hue 27.4° (orange)").map(|found| found.2),
            Some(27.4)
        );
        assert_eq!(label_number("To the brightest"), None);
        assert_eq!(label_number(""), None);
    }

    #[test]
    fn a_search_finds_where_a_slider_shows_a_typed_number() {
        // Sliders as their labels show them: a percentage, a size on a
        // square scale, and one that runs downward.
        let percent = |position: f32| (f64::from(position) * 100.0).round();
        let size = |position: f32| (2.0 + f64::from(position * position) * 198.0).round();
        let falling = |position: f32| ((1.0 - f64::from(position)) * 8.0 * 10.0).round() / 10.0;
        let find = |shows: &dyn Fn(f32) -> f64, target: f64| {
            let mut search = Search::new(SliderId::Opacity, target);
            let mut position = 0.0;
            loop {
                match search.next(shows(position)) {
                    Ok(next) => position = next,
                    Err(end) => return end,
                }
            }
        };
        assert_eq!(percent(find(&percent, 37.0)), 37.0);
        assert_eq!(size(find(&size, 24.0)), 24.0);
        assert_eq!(falling(find(&falling, 2.5)), 2.5);
        // Outside what the slider shows: the nearer end.
        assert_eq!(find(&percent, 250.0), 1.0);
        assert_eq!(find(&percent, -5.0), 0.0);
        assert_eq!(find(&falling, 99.0), 0.0);
    }

    #[test]
    fn a_typed_value_belongs_to_the_row_and_picture_it_was_typed_for() {
        let picture = |name: &str| PictureId {
            store: Some(std::path::PathBuf::from(format!(
                "/pictures/{name}.pgtiles"
            ))),
            document: Some(std::path::PathBuf::from(format!("/pictures/{name}.json"))),
        };
        let owner = |row: Row, name: &str| SliderOwner {
            row,
            picture: picture(name),
        };
        let (first, second) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let typed_for = owner(Row::Layer(first), "iris");
        // Nothing is being typed.
        assert_eq!(typed_value_now(None, &typed_for), TypedValue::Kept);
        // The same layer is still selected.
        assert_eq!(
            typed_value_now(Some(&typed_for), &owner(Row::Layer(first), "iris")),
            TypedValue::Kept
        );
        // Another layer was selected before the value landed: it is not
        // applied there, and the first layer's slider goes back.
        assert_eq!(
            typed_value_now(Some(&typed_for), &owner(Row::Layer(second), "iris")),
            TypedValue::PutBack
        );
        // Another picture opened, whose rows may have the same ids.
        assert_eq!(
            typed_value_now(Some(&typed_for), &owner(Row::Layer(first), "m27")),
            TypedValue::Dropped
        );
    }

    /// Every tenth of a degree typed into a hue slider is the hue the
    /// slider sets at the position it is placed at.
    #[test]
    fn a_typed_hue_is_set_to_the_tenth_typed() {
        for tenths in 0..3600 {
            let degrees = f64::from(tenths) / 10.0;
            let typed = tenths as f32 / 10.0;
            let layer = hue_position(SliderId::Hue, degrees).unwrap();
            assert_eq!(layer_hue_at(layer), typed, "layer hue {degrees}");
            let mask = hue_position(SliderId::ColorHue, degrees).unwrap();
            assert_eq!(mask_hue_at(mask), typed, "mask hue {degrees}");
        }
        // A hue outside the color wheel is the same place on it.
        let wrapped = hue_position(SliderId::Hue, 387.4).unwrap();
        assert_eq!(layer_hue_at(wrapped), 27.4);
        let below = hue_position(SliderId::ColorHue, -10.0).unwrap();
        assert_eq!(mask_hue_at(below), 350.0);
        // The end of a mask's turn is 0 again, and a layer's stops short of it.
        assert_eq!(mask_hue_at(1.0), 0.0);
        assert_eq!(layer_hue_at(1.0), 359.9);
        // Other sliders are placed by a search.
        assert_eq!(hue_position(SliderId::Opacity, 40.0), None);
    }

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
        // A saturation level fits the value column.
        assert_eq!(shown(65535.0, false), "65535");
        assert_eq!(shown(1000.4, false), "1000");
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
