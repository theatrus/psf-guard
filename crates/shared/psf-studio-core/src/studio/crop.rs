//! The geometry of a crop frame: the rectangle the Crop tool shows over the
//! picture, which may be turned.
//!
//! A frame has a centre in document pixels, a width and a height, and an
//! angle. On the canvas the frame is always upright and the picture is
//! turned under it, clockwise by the angle. In the document the picture is
//! upright, so the frame covers a rectangle turned the other way about its
//! centre. The cropped picture has the frame's width and height.
//!
//! Every function here keeps the frame inside a limit: a rectangle of the
//! document, as left, top, right and bottom, which is the part every input
//! covers. A frame is inside the limit when its four corners are, as the
//! document has them.

use super::document::CropRecord;

/// The least width and height of a crop frame, in document pixels. A frame
/// smaller than this is too small to be meant.
pub const MIN_CROP: f64 = 8.0;

/// How many pixels beyond a turned frame's bounds an export renders, where
/// the document has them: what Seiza's Lanczos-3 reads on each side of a
/// sample.
pub const TURN_MARGIN: f64 = 3.0;

/// How far past the limit a corner may be and still count as inside it, in
/// document pixels: the error of the arithmetic, not a distance a person
/// can see.
const SLACK: f64 = 1e-6;

/// The sine and cosine of an angle in degrees, exact at quarter turns.
fn sin_cos(degrees: f64) -> (f64, f64) {
    let quarters = degrees / 90.0;
    if quarters == quarters.round() {
        match (quarters as i64).rem_euclid(4) {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        }
    } else {
        degrees.to_radians().sin_cos()
    }
}

/// `vector` turned clockwise by `degrees`, as a screen whose y axis points
/// down shows it. A document vector turned by a frame's angle is that
/// vector as the canvas draws it; a canvas vector turned by the angle's
/// negative is the document's.
pub fn turned(vector: [f64; 2], degrees: f64) -> [f64; 2] {
    let (sin, cos) = sin_cos(degrees);
    [
        vector[0] * cos - vector[1] * sin,
        vector[0] * sin + vector[1] * cos,
    ]
}

/// `degrees` as an angle from just above -180 to 180. An angle within a
/// millionth of a degree of a quarter turn is that quarter turn, so a
/// picture turned by quarter turns keeps its pixels as they are.
fn whole_angle(degrees: f64) -> f64 {
    if !degrees.is_finite() {
        return 0.0;
    }
    let mut angle = degrees.rem_euclid(360.0);
    if angle > 180.0 {
        angle -= 360.0;
    }
    let quarter = (angle / 90.0).round() * 90.0;
    if (angle - quarter).abs() < 1e-6 {
        angle = quarter;
    }
    if angle == -180.0 {
        180.0
    } else {
        angle
    }
}

/// One of the eight places a crop frame is resized from: a side or a
/// corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropHandle {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl CropHandle {
    /// Every handle, corners first.
    pub const ALL: [CropHandle; 8] = [
        CropHandle::TopLeft,
        CropHandle::TopRight,
        CropHandle::BottomLeft,
        CropHandle::BottomRight,
        CropHandle::Left,
        CropHandle::Right,
        CropHandle::Top,
        CropHandle::Bottom,
    ];

    /// Which way the handle is from the frame's centre, across and down:
    /// -1, 0 or 1 each. A side's handle is 0 along the side.
    pub fn direction(self) -> [f64; 2] {
        match self {
            CropHandle::Left => [-1.0, 0.0],
            CropHandle::Right => [1.0, 0.0],
            CropHandle::Top => [0.0, -1.0],
            CropHandle::Bottom => [0.0, 1.0],
            CropHandle::TopLeft => [-1.0, -1.0],
            CropHandle::TopRight => [1.0, -1.0],
            CropHandle::BottomLeft => [-1.0, 1.0],
            CropHandle::BottomRight => [1.0, 1.0],
        }
    }

    /// The handle's name as the control socket writes it.
    pub fn name(self) -> &'static str {
        match self {
            CropHandle::Left => "left",
            CropHandle::Right => "right",
            CropHandle::Top => "top",
            CropHandle::Bottom => "bottom",
            CropHandle::TopLeft => "top_left",
            CropHandle::TopRight => "top_right",
            CropHandle::BottomLeft => "bottom_left",
            CropHandle::BottomRight => "bottom_right",
        }
    }

    /// The handle with `name`.
    pub fn named(name: &str) -> Option<CropHandle> {
        CropHandle::ALL
            .into_iter()
            .find(|handle| handle.name() == name)
    }
}

/// What a press at a point of the canvas takes hold of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropGrip {
    /// A side or a corner: a drag resizes the frame.
    Handle(CropHandle),
    /// Inside the frame: a drag moves the frame over the picture.
    Inside,
    /// Outside the frame: a drag turns the picture.
    Outside,
}

/// A crop frame: see the module's description.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropFrame {
    /// The frame's centre, in document pixels.
    pub center: [f64; 2],
    /// The frame's width and height, in document pixels.
    pub size: [f64; 2],
    /// How far the picture is turned under the frame, in degrees clockwise.
    pub angle: f64,
}

/// A frame's centre and half its size along the canvas's axes, which is
/// where a drag is worked out: the frame is upright there.
#[derive(Clone, Copy)]
struct Upright {
    center: [f64; 2],
    half: [f64; 2],
}

impl Upright {
    fn between(self, other: Upright, share: f64) -> Upright {
        let mix = |a: f64, b: f64| a + (b - a) * share;
        Upright {
            center: [
                mix(self.center[0], other.center[0]),
                mix(self.center[1], other.center[1]),
            ],
            half: [
                mix(self.half[0], other.half[0]),
                mix(self.half[1], other.half[1]),
            ],
        }
    }
}

/// The limit a crop stays inside: the automatic crop when the store has
/// one, as x, y, width and height, or else the whole document of `size`.
/// Left, top, right and bottom.
pub fn crop_limit(automatic: Option<[u32; 4]>, size: (u32, u32)) -> [f64; 4] {
    match automatic {
        Some([x, y, width, height]) => [
            f64::from(x),
            f64::from(y),
            f64::from(x) + f64::from(width),
            f64::from(y) + f64::from(height),
        ],
        None => [0.0, 0.0, f64::from(size.0), f64::from(size.1)],
    }
}

impl CropFrame {
    /// The upright frame that covers `rect`: left, top, right and bottom.
    pub fn of_rect(rect: [f64; 4]) -> CropFrame {
        CropFrame {
            center: [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0],
            size: [rect[2] - rect[0], rect[3] - rect[1]],
            angle: 0.0,
        }
    }

    /// The frame of a document's crop, inside `limit`. An automatic crop
    /// and a whole picture are the limit itself, which is what the Crop
    /// tool lets a person widen a crop to.
    pub fn of_record(record: CropRecord, limit: [f64; 4]) -> CropFrame {
        let CropRecord::Region {
            x,
            y,
            width,
            height,
            angle,
        } = record
        else {
            return CropFrame::of_rect(limit);
        };
        let (left, top) = (f64::from(x), f64::from(y));
        let (right, bottom) = (left + f64::from(width), top + f64::from(height));
        let angle = whole_angle(f64::from(angle));
        if angle == 0.0 {
            // An upright rectangle keeps the part of it inside the limit.
            let kept = [
                left.max(limit[0]),
                top.max(limit[1]),
                right.min(limit[2]),
                bottom.min(limit[3]),
            ];
            return if kept[0] < kept[2] && kept[1] < kept[3] {
                CropFrame::of_rect(kept)
            } else {
                CropFrame::of_rect(limit)
            };
        }
        let frame = CropFrame {
            angle,
            ..CropFrame::of_rect([left, top, right, bottom])
        };
        // A turned rectangle that the limit no longer holds, because the
        // store was prepared again, is made smaller about its centre.
        frame.turned_to(angle, limit)
    }

    /// The crop this frame is, for the document: its place and size as
    /// whole pixels, inside `limit`. `None` for a frame smaller than
    /// [`MIN_CROP`].
    ///
    /// A frame turned by a quarter turn keeps the picture's pixels as they
    /// are, so its width and height are both even or both odd: the turned
    /// rectangle then starts on a whole pixel.
    pub fn record(&self, limit: [f64; 4]) -> Option<CropRecord> {
        let angle = whole_angle(self.angle);
        let [left, top, right, bottom] = self.rect();
        if angle == 0.0 {
            let x0 = left.max(limit[0]).round();
            let y0 = top.max(limit[1]).round();
            let x1 = right.min(limit[2]).round();
            let y1 = bottom.min(limit[3]).round();
            return (x1 - x0 >= MIN_CROP && y1 - y0 >= MIN_CROP).then_some(CropRecord::Region {
                x: x0 as i32,
                y: y0 as i32,
                width: (x1 - x0) as u32,
                height: (y1 - y0) as u32,
                angle: 0.0,
            });
        }
        let mut width = (self.size[0] + SLACK).floor();
        let mut height = (self.size[1] + SLACK).floor();
        let quarter = (angle / 90.0).round() * 90.0 == angle && angle != 180.0;
        if quarter && (width - height).rem_euclid(2.0) != 0.0 {
            if width >= height {
                width -= 1.0;
            } else {
                height -= 1.0;
            }
        }
        // Whole pixels can put a corner just past the limit. The frame is
        // then a pixel smaller each way, until it is inside.
        for _ in 0..8 {
            if width < MIN_CROP || height < MIN_CROP {
                return None;
            }
            let x = (self.center[0] - width / 2.0).round();
            let y = (self.center[1] - height / 2.0).round();
            let whole = CropFrame {
                center: [x + width / 2.0, y + height / 2.0],
                size: [width, height],
                angle,
            };
            if whole.fits(limit) {
                return Some(CropRecord::Region {
                    x: x as i32,
                    y: y as i32,
                    width: width as u32,
                    height: height as u32,
                    angle: angle as f32,
                });
            }
            width -= if quarter { 2.0 } else { 1.0 };
            height -= if quarter { 2.0 } else { 1.0 };
        }
        None
    }

    /// The frame before the picture is turned: left, top, right and bottom
    /// in document pixels.
    pub fn rect(&self) -> [f64; 4] {
        [
            self.center[0] - self.size[0] / 2.0,
            self.center[1] - self.size[1] / 2.0,
            self.center[0] + self.size[0] / 2.0,
            self.center[1] + self.size[1] / 2.0,
        ]
    }

    /// The frame's width over its height.
    pub fn aspect(&self) -> f64 {
        self.size[0] / self.size[1].max(f64::MIN_POSITIVE)
    }

    /// The frame's corners in the document: top left, top right, bottom
    /// right and bottom left as the canvas shows them.
    pub fn corners(&self) -> [[f64; 2]; 4] {
        let (half_width, half_height) = (self.size[0] / 2.0, self.size[1] / 2.0);
        [
            [-half_width, -half_height],
            [half_width, -half_height],
            [half_width, half_height],
            [-half_width, half_height],
        ]
        .map(|corner| self.in_document(corner))
    }

    /// The document point that the canvas shows `offset` across and down
    /// from the frame's centre, in document pixels.
    pub fn in_document(&self, offset: [f64; 2]) -> [f64; 2] {
        let across = turned(offset, -self.angle);
        [self.center[0] + across[0], self.center[1] + across[1]]
    }

    /// How far across and down from the frame's centre the canvas shows
    /// the document point `point`, in document pixels.
    pub fn offset_of(&self, point: [f64; 2]) -> [f64; 2] {
        turned(
            [point[0] - self.center[0], point[1] - self.center[1]],
            self.angle,
        )
    }

    /// The smallest upright rectangle of the document that holds the
    /// frame: left, top, right and bottom. An export renders it and turns
    /// the frame out of it.
    pub fn bounds(&self) -> [f64; 4] {
        let reach = reach(
            [self.size[0] / 2.0, self.size[1] / 2.0],
            sin_cos(self.angle),
        );
        [
            self.center[0] - reach[0],
            self.center[1] - reach[1],
            self.center[0] + reach[0],
            self.center[1] + reach[1],
        ]
    }

    /// Whether the frame holds the document point `point`: its left and
    /// top edges are part of it, and its right and bottom edges are not,
    /// as a rectangle of pixels counts them.
    pub fn holds(&self, point: [f64; 2]) -> bool {
        let [across, down] = self.offset_of(point);
        let (half_width, half_height) = (self.size[0] / 2.0, self.size[1] / 2.0);
        (-half_width..half_width).contains(&across) && (-half_height..half_height).contains(&down)
    }

    /// Whether every corner of the frame is inside `limit`.
    pub fn fits(&self, limit: [f64; 4]) -> bool {
        let bounds = self.bounds();
        bounds[0] >= limit[0] - SLACK
            && bounds[1] >= limit[1] - SLACK
            && bounds[2] <= limit[2] + SLACK
            && bounds[3] <= limit[3] + SLACK
    }

    /// What a press at the document point `point` takes hold of. A handle
    /// is taken within `reach` document pixels of its side or corner.
    pub fn grip_at(&self, point: [f64; 2], reach: f64) -> CropGrip {
        let [across, down] = self.offset_of(point);
        let (half_width, half_height) = (self.size[0] / 2.0, self.size[1] / 2.0);
        let near = |value: f64, edge: f64| (value - edge).abs() <= reach;
        let corner = CropHandle::ALL[..4].iter().copied().find(|handle| {
            let [x, y] = handle.direction();
            near(across, x * half_width) && near(down, y * half_height)
        });
        if let Some(corner) = corner {
            return CropGrip::Handle(corner);
        }
        let side = CropHandle::ALL[4..].iter().copied().find(|handle| {
            let [x, y] = handle.direction();
            if x != 0.0 {
                near(across, x * half_width) && down.abs() <= half_height
            } else {
                near(down, y * half_height) && across.abs() <= half_width
            }
        });
        if let Some(side) = side {
            return CropGrip::Handle(side);
        }
        if across.abs() < half_width && down.abs() < half_height {
            CropGrip::Inside
        } else {
            CropGrip::Outside
        }
    }

    fn upright(&self) -> Upright {
        Upright {
            center: turned(self.center, self.angle),
            half: [self.size[0] / 2.0, self.size[1] / 2.0],
        }
    }

    fn of_upright(shape: Upright, angle: f64) -> CropFrame {
        CropFrame {
            center: turned(shape.center, -angle),
            size: [shape.half[0] * 2.0, shape.half[1] * 2.0],
            angle,
        }
    }

    /// The frame after `handle` is dragged to the document point `to`.
    ///
    /// The side or corner opposite the handle stays where it is. With
    /// `ratio`, a width over a height, the frame keeps that ratio: a
    /// corner follows the pointer along whichever of width and height it
    /// pulls further, and a side resizes the frame about the middle of the
    /// opposite side. The frame stops growing where a corner of it reaches
    /// the limit. A drag that would make the frame smaller than
    /// [`MIN_CROP`] stops there.
    pub fn dragged(
        &self,
        handle: CropHandle,
        to: [f64; 2],
        ratio: Option<f64>,
        limit: [f64; 4],
    ) -> CropFrame {
        let ratio = ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.0);
        let mut to = to;
        if self.angle == 0.0 && ratio.is_none() {
            // An upright frame of any shape follows the pointer along each
            // axis until that axis reaches the picture's edge.
            to = [
                to[0].clamp(limit[0], limit[2]),
                to[1].clamp(limit[1], limit[3]),
            ];
        }
        let now = self.upright();
        let pointer = turned(to, self.angle);
        let [x, y] = handle.direction();
        // The point that stays: the opposite corner, or the middle of the
        // opposite side.
        let anchor = [
            now.center[0] - x * now.half[0],
            now.center[1] - y * now.half[1],
        ];
        let least = match ratio {
            Some(ratio) => [
                MIN_CROP.max(MIN_CROP * ratio),
                MIN_CROP.max(MIN_CROP / ratio),
            ],
            None => [MIN_CROP, MIN_CROP],
        };
        let pulled = [
            (x * (pointer[0] - anchor[0])).max(least[0]),
            (y * (pointer[1] - anchor[1])).max(least[1]),
        ];
        let (width, height) = match (ratio, x != 0.0, y != 0.0) {
            (Some(ratio), true, true) => {
                let width = pulled[0].max(pulled[1] * ratio);
                (width, width / ratio)
            }
            (Some(ratio), true, false) => (pulled[0], pulled[0] / ratio),
            (Some(ratio), false, _) => (pulled[1] * ratio, pulled[1]),
            (None, true, true) => (pulled[0], pulled[1]),
            (None, true, false) => (pulled[0], self.size[1]),
            (None, false, _) => (self.size[0], pulled[1]),
        };
        let wanted = Upright {
            center: [anchor[0] + x * width / 2.0, anchor[1] + y * height / 2.0],
            half: [width / 2.0, height / 2.0],
        };
        // What the frame is when the handle is pulled all the way back to
        // the point that stays. It is part of the frame as it is now, so it
        // is inside the limit.
        let free_side = ratio.is_none();
        let closed = Upright {
            center: anchor,
            half: [
                if x == 0.0 && free_side {
                    now.half[0]
                } else {
                    0.0
                },
                if y == 0.0 && free_side {
                    now.half[1]
                } else {
                    0.0
                },
            ],
        };
        let share = share_within(closed, wanted, self.angle, limit);
        let kept = closed.between(wanted, share);
        if kept.half[0] * 2.0 < least[0] - SLACK || kept.half[1] * 2.0 < least[1] - SLACK {
            return *self;
        }
        CropFrame::of_upright(kept, self.angle)
    }

    /// The frame moved by `by` document pixels, as far as the limit lets
    /// its centre go.
    pub fn moved(&self, by: [f64; 2], limit: [f64; 4]) -> CropFrame {
        let reach = reach(
            [self.size[0] / 2.0, self.size[1] / 2.0],
            sin_cos(self.angle),
        );
        let along = |center: f64, reach: f64, low: f64, high: f64| {
            if low + reach <= high - reach {
                center.clamp(low + reach, high - reach)
            } else {
                (low + high) / 2.0
            }
        };
        CropFrame {
            center: [
                along(self.center[0] + by[0], reach[0], limit[0], limit[2]),
                along(self.center[1] + by[1], reach[1], limit[1], limit[3]),
            ],
            ..*self
        }
    }

    /// The frame fitted to `ratio`, a width over a height, about its
    /// centre. It keeps its area where the limit has room, so swapping a
    /// ratio's width and height and swapping them back gives the frame
    /// back; where the limit has no room, it is made smaller.
    pub fn with_ratio(&self, ratio: f64, limit: [f64; 4]) -> CropFrame {
        if !(ratio.is_finite() && ratio > 0.0) {
            return *self;
        }
        let area = self.size[0] * self.size[1];
        let width = (area * ratio).sqrt();
        self.resized_about_center([width, width / ratio], limit)
    }

    /// The frame with the picture turned to `angle` degrees under it. The
    /// frame keeps its centre and its shape, and is made smaller where a
    /// corner would leave the limit. Call it on the frame as it was when
    /// the turn started, so that the frame grows back as the picture is
    /// turned back.
    pub fn turned_to(&self, angle: f64, limit: [f64; 4]) -> CropFrame {
        CropFrame {
            angle: whole_angle(angle),
            ..*self
        }
        .resized_about_center(self.size, limit)
    }

    /// The frame after the picture is turned a quarter turn under it,
    /// clockwise or the other way. The frame's width and height change
    /// places, so it covers the same part of the document.
    pub fn quarter_turned(&self, clockwise: bool) -> CropFrame {
        CropFrame {
            center: self.center,
            size: [self.size[1], self.size[0]],
            angle: whole_angle(self.angle + if clockwise { 90.0 } else { -90.0 }),
        }
    }

    /// The frame with `size` about the same centre, made smaller in the
    /// same shape where the limit does not hold it.
    fn resized_about_center(&self, size: [f64; 2], limit: [f64; 4]) -> CropFrame {
        let center = turned(self.center, self.angle);
        let closed = Upright {
            center,
            half: [0.0, 0.0],
        };
        let wanted = Upright {
            center,
            half: [size[0] / 2.0, size[1] / 2.0],
        };
        let share = share_within(closed, wanted, self.angle, limit);
        CropFrame {
            center: self.center,
            size: [size[0] * share, size[1] * share],
            angle: self.angle,
        }
    }

    /// The part of the document an export of this frame renders before it
    /// turns the frame out of it: the frame's bounds as whole pixels with
    /// [`TURN_MARGIN`] more on each side, inside a document of `size`. X,
    /// y, width and height. The extra pixels are what a sample on the
    /// frame's edge is interpolated from.
    pub fn rendered_region(&self, size: (u32, u32)) -> [u32; 4] {
        let bounds = self.bounds();
        let low = |value: f64| (value.floor() - TURN_MARGIN).max(0.0) as u32;
        let high =
            |value: f64, most: u32| ((value.ceil() + TURN_MARGIN).max(1.0) as u32).min(most.max(1));
        let (left, top) = (
            low(bounds[0]).min(size.0.saturating_sub(1)),
            low(bounds[1]).min(size.1.saturating_sub(1)),
        );
        let (right, bottom) = (
            high(bounds[2], size.0).max(left + 1),
            high(bounds[3], size.1).max(top + 1),
        );
        [left, top, right - left, bottom - top]
    }

    /// The frame's picture, turned out of `rendered`: the part of the
    /// document that starts at `origin`, as [`Self::rendered_region`]
    /// gives it. The result is the frame's width by its height.
    ///
    /// Seiza resamples it with Lanczos-3, on the CPU, and limits each
    /// sample to the range of the pixels it was interpolated from, so a
    /// bright star gets no dark ring. The canvas reads a turned picture
    /// with the GPU's bilinear filter, which is softer: the canvas is a
    /// preview of this. A frame turned by quarter turns reads each sample
    /// from one pixel, so the picture's pixels are kept as they are. Where
    /// the frame's edge is the document's, the edge's pixels stand in for
    /// the ones past it, and a sample whose position is outside `rendered`
    /// is the nearest pixel.
    pub fn turned_out(
        &self,
        rendered: &seiza_stacking::LinearImage,
        origin: [u32; 2],
    ) -> Result<seiza_stacking::LinearImage, seiza_stacking::Error> {
        self.turned_out_with(rendered, origin, seiza_stacking::Interpolation::Lanczos3)
    }

    /// [`Self::turned_out`] with the kernel Seiza reads each sample with.
    /// An export uses Lanczos-3; the tests compare it with bilinear.
    pub(super) fn turned_out_with(
        &self,
        rendered: &seiza_stacking::LinearImage,
        origin: [u32; 2],
        interpolation: seiza_stacking::Interpolation,
    ) -> Result<seiza_stacking::LinearImage, seiza_stacking::Error> {
        let width = (self.size[0].round() as usize).max(1);
        let height = (self.size[1].round() as usize).max(1);
        // In pixel numbers, where a whole number is a pixel's middle: the
        // frame's centre in the picture turned out, and in `rendered`.
        let middle = [(width as f64 - 1.0) / 2.0, (height as f64 - 1.0) / 2.0];
        let from = [
            self.center[0] - f64::from(origin[0]) - 0.5,
            self.center[1] - f64::from(origin[1]) - 0.5,
        ];
        let (sin, cos) = sin_cos(self.angle);
        let turned_from = turned(from, self.angle);
        let transform = seiza_stacking::AffineTransform {
            matrix: [[cos, -sin], [sin, cos]],
            translation_x: middle[0] - turned_from[0],
            translation_y: middle[1] - turned_from[1],
        };
        let mut image = seiza_stacking::resample_affine(
            rendered,
            width,
            height,
            transform,
            &seiza_stacking::AffineResampling {
                interpolation,
                fill: f32::NAN,
            },
        )?;
        let channels = image.channels.max(1);
        let most = [
            rendered.width.saturating_sub(1) as f64,
            rendered.height.saturating_sub(1) as f64,
        ];
        for (index, pixel) in image.data.chunks_exact_mut(channels).enumerate() {
            if pixel.iter().all(|value| value.is_finite()) {
                continue;
            }
            let offset = [
                (index % width) as f64 - middle[0],
                (index / width) as f64 - middle[1],
            ];
            let back = turned(offset, -self.angle);
            let x = (from[0] + back[0]).round().clamp(0.0, most[0]) as usize;
            let y = (from[1] + back[1]).round().clamp(0.0, most[1]) as usize;
            let at = (y * rendered.width + x) * channels;
            pixel.copy_from_slice(&rendered.data[at..at + channels]);
        }
        Ok(image)
    }

    /// The largest frame about the middle of `limit` with the picture
    /// turned to `angle`: of the shape `ratio`, a width over a height, or
    /// with `None` the one with the largest area of any shape.
    pub fn largest(limit: [f64; 4], angle: f64, ratio: Option<f64>) -> CropFrame {
        let angle = whole_angle(angle);
        let (width, height) = (limit[2] - limit[0], limit[3] - limit[1]);
        let (sin, cos) = sin_cos(angle);
        let (sin, cos) = (sin.abs(), cos.abs());
        let size = match ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.0) {
            Some(ratio) => {
                // The frame's corners reach `w cos + h sin` across the
                // document and `w sin + h cos` down it.
                let tall = (width / (ratio * cos + sin)).min(height / (ratio * sin + cos));
                [ratio * tall, tall]
            }
            None => largest_of_any_shape(width, height, sin, cos),
        };
        CropFrame {
            center: [(limit[0] + limit[2]) / 2.0, (limit[1] + limit[3]) / 2.0],
            size,
            angle,
        }
    }
}

/// How far across and down the document a frame with `half` its width and
/// height reaches from its centre, when the picture is turned by the angle
/// with this sine and cosine.
fn reach(half: [f64; 2], (sin, cos): (f64, f64)) -> [f64; 2] {
    let (sin, cos) = (sin.abs(), cos.abs());
    [half[0] * cos + half[1] * sin, half[0] * sin + half[1] * cos]
}

/// The share of the way from `closed` to `wanted`, from 0 to 1, at which a
/// frame is still inside `limit`. `closed` is inside it. A frame part of
/// the way between the two has its centre and its size that share of the
/// way, so each corner moves along a straight line and each of the
/// limit's four sides bounds the share on its own.
fn share_within(closed: Upright, wanted: Upright, angle: f64, limit: [f64; 4]) -> f64 {
    let turn = sin_cos(angle);
    // How far past each side of the limit a frame is: negative inside.
    let past = |shape: Upright| {
        let center = turned(shape.center, -angle);
        let reach = reach(shape.half, turn);
        [
            limit[0] - (center[0] - reach[0]),
            limit[1] - (center[1] - reach[1]),
            (center[0] + reach[0]) - limit[2],
            (center[1] + reach[1]) - limit[3],
        ]
    };
    let (from, to) = (past(closed), past(wanted));
    let mut share: f64 = 1.0;
    for (from, to) in from.into_iter().zip(to) {
        if to > 0.0 {
            // `closed` is inside, but for the arithmetic's error.
            let from = from.min(0.0);
            share = share.min(-from / (to - from));
        }
    }
    share.clamp(0.0, 1.0)
}

/// The width and height of the upright rectangle of the largest area that
/// fits inside a rectangle `width` by `height` turned by the angle with
/// this sine and cosine, both taken as positive, about the same centre.
///
/// When the picture is long for the angle, the largest rectangle touches
/// both long sides and is half the short side across the turn. Otherwise
/// each of its corners touches a side of the picture.
fn largest_of_any_shape(width: f64, height: f64, sin: f64, cos: f64) -> [f64; 2] {
    if width <= 0.0 || height <= 0.0 {
        return [0.0, 0.0];
    }
    let (long, short) = if width >= height {
        (width, height)
    } else {
        (height, width)
    };
    if short <= 2.0 * sin * cos * long || (sin - cos).abs() < 1e-10 {
        let half = short / 2.0;
        if width >= height {
            [half / sin, half / cos]
        } else {
            [half / cos, half / sin]
        }
    } else {
        let cos_twice = cos * cos - sin * sin;
        [
            (width * cos - height * sin) / cos_twice,
            (height * cos - width * sin) / cos_twice,
        ]
    }
}
