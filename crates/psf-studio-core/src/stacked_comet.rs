//! Where a comet lies in a stack made on it, and how fast it moves there:
//! the header cards PSF Guard and Seiza write on a comet stack. PSF Guard
//! reads them to join a comet stack with its stars, and PSF Studio reads
//! them to line a channel's comet up with the comet of the other channels.

use seiza_fits::HeaderValue;
use serde::{Deserialize, Serialize};

/// The headers that record where a comet lies in a stack made on it. Seiza's
/// `stack --comet` writes the same cards, so `seiza color comet` reads a
/// PSF Guard stack as it reads its own. Pixels count from 0.
pub const STACKED_COMET_CARDS: [&str; 6] = [
    "CMTNUCX", "CMTNUCY", "CMTPTHX1", "CMTPTHY1", "CMTPTHX2", "CMTPTHY2",
];

/// The headers PSF Guard adds for its color pictures: the comet's motion in
/// the stack's pixels an hour, and the moment the stack holds it, as a
/// Julian date in UTC. A stack without them still joins its own channel,
/// but cannot be moved to another channel's moment.
pub const STACKED_COMET_MOTION_CARDS: [&str; 3] = ["CMTRATEX", "CMTRATEY", "CMTJD"];

/// Where a comet stack holds its comet, and the line its nucleus drew among
/// the stars while the frames were taken, in the stack's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StackedComet {
    /// The nucleus in the comet stack, where the reference frame has it.
    pub nucleus: (f64, f64),
    /// The ends of the line the nucleus drew across a stack of the same
    /// frames made on the stars.
    pub path: [(f64, f64); 2],
    /// How far the comet moves in an hour, in the stack's pixels, and the
    /// moment the stack holds it (the reference frame's mid-exposure, as a
    /// Julian date in UTC). Absent from a stack Seiza made on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub motion: Option<CometMotion>,
}

/// A comet's motion across a stack, and the moment the stack holds it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CometMotion {
    pub pixels_per_hour: (f64, f64),
    pub julian_date: f64,
}

impl CometMotion {
    /// How far the comet moves between the stack's moment and
    /// `julian_date`, in the stack's pixels.
    pub fn shift_to(&self, julian_date: f64) -> (f64, f64) {
        let hours = (julian_date - self.julian_date) * 24.0;
        (
            self.pixels_per_hour.0 * hours,
            self.pixels_per_hour.1 * hours,
        )
    }
}

/// Where a comet picture's comet lies on the picture's grid, and how far
/// around it a star layer is kept off: what Seiza's
/// [`seiza_compose::compose_comet`] reads as a [`seiza_compose::CometLayers`].
///
/// Each channel's stack made on the stars smeared the comet along its own
/// path, at its own hour, so the picture's star layer holds pieces of the
/// comet along every path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CometMarks {
    /// The nucleus, where the picture shows it.
    pub nucleus: (f64, f64),
    /// The line each channel's nucleus drew across its stack made on the
    /// stars.
    pub paths: Vec<Vec<(f64, f64)>>,
    /// Within this distance of the nucleus a star removal takes parts of
    /// the coma for stars.
    pub head_radius: f64,
    /// Within this distance of a path the star layer holds pieces of the
    /// smeared comet. Each eases out over half as far again.
    pub path_radius: f64,
}

impl CometMarks {
    /// The marks of a `width` by `height` picture, with Seiza's radii for
    /// it.
    pub fn new(
        nucleus: (f64, f64),
        paths: Vec<Vec<(f64, f64)>>,
        width: usize,
        height: usize,
    ) -> Self {
        let layers = seiza_compose::CometLayers::new(nucleus, Vec::new(), width, height);
        Self {
            nucleus,
            paths,
            head_radius: layers.head_radius,
            path_radius: layers.path_radius,
        }
    }
}

impl StackedComet {
    /// The comet of a stack whose reference has the nucleus at `nucleus` and
    /// whose frames were moved by `shifts` ([`seiza_stacking::CometFrame::shift`]). A frame
    /// moved by a shift had its nucleus that far back from the reference's.
    pub fn of(nucleus: (f64, f64), shifts: impl IntoIterator<Item = (f64, f64)>) -> Self {
        let mut points = vec![nucleus];
        points.extend(
            shifts
                .into_iter()
                .map(|shift| (nucleus.0 - shift.0, nucleus.1 - shift.1)),
        );
        Self {
            nucleus,
            path: farthest_pair(&points),
            motion: None,
        }
    }

    /// The same comet with its motion recorded.
    pub fn moving(self, motion: CometMotion) -> Self {
        Self {
            motion: Some(motion),
            ..self
        }
    }

    /// The same comet on a grid `scale` times as fine, such as a stack
    /// binned for a preview (a scale under 1) or drizzled (over 1).
    pub fn scaled(self, scale: f64) -> Self {
        let scaled = |(x, y): (f64, f64)| ((x + 0.5) * scale - 0.5, (y + 0.5) * scale - 0.5);
        Self {
            nucleus: scaled(self.nucleus),
            path: self.path.map(scaled),
            motion: self.motion.map(|motion| CometMotion {
                pixels_per_hour: (
                    motion.pixels_per_hour.0 * scale,
                    motion.pixels_per_hour.1 * scale,
                ),
                ..motion
            }),
        }
    }

    /// The same comet after `map` moves every point, such as the reprojection
    /// that turns a stack north up.
    pub fn mapped(self, map: impl Fn((f64, f64)) -> (f64, f64)) -> Self {
        let nucleus = map(self.nucleus);
        Self {
            nucleus,
            path: self.path.map(&map),
            // The motion is the move of a point an hour along from the
            // nucleus; the map is smooth enough that one hour stands for the
            // session.
            motion: self.motion.map(|motion| {
                let along = map((
                    self.nucleus.0 + motion.pixels_per_hour.0,
                    self.nucleus.1 + motion.pixels_per_hour.1,
                ));
                CometMotion {
                    pixels_per_hour: (along.0 - nucleus.0, along.1 - nucleus.1),
                    ..motion
                }
            }),
        }
    }

    /// The header cards that record it, in [`STACKED_COMET_CARDS`] order.
    pub fn cards(&self) -> Vec<(String, HeaderValue)> {
        let values = [
            self.nucleus.0,
            self.nucleus.1,
            self.path[0].0,
            self.path[0].1,
            self.path[1].0,
            self.path[1].1,
        ];
        let motion = self.motion.map(|motion| {
            [
                motion.pixels_per_hour.0,
                motion.pixels_per_hour.1,
                motion.julian_date,
            ]
        });
        STACKED_COMET_CARDS
            .iter()
            .zip(values)
            .chain(
                motion
                    .iter()
                    .flat_map(|values| STACKED_COMET_MOTION_CARDS.iter().zip(*values)),
            )
            .map(|(key, value)| ((*key).to_string(), HeaderValue::Float(value)))
            .collect()
    }

    /// The comet recorded in `headers`, when they carry every card.
    pub fn from_cards(headers: &[(String, HeaderValue)]) -> Option<Self> {
        let value = |key: &str| {
            headers
                .iter()
                .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
                .and_then(|(_, value)| value.as_f64())
                .filter(|value| value.is_finite())
        };
        let [nx, ny, x1, y1, x2, y2] = STACKED_COMET_CARDS.map(value);
        let [rate_x, rate_y, julian_date] = STACKED_COMET_MOTION_CARDS.map(value);
        Some(Self {
            nucleus: (nx?, ny?),
            path: [(x1?, y1?), (x2?, y2?)],
            motion: rate_x
                .zip(rate_y)
                .zip(julian_date)
                .map(|((x, y), julian_date)| CometMotion {
                    pixels_per_hour: (x, y),
                    julian_date,
                }),
        })
    }
}

/// The two points of `points` farthest apart: the ends of a line the points
/// lie along. One point gives itself twice.
fn farthest_pair(points: &[(f64, f64)]) -> [(f64, f64); 2] {
    let mut best = [points[0], points[0]];
    let mut best_distance = 0.0;
    for (index, a) in points.iter().enumerate() {
        for b in &points[index + 1..] {
            let distance = (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2);
            if distance > best_distance {
                best_distance = distance;
                best = [*a, *b];
            }
        }
    }
    best
}
