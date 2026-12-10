//! The Crop tool: a frame over the whole picture that a person resizes,
//! moves and turns the picture under, and that becomes the document's crop
//! only when it is committed.
//!
//! While the tool is in hand the canvas shows the whole picture, dimmed
//! outside the frame, with the frame's handles and the chosen guides. The
//! document keeps the crop it had until **Commit crop** or Return writes
//! the frame to it, as one edit. **Cancel crop** or Escape leaves the
//! document as it was. Taking another tool in hand commits the frame, as
//! Affinity Photo does, so a change is neither lost nor applied without a
//! trace: the status line says so, and Undo restores the crop the picture
//! had.
//!
//! The ratio, the guides and the spiral's orientation are settings of the
//! tool. They are not part of the picture and no export has them.

use super::top_bar::tip;
use super::{SliderId, Studio, Tool};
use crate::studio_model::{crop_limit, CropFrame, CropGrip, CropHandle, CropRecord};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use std::sync::Arc;

/// The shape the frame is kept to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ratio {
    /// Any shape.
    Free,
    /// The picture's own shape, before any crop a person set.
    Original,
    /// A width to a height.
    Fixed(u32, u32),
    /// The width and height typed in the two fields.
    Custom,
}

/// The ratios the Ratio menu lists, in its order.
pub(super) const RATIOS: [Ratio; 12] = [
    Ratio::Free,
    Ratio::Original,
    Ratio::Fixed(1, 1),
    Ratio::Fixed(4, 5),
    Ratio::Fixed(5, 4),
    Ratio::Fixed(3, 2),
    Ratio::Fixed(2, 3),
    Ratio::Fixed(4, 3),
    Ratio::Fixed(3, 4),
    Ratio::Fixed(16, 9),
    Ratio::Fixed(9, 16),
    Ratio::Custom,
];

impl Ratio {
    /// The ratio's name in the menu.
    pub(super) fn label(self) -> String {
        match self {
            Ratio::Free => "Free".to_string(),
            Ratio::Original => "Original".to_string(),
            Ratio::Fixed(width, height) => format!("{width}:{height}"),
            Ratio::Custom => "Custom".to_string(),
        }
    }

    /// The ratio's name on the control socket: the label in lower case.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn key(self) -> String {
        self.label().to_lowercase()
    }

    /// The ratio the control socket's `key` names: a listed one, or any
    /// `width:height`, which is the custom ratio with those numbers.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn named(key: &str) -> Option<(Ratio, Option<[f64; 2]>)> {
        if let Some(listed) = RATIOS.into_iter().find(|ratio| ratio.key() == key) {
            return Some((listed, None));
        }
        let (width, height) = key.split_once(':')?;
        let width: f64 = width.trim().parse().ok()?;
        let height: f64 = height.trim().parse().ok()?;
        (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
            .then_some((Ratio::Custom, Some([width, height])))
    }

    /// The ratio as a width over a height, or `None` for any shape.
    /// `custom` is the two typed numbers, and `limit` the part of the
    /// picture a crop stays inside, whose shape is the original one.
    pub(super) fn value(self, custom: [f64; 2], limit: [f64; 4]) -> Option<f64> {
        let ratio = match self {
            Ratio::Free => return None,
            Ratio::Original => (limit[2] - limit[0]) / (limit[3] - limit[1]),
            Ratio::Fixed(width, height) => f64::from(width) / f64::from(height),
            Ratio::Custom => custom[0] / custom[1],
        };
        (ratio.is_finite() && ratio > 0.0).then_some(ratio)
    }
}

/// The guides drawn inside the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Overlay {
    None,
    Thirds,
    Grid,
    Diagonals,
    GoldenRatio,
    GoldenSpiral,
    CentreCross,
}

/// The guides the Guides menu lists, in its order.
pub(super) const OVERLAYS: [Overlay; 7] = [
    Overlay::None,
    Overlay::Thirds,
    Overlay::Grid,
    Overlay::Diagonals,
    Overlay::GoldenRatio,
    Overlay::GoldenSpiral,
    Overlay::CentreCross,
];

impl Overlay {
    /// The guides' name in the menu.
    pub(super) fn label(self) -> &'static str {
        match self {
            Overlay::None => "None",
            Overlay::Thirds => "Rule of thirds",
            Overlay::Grid => "Grid",
            Overlay::Diagonals => "Diagonals",
            Overlay::GoldenRatio => "Golden ratio",
            Overlay::GoldenSpiral => "Golden spiral",
            Overlay::CentreCross => "Center cross",
        }
    }

    /// The guides' name on the control socket.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn key(self) -> &'static str {
        match self {
            Overlay::None => "none",
            Overlay::Thirds => "thirds",
            Overlay::Grid => "grid",
            Overlay::Diagonals => "diagonals",
            Overlay::GoldenRatio => "golden_ratio",
            Overlay::GoldenSpiral => "golden_spiral",
            Overlay::CentreCross => "centre_cross",
        }
    }

    /// The guides the control socket's `key` names.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn named(key: &str) -> Option<Overlay> {
        OVERLAYS.into_iter().find(|overlay| overlay.key() == key)
    }

    /// What the guides are, for the menu's tooltip.
    fn what(self) -> &'static str {
        match self {
            Overlay::None => "No guides",
            Overlay::Thirds => "Thirds across and down",
            Overlay::Grid => "Eight cells along the longer side",
            Overlay::Diagonals => "Diagonals and 45° corner lines",
            Overlay::GoldenRatio => "Lines at 0.382 and 0.618",
            Overlay::GoldenSpiral => "A spiral fitted to the frame",
            Overlay::CentreCross => "Lines through the frame's center",
        }
    }
}

/// How many orientations the golden spiral has: mirrored across, mirrored
/// down, and each of those with its long side across or down.
pub(super) const SPIRAL_ORIENTATIONS: u8 = 8;

/// The golden ratio.
const PHI: f64 = std::f64::consts::GOLDEN_RATIO;

/// The straight lines each quarter of the spiral is drawn with, from its
/// largest quarter to its smallest: 64 in all, the most guide lines the
/// canvas draws.
const SPIRAL_STEPS: [usize; 8] = [12, 12, 10, 8, 6, 6, 5, 5];

/// The guides' lines inside a frame whose width over height is `aspect`,
/// each from one point to another as shares of the frame's width and
/// height. `spiral` is the golden spiral's orientation, from 0 to 7.
pub(super) fn guide_lines(overlay: Overlay, aspect: f64, spiral: u8) -> Vec<[f32; 4]> {
    let across = |y: f64| [0.0, y, 1.0, y];
    let down = |x: f64| [x, 0.0, x, 1.0];
    let lines: Vec<[f64; 4]> = match overlay {
        Overlay::None => Vec::new(),
        Overlay::Thirds => vec![
            down(1.0 / 3.0),
            down(2.0 / 3.0),
            across(1.0 / 3.0),
            across(2.0 / 3.0),
        ],
        Overlay::Grid => {
            // Eight cells along the longer side, and as many along the
            // shorter as keep them near square.
            let aspect = if aspect.is_finite() && aspect > 0.0 {
                aspect
            } else {
                1.0
            };
            let (columns, rows) = if aspect >= 1.0 {
                (8, (8.0 / aspect).round().clamp(1.0, 8.0) as usize)
            } else {
                ((8.0 * aspect).round().clamp(1.0, 8.0) as usize, 8)
            };
            (1..columns)
                .map(|column| down(column as f64 / columns as f64))
                .chain((1..rows).map(|row| across(row as f64 / rows as f64)))
                .collect()
        }
        Overlay::Diagonals => {
            // A line at 45 degrees from a corner crosses the frame's
            // shorter side in full and that much of its longer side.
            let aspect = if aspect.is_finite() && aspect > 0.0 {
                aspect
            } else {
                1.0
            };
            let (x, y) = if aspect >= 1.0 {
                (1.0 / aspect, 1.0)
            } else {
                (1.0, aspect)
            };
            vec![
                [0.0, 0.0, 1.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 0.0, x, y],
                [1.0, 0.0, 1.0 - x, y],
                [0.0, 1.0, x, 1.0 - y],
                [1.0, 1.0, 1.0 - x, 1.0 - y],
            ]
        }
        Overlay::GoldenRatio => {
            let (near, far) = (1.0 - 1.0 / PHI, 1.0 / PHI);
            vec![down(near), down(far), across(near), across(far)]
        }
        Overlay::GoldenSpiral => spiral_lines(spiral),
        Overlay::CentreCross => vec![down(0.5), across(0.5)],
    };
    lines
        .into_iter()
        .take(psf_studio_render::MAX_GUIDES)
        .map(|line| line.map(|value| value as f32))
        .collect()
}

/// A golden spiral as straight lines, in shares of the frame it is fitted
/// to. It is drawn in a golden rectangle, from which a square is cut again
/// and again: from the left, the top, the right and the bottom in turn.
/// Each square holds a quarter circle, and each quarter starts where the
/// last ended. The rectangle is then fitted to the frame, mirrored or laid
/// on its side as `orientation` says.
fn spiral_lines(orientation: u8) -> Vec<[f64; 4]> {
    // The rectangle left to cut: x, y, width and height, with the first
    // one PHI wide and 1 high.
    let (mut x, mut y, mut width, mut height) = (0.0, 0.0, PHI, 1.0);
    let mut points: Vec<[f64; 2]> = Vec::new();
    for (quarter, steps) in SPIRAL_STEPS.into_iter().enumerate() {
        // The quarter circle's centre and radius, and the angle it starts
        // at, in degrees clockwise from pointing right.
        let (center, radius, from) = match quarter % 4 {
            0 => ([x + height, y + height], height, 180.0),
            1 => ([x, y + width], width, 270.0),
            2 => ([x + width - height, y], height, 0.0),
            _ => ([x + width, y + height - width], width, 90.0),
        };
        let first = usize::from(quarter > 0);
        for step in first..=steps {
            let angle = (from + 90.0 * step as f64 / steps as f64).to_radians();
            points.push([
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]);
        }
        match quarter % 4 {
            0 => {
                x += height;
                width -= height;
            }
            1 => {
                y += width;
                height -= width;
            }
            2 => width -= height,
            _ => height -= width,
        }
    }
    let placed = |point: [f64; 2]| {
        let mut point = [point[0] / PHI, point[1]];
        if orientation & 1 != 0 {
            point[0] = 1.0 - point[0];
        }
        if orientation & 2 != 0 {
            point[1] = 1.0 - point[1];
        }
        if orientation & 4 != 0 {
            point.swap(0, 1);
        }
        point
    };
    points
        .windows(2)
        .map(|pair| {
            let (from, to) = (placed(pair[0]), placed(pair[1]));
            [from[0], from[1], to[0], to[1]]
        })
        .collect()
}

/// An angle as quarter turns and what is left over: the left-over part is
/// what the Angle setting shows, from -45 to 45 degrees.
pub(super) fn quarters_and_rest(angle: f64) -> (f64, f64) {
    let quarters = (angle / 90.0).round();
    (quarters, angle - quarters * 90.0)
}

/// What a drag of the pointer over the canvas does to the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CropDrag {
    /// Resizes the frame from a side or a corner.
    Handle(CropHandle),
    /// Moves the frame. The document point the pointer was last over.
    Move([f64; 2]),
    /// Turns the picture. The pointer's direction from the frame's centre
    /// when it last moved, in degrees clockwise on the canvas.
    Turn(f64),
}

/// What the canvas draws of the crop: the frame before the picture is
/// turned (left, top, right and bottom), the picture's angle, and while a
/// crop is being set its guide lines with the width a line is drawn.
pub(super) type CropShown = (Option<[f32; 4]>, f64, Option<(Arc<Vec<[f32; 4]>>, f32)>);

/// How a crop being set ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CropEnd {
    /// The frame is as it was when the tool was taken in hand, or it was
    /// cancelled: the document keeps the crop it had.
    Unchanged,
    /// The document's crop becomes this.
    Cropped(CropRecord),
}

/// A crop being set: the frame a person sees, and what the document had.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CropSession {
    /// The document's crop when the tool was taken in hand.
    before: CropRecord,
    /// The part of the picture a crop stays inside.
    limit: [f64; 4],
    /// The frame of `before`.
    started: CropFrame,
    /// The frame as it is now.
    frame: CropFrame,
    /// The frame as it was before the picture was last turned under it. A
    /// turn makes the frame smaller where the picture has no room, and is
    /// worked out from this, so the frame grows back as the picture is
    /// turned back. Any other change to the frame clears it.
    turn_from: Option<CropFrame>,
    drag: Option<CropDrag>,
}

/// The crop of a picture whose crop is `crop` after it is turned clockwise
/// by `quarters` quarter turns, inside `limit`. `None` when the turn
/// changes nothing.
///
/// A picture with nothing cut from it is turned from the whole limit each
/// time, so the row or column that one quarter turn gives up comes back
/// with the next, and a picture turned back upright has the automatic
/// crop again. A picture set to show every pixel, or with the trimmed
/// crop, is turned as one with the automatic crop. A crop a person drew
/// is turned as the Crop tool's own quarter turns turn it, and covers the
/// same part of the picture.
pub(super) fn turned_record(
    crop: CropRecord,
    limit: [f64; 4],
    quarters: i32,
) -> Option<CropRecord> {
    let quarters = quarters.rem_euclid(4);
    if quarters == 0 {
        return None;
    }
    let from = crop.quarter_turns();
    if matches!(crop, CropRecord::Whole | CropRecord::Trimmed)
        || crop == automatic_turned(limit, from)
    {
        return Some(automatic_turned(limit, from + quarters));
    }
    let mut session = CropSession::begin(crop, limit);
    for _ in 0..quarters {
        session.quarter_turn(true, None);
    }
    match session.commit() {
        CropEnd::Cropped(record) => Some(record),
        CropEnd::Unchanged => None,
    }
}

/// The automatic crop of a picture turned clockwise by `quarters` quarter
/// turns: the whole limit, turned. An upright picture's is
/// [`CropRecord::Automatic`] itself.
pub(super) fn automatic_turned(limit: [f64; 4], quarters: i32) -> CropRecord {
    let mut session = CropSession::begin(CropRecord::Automatic, limit);
    for _ in 0..quarters.rem_euclid(4) {
        session.quarter_turn(true, None);
    }
    match session.commit() {
        CropEnd::Cropped(record) => record,
        CropEnd::Unchanged => CropRecord::Automatic,
    }
}

impl CropSession {
    /// Starts setting the crop of a document whose crop is `before`,
    /// inside `limit`.
    pub(super) fn begin(before: CropRecord, limit: [f64; 4]) -> CropSession {
        let started = CropFrame::of_record(before, limit);
        CropSession {
            before,
            limit,
            started,
            frame: started,
            turn_from: None,
            drag: None,
        }
    }

    pub(super) fn frame(&self) -> CropFrame {
        self.frame
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn limit(&self) -> [f64; 4] {
        self.limit
    }

    /// Whether the session was begun for a document with this crop and
    /// this limit. It is begun again when either is no longer so.
    pub(super) fn is_for(&self, crop: CropRecord, limit: [f64; 4]) -> bool {
        self.before == crop && self.limit == limit
    }

    /// Whether the frame differs from the document's crop.
    pub(super) fn changed(&self) -> bool {
        self.frame != self.started
    }

    /// Commits the frame: the crop the document takes, unless the frame is
    /// what the document has.
    pub(super) fn commit(&self) -> CropEnd {
        if !self.changed() {
            return CropEnd::Unchanged;
        }
        match self.frame.record(self.limit) {
            Some(record) if record != self.before => CropEnd::Cropped(record),
            _ => CropEnd::Unchanged,
        }
    }

    /// Gives up the change: the frame is the document's crop again.
    pub(super) fn cancel(&mut self) -> CropEnd {
        self.frame = self.started;
        self.turn_from = None;
        self.drag = None;
        CropEnd::Unchanged
    }

    fn set_frame(&mut self, frame: CropFrame) {
        self.frame = frame;
        self.turn_from = None;
    }

    /// Fits the frame to `ratio`, a width over a height, about its centre.
    pub(super) fn fit_ratio(&mut self, ratio: f64) {
        self.set_frame(self.frame.with_ratio(ratio, self.limit));
    }

    /// Changes the frame's width and height, about its centre.
    pub(super) fn swap_sides(&mut self) {
        self.fit_ratio(1.0 / self.frame.aspect());
    }

    /// Turns the picture to `angle` degrees under the frame.
    pub(super) fn turn_to(&mut self, angle: f64) {
        let from = *self.turn_from.get_or_insert(self.frame);
        self.frame = from.turned_to(angle, self.limit);
    }

    /// Turns the picture a quarter turn under the frame. With `ratio`, the
    /// frame is fitted to it again, since its width and height changed
    /// places.
    pub(super) fn quarter_turn(&mut self, clockwise: bool, ratio: Option<f64>) {
        let mut frame = self.frame.quarter_turned(clockwise);
        if let Some(ratio) = ratio {
            frame = frame.with_ratio(ratio, self.limit);
        }
        self.set_frame(frame);
    }

    /// Makes the frame the largest one inside the picture at its angle: of
    /// `ratio`, or of any shape.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn widen(&mut self, ratio: Option<f64>) {
        self.set_frame(CropFrame::largest(self.limit, self.frame.angle, ratio));
    }

    /// A press at the document point `point`: a handle within `reach`
    /// document pixels is taken, a press inside the frame moves it, and a
    /// press outside it turns the picture.
    pub(super) fn press(&mut self, point: [f64; 2], reach: f64) {
        self.drag = Some(match self.frame.grip_at(point, reach) {
            CropGrip::Handle(handle) => CropDrag::Handle(handle),
            CropGrip::Inside => CropDrag::Move(point),
            CropGrip::Outside => CropDrag::Turn(self.direction_of(point)),
        });
    }

    /// Puts the frame at `rect`, left, top, right and bottom before the
    /// picture is turned, moved and made smaller as the limit needs.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn place(&mut self, rect: [f64; 4]) {
        let angle = self.frame.angle;
        let frame = CropFrame {
            angle,
            ..CropFrame::of_rect(rect)
        };
        self.set_frame(
            frame
                .moved([0.0, 0.0], self.limit)
                .turned_to(angle, self.limit),
        );
    }

    /// Moves the frame by `by` document pixels.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn move_by(&mut self, by: [f64; 2]) {
        self.set_frame(self.frame.moved(by, self.limit));
    }

    /// Takes `handle` in hand, as a press on it does.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn press_handle(&mut self, handle: CropHandle) {
        self.drag = Some(CropDrag::Handle(handle));
    }

    /// The pointer's direction from the frame's centre as the canvas shows
    /// it, in degrees clockwise from pointing right.
    fn direction_of(&self, point: [f64; 2]) -> f64 {
        let [across, down] = self.frame.offset_of(point);
        down.atan2(across).to_degrees()
    }

    /// The pointer moved to the document point `point` with the button
    /// held. `ratio` is the ratio the frame is kept to. Returns whether
    /// the frame changed.
    pub(super) fn drag_to(&mut self, point: [f64; 2], ratio: Option<f64>) -> bool {
        let before = self.frame;
        match self.drag {
            Some(CropDrag::Handle(handle)) => {
                self.set_frame(self.frame.dragged(handle, point, ratio, self.limit));
            }
            Some(CropDrag::Move(last)) => {
                let by = [point[0] - last[0], point[1] - last[1]];
                self.set_frame(self.frame.moved(by, self.limit));
                self.drag = Some(CropDrag::Move(point));
            }
            Some(CropDrag::Turn(pointer)) => {
                // The picture has turned with the pointer since the press,
                // so the pointer's direction is measured on the canvas as
                // it is now and the turn since then is added.
                let now = self.direction_of(point);
                let turned_by = (now - pointer + 540.0).rem_euclid(360.0) - 180.0;
                self.turn_to(self.frame.angle + turned_by);
                self.drag = Some(CropDrag::Turn(now));
            }
            None => {}
        }
        self.frame != before
    }

    /// The button was let go.
    pub(super) fn release(&mut self) {
        self.drag = None;
    }
}

impl Studio {
    /// The part of the picture a crop stays inside: what every input
    /// covers, or the whole picture when the store has not measured it.
    pub(super) fn crop_limit(&self) -> [f64; 4] {
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        crop_limit(self.band_info.automatic_crop, size)
    }

    /// The frame of the document's crop, when it is turned: where the
    /// picture ends on the canvas and in an export. `None` for an upright
    /// crop, which [`Self::crop_rect`] gives.
    pub(super) fn turned_crop(&self) -> Option<CropFrame> {
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        psf_studio_scene::render::turned_crop(
            self.document.crop,
            self.band_info.automatic_crop,
            size,
        )
    }

    /// The ratio the frame is kept to, as a width over a height.
    pub(super) fn crop_ratio_value(&self) -> Option<f64> {
        self.crop_ratio.value(self.crop_custom, self.crop_limit())
    }

    /// Keeps the crop being set in step with the tool in hand and with the
    /// document. Called before the canvas is drawn again.
    ///
    /// - The Crop tool taken in hand starts a crop from the document's.
    /// - Another tool taken in hand commits the crop being set.
    /// - A document whose crop changed underneath, by Undo or by the
    ///   Final picture's Auto or Whole, starts the crop again from it.
    pub(super) fn follow_crop_tool(&mut self) {
        // A crop that Undo, Redo or the Final picture's buttons changed is
        // fitted in the view, as a committed one is.
        if self
            .crop_seen
            .is_some_and(|seen| seen != self.document.crop)
        {
            self.crop_fit_wanted = true;
        }
        let cropping = self.tool == Tool::Crop;
        let limit = self.crop_limit();
        let opened = limit[2] - limit[0] > 1.0 && limit[3] - limit[1] > 1.0;
        match (self.crop_session, cropping) {
            (None, false) => {}
            (None, true) if opened => self.begin_crop(),
            (None, true) => {}
            (Some(_), false) => self.end_crop(true, true),
            (Some(session), true) => {
                if !session.is_for(self.document.crop, limit) {
                    self.begin_crop();
                }
            }
        }
        self.crop_seen = Some(self.document.crop);
    }

    fn begin_crop(&mut self) {
        self.crop_session = Some(CropSession::begin(self.document.crop, self.crop_limit()));
        self.crop_fit_wanted = true;
    }

    /// Ends the crop being set. With `commit`, the frame becomes the
    /// document's crop. `tool_changed` is whether it ends because another
    /// tool was taken in hand, which the status line then says.
    fn end_crop(&mut self, commit: bool, tool_changed: bool) {
        let Some(mut session) = self.crop_session.take() else {
            return;
        };
        self.crop_fit_wanted = true;
        let changed = session.changed();
        let end = if commit {
            session.commit()
        } else {
            session.cancel()
        };
        match end {
            CropEnd::Cropped(record) => {
                self.document.crop = record;
                let CropRecord::Region {
                    width,
                    height,
                    angle,
                    ..
                } = record
                else {
                    return;
                };
                let turned = if angle == 0.0 {
                    String::new()
                } else {
                    format!(", turned {angle:.2}°")
                };
                let why = if tool_changed {
                    " PSF Studio committed the crop because you chose another tool."
                } else {
                    ""
                };
                self.say(&format!(
                    "Cropped the picture to {width} × {height} px{turned}.{why} Undo restores the previous crop."
                ));
            }
            CropEnd::Unchanged if !commit && changed => {
                self.say("The crop was canceled. The picture keeps its previous crop.");
            }
            CropEnd::Unchanged => {}
        }
    }

    /// Commits the crop being set and puts the Crop tool down, so the
    /// canvas shows the cropped picture.
    pub(super) fn commit_crop(&mut self) {
        self.end_crop(true, false);
        self.tool = Tool::Pan;
        self.refresh_canvas();
    }

    /// Cancels the crop being set and puts the Crop tool down.
    pub(super) fn cancel_crop(&mut self) {
        self.end_crop(false, false);
        self.tool = Tool::Pan;
        self.refresh_canvas();
    }

    /// What the canvas draws of the crop: the frame before the picture is
    /// turned (left, top, right and bottom), the picture's angle, and the
    /// guides while a crop is being set.
    pub(super) fn crop_shown(&self) -> CropShown {
        if let Some(session) = &self.crop_session {
            let frame = session.frame();
            let guides = guide_lines(self.crop_overlay, frame.aspect(), self.crop_spiral);
            return (
                Some(frame.rect().map(|value| value as f32)),
                frame.angle,
                Some((Arc::new(guides), self.scale_factor.max(1.0))),
            );
        }
        match self.turned_crop() {
            Some(frame) => (
                Some(frame.rect().map(|value| value as f32)),
                frame.angle,
                None,
            ),
            None => (self.crop_rect(), 0.0, None),
        }
    }

    /// Draws the frame being set again, without building the scenes: a
    /// drag changes only where the frame is.
    pub(super) fn show_crop(&mut self) {
        let (crop, turn, marks) = self.crop_shown();
        self.canvas.edit(|canvas| {
            canvas.show_crop(crop, turn, marks);
        });
    }

    /// A press on the canvas with the Crop tool in hand.
    pub(super) fn crop_press(&mut self, point: [f64; 2]) {
        let zoom = self.canvas.read(|shared| shared.canvas.view.zoom);
        // A handle is taken within 10 points of it on screen.
        let reach = 10.0 * self.scale_factor as f64 / zoom;
        if let Some(session) = &mut self.crop_session {
            session.press(point, reach);
        }
    }

    /// The pointer moved over the canvas with the button held.
    pub(super) fn crop_drag(&mut self, point: [f64; 2]) {
        let ratio = self.crop_ratio_value();
        let changed = self
            .crop_session
            .as_mut()
            .is_some_and(|session| session.drag_to(point, ratio));
        if changed {
            self.show_crop();
        }
    }

    /// The button was let go over the canvas.
    pub(super) fn crop_release(&mut self) {
        if let Some(session) = &mut self.crop_session {
            session.release();
        }
    }

    /// Chooses the ratio the frame is kept to, and fits the frame to it.
    pub(super) fn set_crop_ratio(&mut self, ratio: Ratio) {
        self.crop_ratio = ratio;
        self.fit_crop_to_ratio();
    }

    fn fit_crop_to_ratio(&mut self) {
        let ratio = self.crop_ratio_value();
        if let (Some(session), Some(ratio)) = (&mut self.crop_session, ratio) {
            session.fit_ratio(ratio);
        }
        self.show_crop();
    }

    /// Sets one of the custom ratio's two numbers, and chooses the custom
    /// ratio.
    pub(super) fn set_crop_custom(&mut self, side: usize, value: f64) {
        self.crop_custom[side] = value.clamp(CUSTOM_RANGE.0, CUSTOM_RANGE.1);
        self.crop_ratio = Ratio::Custom;
        self.fit_crop_to_ratio();
    }

    /// Changes the ratio's width and height: 3:2 becomes 2:3. With a
    /// frame of any shape, the frame's own width and height change.
    pub(super) fn swap_crop_ratio(&mut self) {
        match self.crop_ratio {
            Ratio::Free => {
                if let Some(session) = &mut self.crop_session {
                    session.swap_sides();
                }
                self.show_crop();
                return;
            }
            Ratio::Fixed(width, height) => self.crop_ratio = Ratio::Fixed(height, width),
            Ratio::Custom => self.crop_custom.swap(0, 1),
            Ratio::Original => {
                // The picture's shape on its side is not a listed ratio.
                let limit = self.crop_limit();
                self.crop_custom = [limit[3] - limit[1], limit[2] - limit[0]];
                self.crop_ratio = Ratio::Custom;
            }
        }
        self.fit_crop_to_ratio();
    }

    /// Chooses the guides drawn inside the frame.
    pub(super) fn set_crop_overlay(&mut self, overlay: Overlay) {
        self.crop_overlay = overlay;
        self.show_crop();
    }

    /// Turns the golden spiral to its next orientation.
    pub(super) fn flip_crop_spiral(&mut self) {
        self.crop_spiral = (self.crop_spiral + 1) % SPIRAL_ORIENTATIONS;
        self.show_crop();
    }

    /// Turns the picture to `angle` degrees under the frame.
    pub(super) fn set_crop_angle(&mut self, angle: f64) {
        if let Some(session) = &mut self.crop_session {
            session.turn_to(angle);
        }
        self.show_crop();
    }

    /// Sets the part of the angle the Angle setting shows, from -45 to 45
    /// degrees, and keeps the quarter turns.
    pub(super) fn set_crop_fine_angle(&mut self, rest: f64) {
        let Some(session) = &self.crop_session else {
            return;
        };
        let (quarters, _) = quarters_and_rest(session.frame().angle);
        self.set_crop_angle(quarters * 90.0 + rest.clamp(-45.0, 45.0));
    }

    /// Turns the picture a quarter turn under the frame.
    pub(super) fn quarter_turn_crop(&mut self, clockwise: bool) {
        let ratio = self.crop_ratio_value();
        if let Some(session) = &mut self.crop_session {
            session.quarter_turn(clockwise, ratio);
        }
        self.show_crop();
    }

    /// Turns the picture by quarter turns without the Crop tool: 1 is 90°
    /// right, -1 is 90° left and 2 is 180°. The turn is one edit, which
    /// Undo takes back. The crop shows the part of the picture it showed
    /// before, and no pixel is resampled. While a crop is being set, the
    /// frame being set is turned instead, as the tool's own buttons turn
    /// it, and nothing is written until the crop is committed.
    pub(super) fn turn_picture(&mut self, quarters: i32) {
        let quarters = quarters.rem_euclid(4);
        if self.crop_session.is_some() {
            match quarters {
                3 => self.quarter_turn_crop(false),
                _ => (0..quarters).for_each(|_| self.quarter_turn_crop(true)),
            }
            return;
        }
        let Some(record) = turned_record(self.document.crop, self.crop_limit(), quarters) else {
            return;
        };
        self.document.crop = record;
        self.refresh_canvas();
        self.canvas.edit(|canvas| canvas.fit());
        self.say(&format!(
            "Turned the picture {}. Undo turns it back.",
            match quarters {
                1 => "90° right",
                2 => "180°",
                _ => "90° left",
            }
        ));
    }

    /// The automatic crop as the picture is turned now: what **Auto**
    /// sets, so that it keeps a picture turned by quarter turns turned.
    pub(super) fn automatic_crop_as_turned(&self) -> CropRecord {
        automatic_turned(self.crop_limit(), self.document.crop.quarter_turns())
    }

    /// Sets the picture's crop to **Trimmed**. A store prepared before
    /// PSF Studio recorded that crop has it measured from its stacks
    /// first, off the window's thread: a mosaic of 90 million pixels
    /// takes about a second, and the picture shows every pixel until then.
    pub(super) fn choose_trimmed_crop(&mut self, cx: &mut Context<Self>) {
        self.document.crop = CropRecord::Trimmed;
        self.canvas.edit(|canvas| canvas.fit());
        if self.band_info.trimmed_crop.is_some() {
            return;
        }
        let Some(store) = self.store_path().map(std::path::Path::to_path_buf) else {
            return;
        };
        self.say("Measuring the trimmed crop from the stacks.");
        cx.spawn(async move |this, cx| {
            let read = store.clone();
            let measured = cx
                .background_executor()
                .spawn(async move { psf_studio_core::prepare::measure_trimmed_crop(&read) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // The picture may show another store by now.
                if this.store_path() != Some(store.as_path()) {
                    return;
                }
                this.set_trimmed_crop(measured);
                this.refresh_canvas();
                this.canvas.edit(|canvas| canvas.fit());
                cx.notify();
            });
        })
        .detach();
    }

    /// Keeps a trimmed crop measured from the open store, and says what
    /// was found.
    pub(super) fn set_trimmed_crop(&mut self, measured: Option<[u32; 4]>) {
        let with = |bands: &Arc<crate::store_tiles::Bands>| {
            let mut bands = (**bands).clone();
            bands.trimmed_crop = measured;
            Arc::new(bands)
        };
        self.base_bands = with(&self.base_bands);
        self.band_info = with(&self.band_info);
        match measured {
            Some([_, _, width, height]) => {
                self.say(&format!("The trimmed crop is {width} × {height} pixels."))
            }
            None => self.say(
                "The trimmed crop could not be measured from the stacks. The picture shows every pixel.",
            ),
        }
    }

    /// The trimmed crop of the open store, measured now when its record
    /// lacks it. This waits for the measurement.
    pub(super) fn measure_trimmed_crop_now(&mut self) {
        if self.band_info.trimmed_crop.is_some() {
            return;
        }
        let measured = self
            .store_path()
            .and_then(psf_studio_core::prepare::measure_trimmed_crop);
        self.set_trimmed_crop(measured);
    }

    /// Return commits the crop being set and Escape cancels it. Escape
    /// first closes an open menu of the tool. Returns whether the key was
    /// taken.
    pub(super) fn press_crop_key(&mut self, keystroke: &gpui::Keystroke) -> bool {
        if self.crop_session.is_none() || self.tool != Tool::Crop {
            return false;
        }
        match keystroke.key.as_str() {
            "enter" => {
                self.commit_crop();
                true
            }
            "escape" if self.open_menu.as_deref().is_some_and(is_crop_menu) => {
                self.open_menu = None;
                true
            }
            "escape"
                if self.layer_menu.is_none()
                    && self.color_picker.is_none()
                    && self.picking.is_none()
                    && !self.view_stretch_open
                    && !self.proof_open =>
            {
                self.cancel_crop();
                true
            }
            _ => false,
        }
    }

    /// The Crop tool's settings, for the tool options bar.
    pub(super) fn crop_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(session) = &self.crop_session else {
            return vec![Self::note("Open a picture to crop it.").into_any_element()];
        };
        let frame = session.frame();
        let (quarters, rest) = quarters_and_rest(frame.angle);
        let ratio = self.crop_ratio;
        let overlay = self.crop_overlay;

        let ratio_picks = RATIOS
            .into_iter()
            .enumerate()
            .map(|(index, listed)| {
                Self::act(
                    listed.label(),
                    ("crop-ratio", index),
                    listed == ratio,
                    cx,
                    move |this| this.set_crop_ratio(listed),
                )
            })
            .collect();
        let overlay_picks = OVERLAYS
            .into_iter()
            .enumerate()
            .map(|(index, listed)| {
                Self::act(
                    listed.label(),
                    ("crop-overlay", index),
                    listed == overlay,
                    cx,
                    move |this| this.set_crop_overlay(listed),
                )
                .tooltip(tip(listed.label(), listed.what()))
            })
            .collect();

        let mut settings = vec![self.bar_menu(
            RATIO_MENU,
            "Ratio",
            "The frame's shape",
            ratio.label(),
            ratio_picks,
            cx,
        )];
        if ratio == Ratio::Custom {
            settings.push(
                div()
                    .id("crop-custom")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .child(self.bar_number(
                        SliderId::CropRatioWidth,
                        "Ratio width",
                        self.crop_custom[0],
                        cx,
                    ))
                    .child(":")
                    .child(self.bar_number(
                        SliderId::CropRatioHeight,
                        "Ratio height",
                        self.crop_custom[1],
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        settings.push(
            Self::act("Swap", "crop-ratio-swap", false, cx, |this| {
                this.swap_crop_ratio()
            })
            .flex_none()
            .text_xs()
            .tooltip(tip("Swap width and height", "Such as 3:2 to 2:3"))
            .into_any_element(),
        );
        settings.push(self.bar_menu(
            OVERLAY_MENU,
            "Guides",
            "Lines for composing, not exported",
            overlay.label().to_string(),
            overlay_picks,
            cx,
        ));
        if overlay == Overlay::GoldenSpiral {
            settings.push(
                Self::act("Flip spiral", "crop-spiral-flip", false, cx, |this| {
                    this.flip_crop_spiral()
                })
                .flex_none()
                .text_xs()
                .tooltip(tip("Flip spiral", "Next orientation"))
                .into_any_element(),
            );
        }
        settings.push(
            div()
                .id("crop-angle")
                .flex_none()
                .w(px(250.0))
                .child(self.value_slider(
                    "Angle",
                    rest,
                    -45.0,
                    45.0,
                    true,
                    SliderId::CropAngle,
                    0,
                    cx,
                ))
                .tooltip(tip("Angle", "Drag, or click the number to type"))
                .into_any_element(),
        );
        settings.push(
            Self::segmented()
                .flex_none()
                .text_xs()
                .child(
                    Self::act("90° left", "crop-turn-left", false, cx, |this| {
                        this.quarter_turn_crop(false)
                    })
                    .tooltip(tip("Rotate 90° left", "Rotate counter-clockwise")),
                )
                .child(
                    Self::act("90° right", "crop-turn-right", false, cx, |this| {
                        this.quarter_turn_crop(true)
                    })
                    .tooltip(tip("Rotate 90° right", "Rotate clockwise")),
                )
                .into_any_element(),
        );
        settings.push(
            Self::act("Reset angle", "crop-angle-reset", false, cx, |this| {
                this.set_crop_angle(0.0)
            })
            .flex_none()
            .text_xs()
            .tooltip(tip("Reset angle", "Back to 0°"))
            .into_any_element(),
        );
        let turned = if quarters == 0.0 {
            String::new()
        } else {
            format!(" · turned {:.2}° in all", frame.angle)
        };
        settings.push(
            div()
                .id("crop-size")
                .flex_none()
                .text_xs()
                .text_color(rgb(super::panes::QUIET))
                .whitespace_nowrap()
                .child(format!(
                    "{:.0} × {:.0} px{turned}",
                    frame.size[0], frame.size[1]
                ))
                .tooltip(tip("Cropped size", "Width and height in pixels"))
                .into_any_element(),
        );
        settings.push(
            Self::segmented()
                .flex_none()
                .text_xs()
                .child(
                    div()
                        .id("crop-commit")
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .bg(rgb(super::panes::SELECTED))
                        .child("Commit crop")
                        .tooltip(tip("Commit crop", "Apply the crop (Return)"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_menu = None;
                            this.commit_crop();
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("crop-cancel")
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .bg(rgb(super::panes::CONTROL))
                        .child("Cancel crop")
                        .tooltip(tip("Cancel crop", "Leave the picture as it was (Escape)"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_menu = None;
                            this.cancel_crop();
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
        settings
    }

    /// A menu of the tool options bar: its name, then a button that shows
    /// the choice in force and opens the others in a list under it, over
    /// the canvas.
    fn bar_menu(
        &self,
        key: &'static str,
        name: &'static str,
        what: &'static str,
        current: String,
        picks: Vec<gpui::Stateful<gpui::Div>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.open_menu.as_deref() == Some(key);
        let head = div()
            .id(SharedString::from(format!("menu-{key}")))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(2.0))
            .rounded_sm()
            .text_xs()
            .whitespace_nowrap()
            .cursor_pointer()
            .role(gpui::Role::Button)
            .aria_label(format!("{name}: {current}"))
            .bg(rgb(if open {
                super::panes::SELECTED
            } else {
                super::panes::CONTROL
            }))
            .child(current)
            .child(div().text_color(rgb(super::panes::QUIET)).child(if open {
                "▴"
            } else {
                "▾"
            }))
            .tooltip(tip(name, what))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_menu = if this.open_menu.as_deref() == Some(key) {
                    None
                } else {
                    Some(key.to_string())
                };
                cx.stop_propagation();
                cx.notify();
            }));
        let list = open.then(|| {
            // Drawn after everything else, so the list is over the canvas
            // and a click on it is not a press on the picture.
            gpui::deferred(
                div()
                    .id(SharedString::from(format!("menu-list-{key}")))
                    .absolute()
                    .top(px(26.0))
                    .left_0()
                    .min_w(px(140.0))
                    .flex()
                    .flex_col()
                    .gap_px()
                    .p_1()
                    .rounded_md()
                    .bg(rgb(super::panes::PANE))
                    .border_1()
                    .border_color(rgb(super::panes::CONTROL))
                    .shadow_lg()
                    .text_xs()
                    .role(gpui::Role::Menu)
                    .aria_label(name)
                    .occlude()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(picks),
            )
            .with_priority(1)
        });
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(super::panes::QUIET))
                    .whitespace_nowrap()
                    .child(name),
            )
            .child(div().relative().child(head).children(list))
            .into_any_element()
    }

    /// A number of the tool options bar that a click turns into a field:
    /// one of the custom ratio's two.
    fn bar_number(
        &self,
        id: SliderId,
        name: &'static str,
        value: f64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let range = super::sliders::ValueRange {
            low: CUSTOM_RANGE.0,
            high: CUSTOM_RANGE.1,
        };
        let typing = self
            .slider_entry
            .as_ref()
            .filter(|(typed, _)| *typed == id)
            .map(|(_, text)| text.clone());
        let key = usize::from(id == SliderId::CropRatioHeight);
        match typing {
            Some(text) => {
                let focus = self
                    .entry_focus
                    .clone()
                    .unwrap_or_else(|| cx.focus_handle());
                div()
                    .id(("crop-number-entry", key))
                    .track_focus(&focus)
                    .min_w(px(36.0))
                    .px_1()
                    .rounded_sm()
                    .bg(rgb(super::panes::CONTROL))
                    .border_1()
                    .border_color(rgb(super::panes::SELECTED))
                    .cursor_text()
                    .child(format!("{text}▏"))
                    .on_key_down(cx.listener(
                        move |this, event: &gpui::KeyDownEvent, window, cx| {
                            this.type_in_slider(id, Some(range), &event.keystroke, window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        },
                    ))
                    .into_any_element()
            }
            None => div()
                .id(("crop-number", key))
                .min_w(px(28.0))
                .px_1()
                .rounded_sm()
                .cursor_text()
                .bg(rgb(super::panes::CONTROL))
                .role(gpui::Role::Button)
                .aria_label(name)
                .child(super::sliders::shown(value, false))
                .tooltip(tip(name, "Click to type"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let focus = this
                        .entry_focus
                        .get_or_insert_with(|| cx.focus_handle())
                        .clone();
                    this.slider_entry = Some((id, super::sliders::shown(value, false)));
                    this.slider_owner = Some(this.slider_owner_now());
                    focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .into_any_element(),
        }
    }

    /// A custom ratio's number from its field's position in
    /// [`CUSTOM_RANGE`].
    pub(super) fn crop_custom_at(position: f32) -> f64 {
        CUSTOM_RANGE.0 + (CUSTOM_RANGE.1 - CUSTOM_RANGE.0) * f64::from(position)
    }
}

impl Studio {
    /// The control socket's `crop`: drives the Crop tool as the bar above
    /// the canvas and the pointer do, in the order a person would, and
    /// answers with the crop as it then is.
    pub(super) fn control_crop(
        &mut self,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        use serde_json::Value;
        // The document's crop set outright, as the Final picture's Auto,
        // Trimmed and Whole do.
        match params["set"].as_str() {
            None => {}
            Some("automatic") => self.document.crop = self.automatic_crop_as_turned(),
            Some("whole") => self.document.crop = CropRecord::Whole,
            Some("trimmed") => {
                self.document.crop = CropRecord::Trimmed;
                // The answer gives the crop, so it waits for a store
                // that has not measured it.
                self.measure_trimmed_crop_now();
            }
            Some(other) => {
                return Err(format!(
                    "`set` is automatic, trimmed or whole, not `{other}`"
                ))
            }
        }
        // A turn of the picture needs no tool in hand.
        match params["turn"].as_str() {
            None => {}
            Some("right") => self.turn_picture(1),
            Some("half") => self.turn_picture(2),
            Some("left") => self.turn_picture(-1),
            Some(other) => return Err(format!("`turn` is left, right or half, not `{other}`")),
        }
        match params["tool"].as_bool() {
            Some(true) => self.tool = Tool::Crop,
            Some(false) if self.tool == Tool::Crop => self.tool = Tool::Pan,
            _ => {}
        }
        // The tool in hand starts the crop, and put down commits it.
        self.refresh_canvas();
        let setting = [
            "ratio",
            "swap",
            "overlay",
            "flip_spiral",
            "angle",
            "rotate",
            "frame",
            "drag",
            "move",
            "commit",
            "cancel",
        ]
        .iter()
        .any(|key| !params[*key].is_null());
        if setting && self.crop_session.is_none() {
            return Err(
                "the Crop tool is not in hand: send `tool` true first, with a picture open"
                    .to_string(),
            );
        }
        if let Some(key) = params["ratio"].as_str() {
            let (ratio, custom) = Ratio::named(key).ok_or_else(|| {
                format!("`{key}` is not a ratio: free, original, custom, a listed ratio such as 3:2, or any width:height")
            })?;
            if let Some(custom) = custom {
                self.crop_custom = custom;
            }
            self.set_crop_ratio(ratio);
        }
        if params["swap"].as_bool() == Some(true) {
            self.swap_crop_ratio();
        }
        if let Some(key) = params["overlay"].as_str() {
            let overlay = Overlay::named(key).ok_or_else(|| {
                let keys: Vec<&str> = OVERLAYS.iter().map(|overlay| overlay.key()).collect();
                format!("`{key}` is not an overlay: {}", keys.join(", "))
            })?;
            self.set_crop_overlay(overlay);
        }
        if params["flip_spiral"].as_bool() == Some(true) {
            self.flip_crop_spiral();
        }
        match params["rotate"].as_str() {
            None => {}
            Some("left") => self.quarter_turn_crop(false),
            Some("right") => self.quarter_turn_crop(true),
            Some(other) => return Err(format!("`rotate` is left or right, not `{other}`")),
        }
        if let Some(angle) = params["angle"].as_f64() {
            self.set_crop_angle(angle);
        }
        let ratio = self.crop_ratio_value();
        if let Some(session) = &mut self.crop_session {
            match &params["frame"] {
                Value::Null => {}
                Value::String(word) if word == "largest" => session.widen(ratio),
                frame => {
                    let [x, y, width, height] = serde_json::from_value::<[f64; 4]>(frame.clone())
                        .map_err(|_| {
                        "`frame` is [x, y, width, height] in document pixels, or \"largest\""
                            .to_string()
                    })?;
                    session.place([x, y, x + width, y + height]);
                    if let Some(ratio) = ratio {
                        session.fit_ratio(ratio);
                    }
                }
            }
            if let Ok(by) = serde_json::from_value::<[f64; 2]>(params["move"].clone()) {
                session.move_by(by);
            }
            if !params["drag"].is_null() {
                let handle = params["drag"]["handle"]
                    .as_str()
                    .and_then(CropHandle::named)
                    .ok_or_else(|| {
                        let names: Vec<&str> =
                            CropHandle::ALL.iter().map(|handle| handle.name()).collect();
                        format!("`drag.handle` is one of {}", names.join(", "))
                    })?;
                let to = serde_json::from_value::<[f64; 2]>(params["drag"]["to"].clone())
                    .map_err(|_| "`drag.to` is [x, y] in document pixels".to_string())?;
                session.press_handle(handle);
                session.drag_to(to, ratio);
                session.release();
            }
        }
        self.show_crop();
        if params["commit"].as_bool() == Some(true) {
            self.commit_crop();
        } else if params["cancel"].as_bool() == Some(true) {
            self.cancel_crop();
        }
        if params["fit"].as_bool() == Some(true) {
            self.canvas.edit(|canvas| canvas.fit());
        }
        // A drag of the pointer over the window, as the mouse does it: a
        // press at the first point, a move to each of the others and a
        // release at the last. The window takes it after this answer.
        if !params["pointer"].is_null() {
            let path = serde_json::from_value::<Vec<[f32; 2]>>(params["pointer"].clone())
                .ok()
                .filter(|path| path.len() >= 2)
                .ok_or_else(|| {
                    "`pointer` is a list of two or more [x, y] window points".to_string()
                })?;
            let at = |point: [f32; 2]| gpui::point(px(point[0]), px(point[1]));
            let modifiers = gpui::Modifiers::default();
            let mut inputs = vec![gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position: at(path[0]),
                modifiers,
                click_count: 1,
                first_mouse: false,
            })];
            inputs.extend(path[1..].iter().map(|point| {
                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                    position: at(*point),
                    pressed_button: Some(gpui::MouseButton::Left),
                    modifiers,
                })
            }));
            inputs.push(gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position: at(path[path.len() - 1]),
                modifiers,
                click_count: 1,
            }));
            if let Some(control) = self.control.as_mut() {
                control.inputs.extend(inputs);
            }
        }
        // A key pressed in the window, as the keyboard does it: Return
        // commits the crop and Escape cancels it.
        match params["key"].as_str() {
            None => {}
            Some(key @ ("enter" | "escape")) => {
                let keystroke =
                    gpui::Keystroke::parse(if key == "enter" { "enter" } else { "escape" })
                        .map_err(|error| error.to_string())?;
                if let Some(control) = self.control.as_mut() {
                    control
                        .inputs
                        .push(gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
                            keystroke,
                            is_held: false,
                            prefer_character_input: false,
                        }));
                }
            }
            Some(other) => return Err(format!("`key` is enter or escape, not `{other}`")),
        }
        Ok(self.crop_state())
    }

    /// The crop as the control socket reports it: the document's, and the
    /// frame being set while the Crop tool is in hand.
    pub(super) fn crop_state(&self) -> serde_json::Value {
        use serde_json::json;
        let frame = |frame: CropFrame| {
            let [left, top, right, bottom] = frame.rect();
            json!({
                "x": left,
                "y": top,
                "width": right - left,
                "height": bottom - top,
                "angle": frame.angle,
                "center": frame.center,
                "corners_in_document": frame.corners(),
            })
        };
        let view = self.canvas.read(|shared| {
            json!({
                "center": shared.canvas.view.center,
                "zoom": shared.canvas.view.zoom,
                "turn": shared.canvas.turn,
            })
        });
        // Where the first pane shows the frame, in window points: what a
        // `pointer` drag is aimed with.
        let bounds = self.canvas_bounds.get();
        let scale = f64::from(self.scale_factor.max(1.0));
        let in_window = self.canvas.read(|shared| {
            let canvas = &shared.canvas;
            let pane = canvas.pane(0);
            let shown = canvas.crop.map(|crop| crop.map(f64::from))?;
            let center = [(shown[0] + shown[2]) / 2.0, (shown[1] + shown[3]) / 2.0];
            let from_view = crate::studio_model::turned(
                [
                    center[0] - canvas.view.center[0],
                    center[1] - canvas.view.center[1],
                ],
                canvas.turn,
            );
            let middle = [
                f64::from(f32::from(bounds.origin.x))
                    + (f64::from(pane[0])
                        + f64::from(pane[2]) / 2.0
                        + from_view[0] * canvas.view.zoom)
                        / scale,
                f64::from(f32::from(bounds.origin.y))
                    + (f64::from(pane[1])
                        + f64::from(pane[3]) / 2.0
                        + from_view[1] * canvas.view.zoom)
                        / scale,
            ];
            let half = [
                (shown[2] - shown[0]) / 2.0 * canvas.view.zoom / scale,
                (shown[3] - shown[1]) / 2.0 * canvas.view.zoom / scale,
            ];
            Some([
                middle[0] - half[0],
                middle[1] - half[1],
                middle[0] + half[0],
                middle[1] + half[1],
            ])
        });
        json!({
            "tool_in_hand": self.tool == Tool::Crop,
            "document": self.document.crop,
            // What the picture keeps as left, top, right and bottom, or
            // null for every pixel. A turned crop gives the largest
            // upright rectangle inside it.
            "kept": self.crop_rect(),
            "document_frame": frame(CropFrame::of_record(self.document.crop, self.crop_limit())),
            "setting": self.crop_session.map(|session| json!({
                "frame": frame(session.frame()),
                "changed": session.changed(),
                "limit": session.limit(),
            })),
            "ratio": self.crop_ratio.key(),
            "ratio_value": self.crop_ratio_value(),
            "custom": self.crop_custom,
            "overlay": self.crop_overlay.key(),
            "spiral": self.crop_spiral,
            "guide_lines": self.crop_session.map(|session| {
                guide_lines(self.crop_overlay, session.frame().aspect(), self.crop_spiral).len()
            }),
            "view": view,
            "frame_in_window": in_window,
        })
    }
}

/// The least and the greatest number a custom ratio's field takes.
const CUSTOM_RANGE: (f64, f64) = (0.01, 10_000.0);

/// The keys of the tool's two menus.
const RATIO_MENU: &str = "crop-ratio";
const OVERLAY_MENU: &str = "crop-overlay";

fn is_crop_menu(key: &str) -> bool {
    key == RATIO_MENU || key == OVERLAY_MENU
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_model::turned;

    const LIMIT: [f64; 4] = [0.0, 0.0, 600.0, 400.0];

    fn region(x: i32, y: i32, width: u32, height: u32, angle: f32) -> CropRecord {
        CropRecord::Region {
            x,
            y,
            width,
            height,
            angle,
        }
    }

    #[test]
    fn a_crop_is_written_only_when_it_is_committed_and_only_when_it_changed() {
        // Taken in hand and put down: nothing to write, whatever the
        // document had.
        for before in [
            CropRecord::Automatic,
            CropRecord::Whole,
            region(50, 40, 300, 200, 0.0),
            region(150, 100, 300, 200, 12.5),
        ] {
            let mut session = CropSession::begin(before, LIMIT);
            assert!(!session.changed());
            assert_eq!(session.commit(), CropEnd::Unchanged);
            assert_eq!(session.cancel(), CropEnd::Unchanged);
            assert!(session.is_for(before, LIMIT));
            assert!(!session.is_for(before, [0.0, 0.0, 601.0, 400.0]));
        }
        // An automatic crop shows the whole of what the inputs cover.
        let session = CropSession::begin(CropRecord::Automatic, LIMIT);
        assert_eq!(session.frame().rect(), LIMIT);

        // A change is the document's crop once committed.
        let mut session = CropSession::begin(CropRecord::Automatic, LIMIT);
        session.press_handle(CropHandle::Right);
        assert!(session.drag_to([400.0, 200.0], None));
        session.release();
        assert!(session.changed());
        assert_eq!(
            session.commit(),
            CropEnd::Cropped(region(0, 0, 400, 400, 0.0))
        );
        // Committing does not change the session: the caller writes the
        // crop and ends it.
        assert!(session.changed());

        // Cancelled, the same change writes nothing and the frame is the
        // document's again.
        assert_eq!(session.cancel(), CropEnd::Unchanged);
        assert!(!session.changed());
        assert_eq!(session.frame().rect(), LIMIT);
        assert_eq!(session.commit(), CropEnd::Unchanged);

        // A frame dragged away and back to where it was is not a change.
        let mut session = CropSession::begin(region(50, 40, 300, 200, 0.0), LIMIT);
        session.press([200.0, 140.0], 4.0);
        assert!(session.drag_to([230.0, 150.0], None));
        assert!(session.changed());
        assert!(session.drag_to([200.0, 140.0], None));
        assert!(!session.changed());
        assert_eq!(session.commit(), CropEnd::Unchanged);
    }

    #[test]
    fn a_crop_committed_again_starts_from_the_whole_picture_and_can_be_widened() {
        let narrow = region(200, 150, 100, 80, 0.0);
        let mut session = CropSession::begin(narrow, LIMIT);
        assert_eq!(session.frame().rect(), [200.0, 150.0, 300.0, 230.0]);
        // The frame is pulled out past what the document's crop kept.
        session.press_handle(CropHandle::BottomRight);
        session.drag_to([900.0, 900.0], None);
        assert_eq!(
            session.commit(),
            CropEnd::Cropped(region(200, 150, 400, 250, 0.0))
        );
        session.widen(None);
        assert_eq!(
            session.commit(),
            CropEnd::Cropped(region(0, 0, 600, 400, 0.0))
        );
    }

    #[test]
    fn a_press_resizes_moves_or_turns_by_where_it_is() {
        let mut session = CropSession::begin(region(200, 100, 200, 200, 0.0), LIMIT);
        // Inside: the frame moves with the pointer.
        session.press([300.0, 200.0], 5.0);
        session.drag_to([320.0, 190.0], None);
        session.release();
        assert_eq!(session.frame().rect(), [220.0, 90.0, 420.0, 290.0]);
        // On a corner: the frame is resized, here to a ratio.
        session.press([420.0, 290.0], 5.0);
        session.drag_to([520.0, 200.0], Some(2.0));
        session.release();
        assert_eq!(session.frame().rect(), [220.0, 90.0, 520.0, 240.0]);
        // Outside: the picture turns by the angle the pointer goes round
        // the frame's centre, here a twelfth of a turn clockwise.
        let center = session.frame().center;
        session.press([center[0] + 250.0, center[1]], 5.0);
        let pointer = turned([250.0, 0.0], 30.0);
        session.drag_to([center[0] + pointer[0], center[1] + pointer[1]], None);
        assert!((session.frame().angle - 30.0).abs() < 1e-9);
        // The picture has turned, so the pointer held still on the screen
        // is now over another document point, 30 degrees back. Asking
        // again from there turns no further.
        let held = turned([250.0, 0.0], 0.0);
        let frame = session.frame();
        session.drag_to(frame.in_document(turned(held, 30.0)), None);
        assert!((session.frame().angle - 30.0).abs() < 1e-9);
        session.release();
        // With no button held a move changes nothing.
        assert!(!session.drag_to([0.0, 0.0], None));
    }

    /// The top bar's Turn buttons turn the picture by quarter turns: the
    /// crop covers the same part of the picture, and a picture turned
    /// back is as it was.
    #[test]
    fn a_picture_is_turned_by_quarter_turns_without_cropping_it() {
        let covers = |record: CropRecord| CropFrame::of_record(record, LIMIT).bounds();
        // 90° right: the automatic crop's width and height change places.
        let right = turned_record(CropRecord::Automatic, LIMIT, 1).unwrap();
        assert_eq!(right, region(100, -100, 400, 600, 90.0));
        assert_eq!(covers(right), LIMIT);
        // 180°, and 90° left, which is three quarter turns right.
        let half = turned_record(CropRecord::Automatic, LIMIT, 2).unwrap();
        assert_eq!(half, region(0, 0, 600, 400, 180.0));
        let left = turned_record(CropRecord::Automatic, LIMIT, -1).unwrap();
        assert_eq!(left, region(100, -100, 400, 600, -90.0));
        assert_eq!(turned_record(CropRecord::Automatic, LIMIT, 3), Some(left));
        assert_eq!(turned_record(right, LIMIT, 1), Some(half));
        // Turned back, the picture has its automatic crop again.
        assert_eq!(turned_record(right, LIMIT, -1), Some(CropRecord::Automatic));
        assert_eq!(turned_record(half, LIMIT, 2), Some(CropRecord::Automatic));
        // A whole turn changes nothing.
        assert_eq!(turned_record(CropRecord::Automatic, LIMIT, 0), None);
        assert_eq!(turned_record(right, LIMIT, 4), None);
        // A picture that shows every pixel is turned as one with the
        // automatic crop.
        assert_eq!(turned_record(CropRecord::Whole, LIMIT, 1), Some(right));
        // So is a picture with the trimmed crop, which is upright only.
        assert_eq!(turned_record(CropRecord::Trimmed, LIMIT, 1), Some(right));
        // A crop a person drew keeps its part of the picture.
        let drawn = region(100, 100, 300, 200, 0.0);
        let turned = turned_record(drawn, LIMIT, 1).unwrap();
        assert_eq!(turned, region(150, 50, 200, 300, 90.0));
        assert_eq!(covers(turned), covers(drawn));
        assert_eq!(turned_record(turned, LIMIT, -1), Some(drawn));
        // Auto on a turned picture is the whole limit, still turned.
        assert_eq!(automatic_turned(LIMIT, 0), CropRecord::Automatic);
        assert_eq!(automatic_turned(LIMIT, turned.quarter_turns()), right);
        assert_eq!(automatic_turned(LIMIT, half.quarter_turns()), half);
        assert_eq!(left.quarter_turns(), 3);
        assert_eq!(region(10, 10, 80, 60, 12.5).quarter_turns(), 0);
        // A quarter turn starts on a whole pixel only when the width and
        // the height are both even or both odd. A picture 600 by 401 gives
        // up one column while it is on its side, and has it back at 180°
        // and upright.
        let odd = [0.0, 0.0, 600.0, 401.0];
        let side = turned_record(CropRecord::Automatic, odd, 1).unwrap();
        assert_eq!(side, region(100, -99, 401, 599, 90.0));
        assert_eq!(
            turned_record(side, odd, 1),
            Some(region(0, 0, 600, 401, 180.0))
        );
        assert_eq!(turned_record(side, odd, -1), Some(CropRecord::Automatic));
    }

    #[test]
    fn a_turn_shrinks_the_frame_and_turning_back_gives_it_back() {
        let mut session = CropSession::begin(CropRecord::Automatic, LIMIT);
        session.turn_to(10.0);
        let turned = session.frame();
        assert!(turned.fits(LIMIT) && turned.size[0] < 600.0);
        assert!((turned.aspect() - 1.5).abs() < 1e-9);
        session.turn_to(20.0);
        assert!(session.frame().size[0] < turned.size[0]);
        session.turn_to(10.0);
        assert_eq!(session.frame(), turned);
        session.turn_to(0.0);
        assert_eq!(session.frame().rect(), LIMIT);
        assert!(!session.changed());
        // A committed turn records the angle.
        session.turn_to(-7.5);
        let CropEnd::Cropped(CropRecord::Region { angle, .. }) = session.commit() else {
            panic!("a turned crop is a change");
        };
        assert_eq!(angle, -7.5);
        // A quarter turn keeps what the frame covers, and with a ratio the
        // frame is fitted to the ratio again.
        let mut session = CropSession::begin(region(100, 100, 300, 200, 0.0), LIMIT);
        session.quarter_turn(true, None);
        assert_eq!(
            (session.frame().size, session.frame().angle),
            ([200.0, 300.0], 90.0)
        );
        session.quarter_turn(false, Some(1.5));
        assert_eq!(session.frame().angle, 0.0);
        assert!((session.frame().aspect() - 1.5).abs() < 1e-9);
    }

    #[test]
    fn an_angle_is_quarter_turns_and_a_rest_within_45_degrees() {
        assert_eq!(quarters_and_rest(0.0), (0.0, 0.0));
        assert_eq!(quarters_and_rest(97.5), (1.0, 7.5));
        assert_eq!(quarters_and_rest(-100.0), (-1.0, -10.0));
        assert_eq!(quarters_and_rest(180.0), (2.0, 0.0));
        assert_eq!(quarters_and_rest(44.0), (0.0, 44.0));
    }

    #[test]
    fn every_ratio_has_a_name_and_a_value() {
        let labels: Vec<String> = RATIOS.iter().map(|ratio| ratio.label()).collect();
        assert_eq!(
            labels,
            [
                "Free", "Original", "1:1", "4:5", "5:4", "3:2", "2:3", "4:3", "3:4", "16:9",
                "9:16", "Custom"
            ]
        );
        let custom = [7.0, 5.0];
        assert_eq!(Ratio::Free.value(custom, LIMIT), None);
        assert_eq!(Ratio::Original.value(custom, LIMIT), Some(1.5));
        assert_eq!(Ratio::Fixed(16, 9).value(custom, LIMIT), Some(16.0 / 9.0));
        assert_eq!(Ratio::Custom.value(custom, LIMIT), Some(1.4));
        assert_eq!(Ratio::Custom.value([1.0, 0.0], LIMIT), None);
        // The control socket's names.
        assert_eq!(Ratio::named("free"), Some((Ratio::Free, None)));
        assert_eq!(Ratio::named("16:9"), Some((Ratio::Fixed(16, 9), None)));
        assert_eq!(
            Ratio::named("2.35:1"),
            Some((Ratio::Custom, Some([2.35, 1.0])))
        );
        assert_eq!(Ratio::named("wide"), None);
        assert_eq!(Ratio::named("0:1"), None);
    }

    #[test]
    fn every_overlay_has_a_name_and_its_lines_are_inside_the_frame() {
        let labels: Vec<&str> = OVERLAYS.iter().map(|overlay| overlay.label()).collect();
        assert_eq!(
            labels,
            [
                "None",
                "Rule of thirds",
                "Grid",
                "Diagonals",
                "Golden ratio",
                "Golden spiral",
                "Center cross"
            ]
        );
        for overlay in OVERLAYS {
            assert_eq!(Overlay::named(overlay.key()), Some(overlay));
            for aspect in [0.5, 1.0, 1.5, 3.0] {
                for spiral in 0..SPIRAL_ORIENTATIONS {
                    let lines = guide_lines(overlay, aspect, spiral);
                    assert!(lines.len() <= psf_studio_render::MAX_GUIDES);
                    assert_eq!(lines.is_empty(), overlay == Overlay::None);
                    for line in lines {
                        assert!(
                            line.iter().all(|value| (-1e-4..=1.0001).contains(value)),
                            "{overlay:?} at {aspect}: {line:?}"
                        );
                    }
                }
            }
        }
        assert_eq!(guide_lines(Overlay::Thirds, 1.5, 0).len(), 4);
        assert_eq!(
            guide_lines(Overlay::CentreCross, 1.5, 0),
            [[0.5, 0.0, 0.5, 1.0], [0.0, 0.5, 1.0, 0.5]]
        );
        // A frame twice as wide as high: eight columns and four rows.
        assert_eq!(guide_lines(Overlay::Grid, 2.0, 0).len(), 7 + 3);
        let golden = guide_lines(Overlay::GoldenRatio, 1.0, 0);
        assert!((golden[0][0] - 0.381_966).abs() < 1e-5);
        assert!((golden[1][0] - 0.618_034).abs() < 1e-5);
    }

    #[test]
    fn the_golden_spiral_is_one_line_from_a_corner_and_each_orientation_differs() {
        let lines = guide_lines(Overlay::GoldenSpiral, 1.5, 0);
        assert_eq!(lines.len(), SPIRAL_STEPS.iter().sum::<usize>());
        assert_eq!(lines.len(), psf_studio_render::MAX_GUIDES);
        // It starts at the frame's bottom left corner and each line starts
        // where the last ended.
        assert!(lines[0][0].abs() < 1e-6 && (lines[0][1] - 1.0).abs() < 1e-6);
        for pair in lines.windows(2) {
            assert!((pair[0][2] - pair[1][0]).abs() < 1e-6);
            assert!((pair[0][3] - pair[1][1]).abs() < 1e-6);
        }
        // The first quarter ends at the top of the frame, 1/PHI across.
        let end = lines[SPIRAL_STEPS[0] - 1];
        assert!((f64::from(end[2]) - 1.0 / PHI).abs() < 1e-6 && end[3].abs() < 1e-6);
        let mut seen: Vec<Vec<[f32; 4]>> = Vec::new();
        for spiral in 0..SPIRAL_ORIENTATIONS {
            let lines = guide_lines(Overlay::GoldenSpiral, 1.5, spiral);
            assert!(!seen.contains(&lines), "orientation {spiral} is its own");
            seen.push(lines);
        }
    }
}
