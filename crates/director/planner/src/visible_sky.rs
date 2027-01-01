//! The sky a rig can shoot for long enough: over a set of nights, on how
//! many of them each part of the sky stays in view, in the dark, for at
//! least a minimum time without a break, and the lines around the sky in
//! view on every night and on any. Framing draws them over its stage. The nights
//! are tonight and the 30 after ([`Span::Now`]), or every night of a year
//! ([`Span::Year`]): one night a week measured, and the nights between
//! worked out from the measured ones ([`fill`]).
//!
//! In view is what Visibility and Nights count: the Sun below −12°, and the
//! place inside the rig's altitude limits and above its horizon. The
//! horizon is the one resolved for the rig, its own or its site's, whether
//! or not a plan turns Custom horizon on: the line is about what the rig
//! can see, not about one project's Target Scheduler settings.
//!
//! Each night is measured on a grid of the whole sky: at every node,
//! whether some unbroken run of dark samples in view is long enough. A
//! night's grid depends only on the site, the horizon, the limits, the
//! night and the minimum time, so it is kept ([`Grids`]) and another range
//! over the same nights reads it again. The lines are then placed between
//! nodes by measuring there, to a small fraction of a cell.
//!
//! A request is answered in place, with no row in the job line. Its work
//! is bounded: at most [`MOST_NIGHTS`] or [`YEAR_NIGHTS`] nights of one
//! grid each. Measured with nothing kept, on one worker (a server with
//! two cores), the month takes about 0.9 s and the year about 1.9 s, most
//! of it the nights' skies; on eight workers 0.2 s and 0.4 s. Kept, each
//! takes under 0.1 s. A year is twice a month because it measures 53
//! nights, not 31; filling in the nights between adds a few hundredths
//! of a second. Nothing in it grows with the catalog or the plans.
//!
//! It still follows the rules for heavy work, and takes the priority of
//! who began it ([`Asked::priority`]). Framing draws the picture as soon
//! as a plan opens, with no click: that request, and every count for a
//! place, is `Viewed`. It first waits for a person's work to end, takes
//! no interactive guard, so nothing waits for it, and leases its workers
//! from the background share. A picture a person asks for in the group,
//! by another minimum time or by Year or Season, says so and is
//! `Interactive`: it leases from the interactive budget, sharing the cores
//! with a stack someone started, and holds the interactive guard, so
//! background work steps aside. A client can ask for no more than that,
//! which is what any click gets. Requests for one span measure one at a
//! time ([`Kept::turn`]): a second request for the same nights waits and
//! then finds the grids kept, and the requests left behind by someone
//! still typing cannot pile up on the cores. The month and the year each
//! have their own turn, so a year being measured does not hold up a look
//! at the month; each still runs on its own lease, so the two together
//! take no more workers than the budget gives. A request whose caller has
//! gone measures nothing more.

use super::feasibility::{combined_limits, FeasibilityError, DARK_BELOW_DEGREES, STEP_MS};
use super::least_recent::LeastRecent;
use super::night_sky::Skies;
use super::*;
use crate::Host;
use psf_guard_director_core::{
    night::{place_over, DarkRuns, NightDate, NightError, NightSky},
    visibility::{AltitudeLimits, Horizon, IcrsPosition, Site},
};
use psf_guard_director_meta::{
    profile::RigProfile,
    site_profile::{Origin, RigSite},
};
use psf_stacking::concurrency::{plan_workers, ComputePool, Priority, Stop};
use rayon::prelude::*;
use std::time::{SystemTime, UNIX_EPOCH};

pub mod contour;
pub mod fill;

/// The grid's spacing in degrees: 180 columns of right ascension from 0h,
/// 91 rows of declination from pole to pole.
const GRID_DEGREES: f64 = 2.0;
const COLS: usize = 180;
const ROWS: usize = 91;
/// How many times a crossing between two nodes is halved: to a sixteenth of
/// a cell, an eighth of a degree.
const HALVINGS: u32 = 4;
/// The longest minimum time: a day, as Scheduling limits allow.
const MAX_MINIMUM_MINUTES: u32 = 24 * 60;
/// The most night grids kept, about 16 kB each: a month of nights for
/// eight rigs or minimum times. The year's sampled nights are kept apart
/// ([`Kept::year`]), four rigs' or minimum times' worth, so a look at the
/// year never lets go of the month's.
const MAX_KEPT: usize = 256;
/// The most nights in a row one request covers: tonight and the 30 after.
/// The visible sky's own limit, whatever night plans allow.
pub const MOST_NIGHTS: u32 = 31;
/// A year is measured one night a week: 53 nights from the first to the
/// same night a year on, less a day, each measured as exactly as a night
/// of the month. The six nights between each two are worked out from
/// them ([`fill`]), so a year counts 365 nights. A week is the most the
/// fill-in spans: in it the sky in view turns seven degrees and the dark
/// hours change by about half an hour.
pub const YEAR_EVERY_NIGHTS: u32 = 7;
pub const YEAR_NIGHTS: u32 = 53;
/// A year's picture leaves clear the sky in view on at least this many
/// nights of the year, in total and not in a row: a week's worth. Sky in
/// view every night of a year is only the sky round the pole; sky in view
/// for a week of it is the sky a rig can shoot at all.
pub const YEAR_CLEAR_NIGHTS: u32 = 7;
const _: () = assert!(YEAR_EVERY_NIGHTS as usize == fill::EVERY);

/// Which nights a request covers.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[derive(ts_rs::TS)]
pub enum Span {
    /// Nights in a row from the first: [`MOST_NIGHTS`] unless `nights`
    /// asks for fewer.
    Now,
    /// Every night of a year: [`YEAR_NIGHTS`] nights measured, one every
    /// [`YEAR_EVERY_NIGHTS`], and the nights between worked out from them.
    Year,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorVisibleSkyRequest")]
pub struct Request {
    rig: Uuid,
    /// The shortest unbroken time in view that counts; without it, the
    /// rig's Target Scheduler minimum time.
    #[serde(default)]
    #[ts(optional = nullable)]
    minimum_minutes: Option<u32>,
    /// The first night, the evening's date at the rig's site, as
    /// `YYYY-MM-DD`; without it, the night under way there now. Read as
    /// text so a date that is not a night is refused with a sentence.
    #[serde(default)]
    #[ts(optional = nullable)]
    first_night: Option<String>,
    /// How many nights in a row from the first. Without it: 1, or
    /// [`MOST_NIGHTS`] when `span` is `now`. Not taken with `span: year`.
    #[serde(default)]
    #[ts(optional = nullable)]
    nights: Option<u32>,
    /// `now` for the coming month, `year` for the coming year sampled
    /// weekly. Without it, `nights` in a row.
    #[serde(default)]
    #[ts(optional = nullable)]
    span: Option<Span>,
    /// With `span: year`: send each measured night's grid too, for a
    /// client that shows the year a month at a time.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    measured: bool,
    /// Who began the request. Without it, a page did.
    #[serde(default)]
    #[ts(as = "Option<AskedBy>", optional)]
    priority: AskedBy,
}

/// Who began a request: a page drawing what it shows, or a person asking
/// for it. These are the two priorities a request may run at; a client
/// that claims a person asked gets what a person's click gets and no more.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[derive(ts_rs::TS)]
pub enum AskedBy {
    /// Automatic work a page shows: [`Priority::Viewed`].
    #[default]
    Viewed,
    /// A person asked: [`Priority::Interactive`].
    Interactive,
}

impl AskedBy {
    fn priority(self) -> Priority {
        match self {
            Self::Viewed => Priority::Viewed,
            Self::Interactive => Priority::Interactive,
        }
    }
}

/// One night of the range, as Nights dates and times it.
#[derive(Serialize, ts_rs::TS)]
struct NightSpan {
    date: NightDate,
    /// The first dark sample and the end of the last; `None` when the Sun
    /// never gets low enough.
    dusk_ms: Option<u64>,
    dawn_ms: Option<u64>,
}

/// The limits the sky was judged with.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "VisibleSkyLimits")]
struct Limits {
    minimum_altitude_degrees: f64,
    maximum_altitude_degrees: f64,
    /// Degrees added to the custom horizon.
    horizon_offset_degrees: f64,
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
#[derive(ts_rs::TS)]
enum HorizonKind {
    /// A horizon curve, with the altitude limits.
    Custom,
    /// No curve: the minimum altitude all round.
    Flat,
}

/// The sky that meets the minimum time, and the lines around it.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorVisibleSkyRegion")]
struct Region {
    /// Closed lines of `[ra_degrees, dec_degrees]`, ICRS. The sky that
    /// meets the minimum time is on the left of each as its points run,
    /// seen with north up and right ascension rising to the right.
    lines: Vec<Vec<[f64; 2]>>,
    /// The share of the whole sky inside the lines, 0 to 1.
    sky_fraction: f64,
    /// The southernmost and northernmost declination inside the lines, in
    /// degrees; `None` when no sky is.
    declinations: Option<[f64; 2]>,
}

/// The sky in view on at least some number of the nights counted, however
/// they fall in the year.
#[derive(Serialize, ts_rs::TS)]
struct AtLeast {
    /// How many nights: [`YEAR_CLEAR_NIGHTS`].
    nights: u32,
    #[serde(flatten)]
    region: Region,
}

/// A year's measured nights, and what it takes to work out the nights
/// between them as [`fill`] does.
#[derive(Serialize, ts_rs::TS)]
struct Measured {
    /// For each of `nights` in turn, whether each node of the grid meets
    /// the minimum time: a bit a node, row by row from the south pole, the
    /// lowest bit of each byte first, each night padded to whole bytes;
    /// in base64.
    in_view: String,
    bytes_a_night: usize,
    /// How far the sky in view is taken to turn from one night to the
    /// next, in degrees of right ascension. A night between two measured
    /// nights counts a node only when the measured night before has it in
    /// view this far back for each night since, and the one after this far
    /// on for each night to come; a turn that falls between two columns
    /// asks both.
    turn_degrees_a_night: f64,
}

/// The grid the nights were counted on: nodes every `degrees`, `columns`
/// of right ascension from 0h and `rows` of declination from the south
/// pole to the north.
#[derive(Serialize, ts_rs::TS)]
struct GridShape {
    degrees: f64,
    columns: usize,
    rows: usize,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorVisibleSky")]
pub struct View {
    rig: NamedIdentity,
    /// The planning site the rig is set to, if any.
    planning_site: Option<NamedIdentity>,
    site: Site,
    location_from: Origin,
    horizon: HorizonKind,
    horizon_from: Origin,
    limits: Limits,
    /// The minimum time used, and the rig's own.
    minimum_minutes: u32,
    rig_minimum_minutes: u32,
    step_minutes: u32,
    dark_below_degrees: f64,
    nights: Vec<NightSpan>,
    /// How the nights were chosen, and how many nights lie from each to
    /// the next: 1 for nights in a row, [`YEAR_EVERY_NIGHTS`] for a year.
    span: Span,
    every_nights: u32,
    grid: GridShape,
    /// How many nights are counted. For nights in a row, `nights` itself.
    /// For a year, every night from the first of `nights` to the last:
    /// `nights` are the ones measured, one a week, and the six between
    /// each two are worked out from them ([`fill`]).
    nights_counted: u32,
    /// For each node of the grid, on how many of the nights counted it
    /// meets the minimum time: two bytes a node, low byte first, row by
    /// row from the south pole, in base64.
    counts: String,
    /// For a year asked for with `measured`: each measured night's grid,
    /// for a client to add up the nights of one time of year itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    measured: Option<Measured>,
    /// Sky that meets the minimum time on every night. Not for a year,
    /// whose picture leaves clear the sky in [`View::at_least`] instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    every_night: Option<Region>,
    /// For a year: sky that meets it on at least [`YEAR_CLEAR_NIGHTS`]
    /// nights of the year. This is the sky a year's picture leaves clear.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    at_least: Option<AtLeast>,
    /// Sky that meets it on at least one night; `None` for a single night,
    /// when it is the same sky.
    any_night: Option<Region>,
}

/// What a night's grid is computed from, to the bit.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    site: [u64; 3],
    /// The horizon's points, azimuth then altitude; `None` without a curve.
    horizon: Option<Arc<Vec<u64>>>,
    limits: [u64; 5],
    noon_ms: u64,
    step_ms: u64,
    dark_below: u64,
    /// The run that counts, in samples.
    needed: u32,
    /// The grid's shape: its spacing, columns and rows.
    grid: (u64, usize, usize),
}

/// Whether each node has a long enough run on one night, row by row from
/// the south pole.
type Grid = Arc<Vec<bool>>;

/// What the visible sky keeps across requests: the month's night grids,
/// the year's grids and night skies, and the turns requests take.
#[derive(Default)]
pub struct Kept {
    /// Grids of nights counted in a row. Their skies are the service's,
    /// which Nights shares.
    month: Grids,
    /// Grids and skies of the nights a year is sampled on.
    year: YearKept,
    /// Held while a request for the month measures, and for the year.
    month_turn: Mutex<()>,
    year_turn: Mutex<()>,
    /// How many requests took the interactive guard.
    #[cfg(any(test, feature = "test-support"))]
    guards: std::sync::atomic::AtomicUsize,
}

/// The year's nights, kept apart so that 53 of them for a rig never push
/// out the month's grids or the skies Nights reads.
#[derive(Default)]
struct YearKept {
    skies: Skies,
    grids: Grids,
}

impl Kept {
    /// The turn a request for `span` waits for.
    fn turn(&self, span: Span) -> &Mutex<()> {
        match span {
            Span::Now => &self.month_turn,
            Span::Year => &self.year_turn,
        }
    }

    /// How many requests took the interactive guard.
    #[cfg(any(test, feature = "test-support"))]
    pub fn guards(&self) -> usize {
        self.guards.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many grids were computed for the month, and for the year.
    #[cfg(any(test, feature = "test-support"))]
    pub fn computed(&self) -> (usize, usize) {
        (self.month.computed(), self.year.grids.computed())
    }
}

/// Night grids kept across requests. A grid is computed from its key
/// alone, so a kept grid never goes stale; the least recently read go
/// first.
#[derive(Default)]
struct Grids {
    kept: Mutex<LeastRecent<Key, Grid>>,
    /// How many grids were computed.
    #[cfg(any(test, feature = "test-support"))]
    computed: std::sync::atomic::AtomicUsize,
}

impl Grids {
    fn get(&self, key: &Key) -> Option<Grid> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner()).get(key)
    }

    fn keep(&self, key: Key, grid: Grid) {
        self.kept
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keep(key, grid, MAX_KEPT);
        #[cfg(any(test, feature = "test-support"))]
        self.computed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    #[cfg(any(test, feature = "test-support"))]
    fn computed(&self) -> usize {
        self.computed.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Why the sky was not measured.
#[derive(Debug, PartialEq)]
enum Failure {
    /// The astronomy refused a night or a place.
    Night(NightError),
    /// The request's caller has gone.
    Stopped,
    /// The nights asked for cannot be counted, and why.
    Refused(String),
}

impl From<NightError> for Failure {
    fn from(error: NightError) -> Self {
        Self::Night(error)
    }
}

/// What the sky is judged with, read from the store.
pub struct Inputs {
    rig: NamedIdentity,
    placed: RigSite,
    site: Site,
    limits: AltitudeLimits,
    rig_minimum_minutes: u32,
}

fn node(col: usize, row: usize) -> IcrsPosition {
    place(col as f64, row as f64)
}

/// A place in grid units as a sky position.
fn place(across: f64, up: f64) -> IcrsPosition {
    let ra = (across * GRID_DEGREES).rem_euclid(360.0);
    IcrsPosition {
        // The remainder of a value a hair under zero rounds to 360.
        ra_degrees: if ra >= 360.0 { 0.0 } else { ra },
        dec_degrees: (-90.0 + up * GRID_DEGREES).clamp(-90.0, 90.0),
    }
}

/// One row of the grids of the nights `wanted`, among `runs`: for each of
/// those nights, whether each node has a run of `needed` samples. A node
/// is placed once for all the nights. Each pole is one place, measured
/// once.
fn grid_rows(
    runs: &[DarkRuns<'_>],
    wanted: &[usize],
    row: usize,
    needed: u32,
) -> Result<Vec<Vec<bool>>, NightError> {
    let cols = if row == 0 || row == ROWS - 1 { 1 } else { COLS };
    let mut rows: Vec<Vec<bool>> = wanted.iter().map(|_| Vec::with_capacity(COLS)).collect();
    for col in 0..cols {
        let at = node(col, row);
        let placed = place_over(runs, at)?;
        for (row, night) in rows.iter_mut().zip(wanted) {
            row.push(runs[*night].reaches_placed(at, needed, &placed, *night)?);
        }
    }
    if cols == 1 {
        for row in &mut rows {
            *row = vec![row[0]; COLS];
        }
    }
    Ok(rows)
}

/// The lines around the nodes `seen` marks, placed by `in_view`, and the
/// share of the sky inside them. A place `in_view` cannot judge fails the
/// region, as it fails a grid row: it is never taken for out of view.
fn region(
    seen: &[bool],
    in_view: &(dyn Fn(IcrsPosition) -> Result<bool, Failure> + Sync),
) -> Result<Region, Failure> {
    let crossing = |from: contour::Node, to: contour::Node| -> Result<f64, Failure> {
        // `from` is in view and `to` is not: halve towards the change.
        let (mut near, mut far) = (0.0_f64, 1.0_f64);
        for _ in 0..HALVINGS {
            let middle = (near + far) / 2.0;
            let across = from.0 as f64 + (to.0 as f64 - from.0 as f64) * middle;
            let up = from.1 as f64 + (to.1 as f64 - from.1 as f64) * middle;
            if in_view(place(across, up))? {
                near = middle;
            } else {
                far = middle;
            }
        }
        Ok((near + far) / 2.0)
    };
    let lines = contour::contour(seen, COLS, ROWS, &crossing)?
        .into_iter()
        .map(|line| {
            line.into_iter()
                .map(|(across, up)| {
                    let at = place(across, up);
                    [
                        (at.ra_degrees * 100.0).round() / 100.0 % 360.0,
                        (at.dec_degrees * 100.0).round() / 100.0,
                    ]
                })
                .collect()
        })
        .collect();
    // Each row's nodes stand for a band of sky as wide as the cosine of
    // its declination.
    let (mut inside, mut whole) = (0.0, 0.0);
    for row in 0..ROWS {
        let weight = (-90.0 + row as f64 * GRID_DEGREES).to_radians().cos();
        let count = seen[row * COLS..(row + 1) * COLS]
            .iter()
            .filter(|seen| **seen)
            .count();
        inside += weight * count as f64;
        whole += weight * COLS as f64;
    }
    let declinations = seen.iter().any(|seen| *seen).then(|| {
        let lines: &Vec<Vec<[f64; 2]>> = &lines;
        let edge = |pole_seen: bool, pole: f64, furthest: fn(f64, f64) -> f64| {
            if pole_seen {
                return pole;
            }
            // Short of the pole there is a line between, and its extreme
            // is the limit.
            lines
                .iter()
                .flatten()
                .map(|point| point[1])
                .fold(-pole, furthest)
        };
        [
            edge(seen[0], -90.0, f64::min),
            edge(seen[COLS * (ROWS - 1)], 90.0, f64::max),
        ]
    });
    Ok(Region {
        lines,
        sky_fraction: (inside / whole * 10_000.0).round() / 10_000.0,
        declinations,
    })
}

/// How many nights `measured` nights stand for: themselves, or for a
/// year every night from the first to the last.
fn nights_counted(span: Span, measured: usize) -> u32 {
    match span {
        Span::Now => measured as u32,
        Span::Year => fill::nights_counted(measured) as u32,
    }
}

/// A window of a year's nights added up from its measured grids, for
/// tests to hold an answer's grids against.
#[cfg(any(test, feature = "test-support"))]
pub fn year_window(grids: &[&[bool]], first: usize, nights: usize) -> Vec<u16> {
    fill::window_counts(grids, COLS, first, nights)
}

/// A place `steps` grid steps of right ascension on from another, at the
/// same declination: where a night a few nights off has the same sky.
fn turned(at: IcrsPosition, steps: i32) -> IcrsPosition {
    let ra = (at.ra_degrees + f64::from(steps) * GRID_DEGREES).rem_euclid(360.0);
    IcrsPosition {
        ra_degrees: if ra >= 360.0 { 0.0 } else { ra },
        dec_degrees: at.dec_degrees,
    }
}

/// What a night's grid settles about a place: whether it has its run,
/// when the four nodes around it agree. Between nodes that differ the
/// place has to be measured.
fn settled(grid: &[bool], at: IcrsPosition) -> Option<bool> {
    let across = at.ra_degrees.rem_euclid(360.0) / GRID_DEGREES;
    let up = ((at.dec_degrees + 90.0) / GRID_DEGREES).clamp(0.0, (ROWS - 1) as f64);
    let col = (across.floor() as usize) % COLS;
    let row = (up.floor() as usize).min(ROWS - 2);
    let node = |col: usize, row: usize| grid[row * COLS + col % COLS];
    let first = node(col, row);
    (first == node(col + 1, row) && first == node(col, row + 1) && first == node(col + 1, row + 1))
        .then_some(first)
}

/// On how many nights of a year a place has its run: measured on each
/// measured night, where it stands and turned, and filled in between as
/// [`fill`] fills a node.
fn year_count(runs: &[DarkRuns<'_>], at: IcrsPosition, needed: u32) -> Result<u32, NightError> {
    fill::count(runs.len(), |night, steps| {
        runs[night].reaches(turned(at, steps), needed)
    })
}

/// Whether a place has its run on at least `wanted` nights of a year, as
/// [`year_count`] would count it. To place a line between nodes: where a
/// measured night's grid settles a turned place it is not measured again,
/// which is the trust the line itself puts in the grid.
fn year_at_least(
    runs: &[DarkRuns<'_>],
    grids: &[Grid],
    at: IcrsPosition,
    needed: u32,
    wanted: u32,
) -> Result<bool, NightError> {
    fill::at_least(runs.len(), wanted, |night, steps| {
        let there = turned(at, steps);
        match settled(&grids[night], there) {
            Some(seen) => Ok(seen),
            None => runs[night].reaches(there, needed),
        }
    })
}

/// Whether a place has its run on every night of a year, or on any:
/// [`year_at_least`] all of them, or one.
fn year_all_or_any(
    runs: &[DarkRuns<'_>],
    grids: &[Grid],
    at: IcrsPosition,
    needed: u32,
    every: bool,
) -> Result<bool, NightError> {
    let wanted = if every {
        fill::nights_counted(runs.len()) as u32
    } else {
        1
    };
    year_at_least(runs, grids, at, needed, wanted)
}

fn key(inputs: &Inputs, horizon: &Option<Arc<Vec<u64>>>, noon_ms: u64, needed: u32) -> Key {
    let limits = inputs.limits;
    Key {
        site: [
            inputs.site.latitude_degrees.to_bits(),
            inputs.site.longitude_degrees.to_bits(),
            inputs.site.elevation_meters.to_bits(),
        ],
        horizon: horizon.clone(),
        limits: [
            limits.rig_minimum_degrees.to_bits(),
            limits.project_minimum_degrees.to_bits(),
            limits.horizon_offset_degrees.to_bits(),
            limits.rig_maximum_degrees.to_bits(),
            limits.project_maximum_degrees.to_bits(),
        ],
        noon_ms,
        step_ms: STEP_MS,
        dark_below: DARK_BELOW_DEGREES.to_bits(),
        needed,
        grid: (GRID_DEGREES.to_bits(), COLS, ROWS),
    }
}

/// Which nights to count.
pub enum Nights {
    /// These, as asked for by date.
    Dates(Vec<NightDate>),
    /// `nights` of them, one of every `every`, from the night that is
    /// coming at the rig's site at `now_ms`: see [`coming_night`].
    Coming {
        nights: u32,
        every: u32,
        now_ms: u64,
    },
}

/// What to answer with.
pub enum Wanted {
    /// The whole sky: counts and lines, and for a year, when `measured`,
    /// each measured night's grid.
    Picture { measured: bool },
    /// How many of the nights each of these places is in view.
    Places(Vec<IcrsPosition>),
}

pub enum Answer {
    Picture(Box<View>),
    Places(PlacesView),
}

/// On how many of the nights counted some places are in view.
#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorVisiblePlaces")]
pub struct PlacesView {
    /// The first night counted, and how many were.
    first_night: NightDate,
    nights_counted: u32,
    /// For a year: how many nights a place needs to be inside the
    /// picture's solid line.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    at_least_nights: Option<u32>,
    places: Vec<PlaceNights>,
}

#[derive(Serialize, ts_rs::TS)]
struct PlaceNights {
    ra_degrees: f64,
    dec_degrees: f64,
    /// Measured for this very place, as a night's grid measures a node.
    nights_in_view: u32,
    /// For a year: whether that is at least the picture's
    /// [`YEAR_CLEAR_NIGHTS`], so the place is inside the picture's solid
    /// line.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    at_least: Option<bool>,
}

/// The night planning starts from when no date is asked for: the night
/// under way at the site, or the next one once its dark has ended, so that
/// a person looking in the morning is shown the nights to come. `first` is
/// the night [`NightDate::at`] gives for `now_ms` and `sky` its sky. A
/// night that never gets dark counts as ended at six in the morning,
/// local mean time. `None` past the last night there is.
pub fn coming_night(first: NightDate, sky: &NightSky, now_ms: u64) -> Option<NightDate> {
    let ended = match sky.darkness(DARK_BELOW_DEGREES) {
        Some((_, dawn)) => now_ms >= dawn,
        None => now_ms >= sky.noon_ms() + 18 * 3_600_000,
    };
    if ended {
        first.next()
    } else {
        Some(first)
    }
}

/// `nights` nights, one of every `every`, from `first`: fewer when they
/// would run past the last night there is.
fn nights_from(first: NightDate, nights: u32, every: u32) -> Vec<NightDate> {
    let later = |date: &NightDate| (0..every).try_fold(*date, |date, _| date.next());
    std::iter::successors(Some(first), later)
        .take(nights as usize)
        .collect()
}

/// The skies of the nights opening at `noons`: kept in `first`, else kept
/// in `other`, else computed and kept in `first`. The month and the year
/// each read what the other holds, and neither adds to the other's.
fn skies_for(
    first: &Skies,
    other: &Skies,
    site: Site,
    noons: &[u64],
) -> Result<Vec<Arc<NightSky>>, NightError> {
    let mut found = first.kept(site, noons, STEP_MS);
    for (sky, held) in found.iter_mut().zip(other.kept(site, noons, STEP_MS)) {
        if sky.is_none() {
            *sky = held;
        }
    }
    let missing: Vec<usize> = (0..noons.len())
        .filter(|night| found[*night].is_none())
        .collect();
    let wanted: Vec<u64> = missing.iter().map(|night| noons[*night]).collect();
    for (night, sky) in missing
        .into_iter()
        .zip(first.nights(site, &wanted, STEP_MS, false))
    {
        found[night] = Some(sky?);
    }
    Ok(found.into_iter().flatten().collect())
}

/// How long a request a page made on its own sleeps between looks at
/// whether a person's work has ended.
const VIEWED_NAP: std::time::Duration = std::time::Duration::from_millis(100);

/// What a visible sky request asks: for the rig's `inputs`, over which
/// nights, how many minutes a target must be up to count, over which part
/// of the night, and what to draw.
pub struct SkyQuestion {
    pub inputs: Inputs,
    pub nights: Nights,
    pub minimum_minutes: u32,
    pub span: Span,
    pub wanted: Wanted,
}

/// The answer to `question`, measured in this request's turn in a pool of
/// leased workers. `stop` is asked once the caller has gone. `priority` is
/// `Viewed` for a request a page made on its own, which waits for a
/// person's work and takes no guard, and `Interactive` for one a person
/// asked for.
pub fn compute<S: Host>(
    state: &S,
    service: &Service,
    question: SkyQuestion,
    priority: Priority,
    stop: &Stop,
) -> Result<Answer, FeasibilityError> {
    let SkyQuestion {
        inputs,
        nights,
        minimum_minutes,
        span,
        wanted,
    } = question;
    let failed = |failure: Failure| match failure {
        Failure::Night(error) => {
            tracing::warn!(?error, "visible sky could not be computed");
            FeasibilityError::Api(Error::Internal)
        }
        Failure::Stopped => {
            tracing::debug!("visible sky left: its request has gone");
            FeasibilityError::Api(Error::Internal)
        }
        Failure::Refused(why) => FeasibilityError::Rejected(why),
    };
    // Automatic work waits for a person's work before it takes its turn,
    // so that it never holds the turn against a person's own request for
    // the sky while it waits.
    if priority != Priority::Interactive {
        let running = state.wait_for_interactive_work_unless(
            VIEWED_NAP,
            || stop.requested(),
            |waiting_for| {
                if let Some(work) = waiting_for {
                    tracing::debug!(work, "the visible sky waits for a person's work");
                }
            },
        );
        if !running {
            return Err(failed(Failure::Stopped));
        }
    }
    let _turn = service
        .visible_sky
        .turn(span)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // Requests left behind while this one waited end here.
    if stop.requested() {
        return Err(failed(Failure::Stopped));
    }
    let _interactive = (priority == Priority::Interactive).then(|| {
        #[cfg(any(test, feature = "test-support"))]
        service
            .visible_sky
            .guards
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        state.begin_named_interactive_job("the visible sky")
    });
    let budget = plan_workers(None, &state.worker_policy(), priority, None);
    let lease = state.lease_workers(priority, budget.workers);
    let pool = ComputePool::take("visible-sky", lease.workers).map_err(|error| {
        tracing::error!(%error, "no pool for the visible sky");
        FeasibilityError::Api(Error::Internal)
    })?;
    tracing::debug!(
        workers = lease.workers,
        ?span,
        ?priority,
        "measuring the visible sky"
    );
    // The skies, the grids and the crossings all run inside the pool.
    pool.install(|| measure(service, inputs, nights, minimum_minutes, span, wanted, stop))
        .map_err(failed)
}

/// [`compute`]'s arithmetic, on the pool of the calling thread.
fn measure(
    service: &Service,
    inputs: Inputs,
    nights: Nights,
    minimum_minutes: u32,
    span: Span,
    wanted: Wanted,
    stop: &Stop,
) -> Result<Answer, Failure> {
    let site = inputs.site;
    let kept = &service.visible_sky;
    // A year's skies and grids are kept apart from the month's, which
    // Nights shares: 53 nights a rig would push a month of them out. Each
    // reads a night the other already holds.
    let (kept_skies, other_skies, kept_grids, other_grids) = match span {
        Span::Now => (
            &service.skies,
            &kept.year.skies,
            &kept.month,
            &kept.year.grids,
        ),
        Span::Year => (
            &kept.year.skies,
            &service.skies,
            &kept.year.grids,
            &kept.month,
        ),
    };
    let began = std::time::Instant::now();
    let past_the_end = || Failure::Refused("The last night must be 2098-12-31 or earlier.".into());
    let dates: Vec<NightDate> = match nights {
        Nights::Dates(dates) => dates,
        Nights::Coming {
            nights,
            every,
            now_ms,
        } => {
            let under_way = NightDate::at(now_ms, site.longitude_degrees)
                .ok_or(Failure::Night(NightError::InvalidRequest))?;
            let noon = under_way.span(site.longitude_degrees).start_ms;
            let sky = skies_for(&service.skies, &kept.year.skies, site, &[noon])?;
            let first = coming_night(under_way, &sky[0], now_ms).ok_or_else(past_the_end)?;
            let dates = nights_from(first, nights, every);
            if dates.len() != nights as usize {
                return Err(past_the_end());
            }
            dates
        }
    };
    let noons: Vec<u64> = dates
        .iter()
        .map(|date| date.span(site.longitude_degrees).start_ms)
        .collect();
    let skies = skies_for(kept_skies, other_skies, site, &noons)?;
    let horizon = &inputs.placed.horizon;
    let runs: Vec<DarkRuns<'_>> = skies
        .iter()
        .map(|sky| DarkRuns::new(sky, horizon, inputs.limits, DARK_BELOW_DEGREES))
        .collect::<Result<_, _>>()?;
    let skies_ms = began.elapsed().as_millis();
    let horizon_key = match horizon {
        Horizon::FixedMinimum {} => None,
        Horizon::Custom { points } => Some(Arc::new(
            points
                .iter()
                .flat_map(|p| [p.azimuth_degrees.to_bits(), p.altitude_degrees.to_bits()])
                .collect(),
        )),
    };
    // A run counts in whole samples; a minimum under one sample still
    // needs one sample in view.
    let needed = (u64::from(minimum_minutes) * 60_000)
        .div_ceil(STEP_MS)
        .max(1) as u32;
    let send_measured = matches!(wanted, Wanted::Picture { measured: true });
    if let Wanted::Places(places) = wanted {
        // Each place measured as a grid node is, on every night counted:
        // a few observations a place, with the skies kept.
        let places = places
            .into_iter()
            .map(|at| {
                let nights_in_view = match span {
                    // A year's place is filled in between its measured
                    // nights as a node of the picture is.
                    Span::Year => year_count(&runs, at, needed)?,
                    Span::Now => {
                        let placed = place_over(&runs, at)?;
                        let mut nights = 0;
                        for (night, runs) in runs.iter().enumerate() {
                            if runs.reaches_placed(at, needed, &placed, night)? {
                                nights += 1;
                            }
                        }
                        nights
                    }
                };
                Ok(PlaceNights {
                    ra_degrees: at.ra_degrees,
                    dec_degrees: at.dec_degrees,
                    nights_in_view,
                    at_least: (span == Span::Year).then_some(nights_in_view >= YEAR_CLEAR_NIGHTS),
                })
            })
            .collect::<Result<Vec<_>, NightError>>()?;
        return Ok(Answer::Places(PlacesView {
            first_night: dates[0],
            nights_counted: nights_counted(span, dates.len()),
            at_least_nights: (span == Span::Year).then_some(YEAR_CLEAR_NIGHTS),
            places,
        }));
    }
    let keys: Vec<Key> = noons
        .iter()
        .map(|noon| key(&inputs, &horizon_key, *noon, needed))
        .collect();
    let mut grids: Vec<Option<Grid>> = keys
        .iter()
        .map(|key| kept_grids.get(key).or_else(|| other_grids.get(key)))
        .collect();
    // Every row of the nights not kept, across the pool: a row's nodes
    // are placed once for all those nights. A row not yet begun when the
    // caller goes is not begun.
    let missing: Vec<usize> = (0..grids.len())
        .filter(|night| grids[*night].is_none())
        .collect();
    let rows: Vec<usize> = if missing.is_empty() {
        Vec::new()
    } else {
        (0..ROWS).collect()
    };
    let measured: Vec<Result<Vec<Vec<bool>>, Failure>> = rows
        .par_iter()
        .map(|row| {
            if stop.requested() {
                return Err(Failure::Stopped);
            }
            Ok(grid_rows(&runs, &missing, *row, needed)?)
        })
        .collect();
    let mut fresh: Vec<Vec<bool>> = missing
        .iter()
        .map(|_| Vec::with_capacity(COLS * ROWS))
        .collect();
    for row in measured {
        for (grid, row) in fresh.iter_mut().zip(row?) {
            grid.extend(row);
        }
    }
    for (night, grid) in missing.into_iter().zip(fresh) {
        let grid = Arc::new(grid);
        kept_grids.keep(keys[night].clone(), Arc::clone(&grid));
        grids[night] = Some(grid);
    }
    let grids: Vec<Grid> = grids.into_iter().flatten().collect();
    let grids_ms = began.elapsed().as_millis() - skies_ms;
    // On how many of the nights each node is in view: the kept grids
    // added up, with no new astronomy. A year's count takes in the nights
    // between its measured ones, worked out from them.
    let counted = nights_counted(span, grids.len());
    let counts: Vec<u16> = match span {
        Span::Year => {
            let measured: Vec<&[bool]> = grids.iter().map(|grid| grid.as_slice()).collect();
            fill::counts(&measured, COLS)
        }
        Span::Now => (0..COLS * ROWS)
            .map(|index| grids.iter().filter(|grid| grid[index]).count() as u16)
            .collect(),
    };
    let every: Vec<bool> = counts
        .iter()
        .map(|count| u32::from(*count) == counted)
        .collect();
    // Whether a place between nodes has its run on every night, or on any:
    // placed once for all of them. An error here fails the request, as it
    // does in a grid row.
    let on_nights = |at: IcrsPosition, every: bool| -> Result<bool, Failure> {
        if stop.requested() {
            return Err(Failure::Stopped);
        }
        if span == Span::Year {
            return Ok(year_all_or_any(&runs, &grids, at, needed, every)?);
        }
        let placed = place_over(&runs, at)?;
        for (night, runs) in runs.iter().enumerate() {
            if runs.reaches_placed(at, needed, &placed, night)? != every {
                return Ok(!every);
            }
        }
        Ok(every)
    };
    // A year's picture leaves clear the sky in view on a week's worth of
    // nights and draws no every-night line, so it is not placed. Season,
    // which reads a year's answer, draws its own lines.
    let every_night = match span {
        Span::Now => Some(region(&every, &|at| on_nights(at, true))?),
        Span::Year => None,
    };
    let any_night = if grids.len() > 1 {
        let any: Vec<bool> = counts.iter().map(|count| *count > 0).collect();
        Some(region(&any, &|at| on_nights(at, false))?)
    } else {
        None
    };
    // A year's clear sky: in view on a week's worth of nights.
    let at_least = if span == Span::Year {
        let enough: Vec<bool> = counts
            .iter()
            .map(|count| u32::from(*count) >= YEAR_CLEAR_NIGHTS)
            .collect();
        let region = region(&enough, &|at| {
            if stop.requested() {
                return Err(Failure::Stopped);
            }
            Ok(year_at_least(&runs, &grids, at, needed, YEAR_CLEAR_NIGHTS)?)
        })?;
        Some(AtLeast {
            nights: YEAR_CLEAR_NIGHTS,
            region,
        })
    } else {
        None
    };
    // Where the time went, for the next person to wonder.
    tracing::debug!(
        nights = dates.len(),
        needed,
        skies_ms = skies_ms as u64,
        grids_ms = grids_ms as u64,
        lines_ms = (began.elapsed().as_millis() - skies_ms - grids_ms) as u64,
        "measured the visible sky"
    );
    let limits = inputs.limits;
    Ok(Answer::Picture(Box::new(View {
        rig: inputs.rig,
        planning_site: inputs.placed.site.clone(),
        site,
        location_from: inputs.placed.location_from,
        horizon: match horizon {
            Horizon::Custom { .. } => HorizonKind::Custom,
            Horizon::FixedMinimum {} => HorizonKind::Flat,
        },
        horizon_from: inputs.placed.horizon_from,
        limits: Limits {
            minimum_altitude_degrees: limits
                .rig_minimum_degrees
                .max(limits.project_minimum_degrees),
            maximum_altitude_degrees: limits
                .rig_maximum_degrees
                .min(limits.project_maximum_degrees),
            horizon_offset_degrees: limits.horizon_offset_degrees,
        },
        minimum_minutes,
        rig_minimum_minutes: inputs.rig_minimum_minutes,
        step_minutes: (STEP_MS / 60_000) as u32,
        dark_below_degrees: DARK_BELOW_DEGREES,
        nights: dates
            .iter()
            .zip(&skies)
            .map(|(date, sky)| {
                let dark = sky.darkness(DARK_BELOW_DEGREES);
                NightSpan {
                    date: *date,
                    dusk_ms: dark.map(|(dusk, _)| dusk),
                    dawn_ms: dark.map(|(_, dawn)| dawn),
                }
            })
            .collect(),
        span,
        every_nights: match span {
            Span::Now => 1,
            Span::Year => YEAR_EVERY_NIGHTS,
        },
        grid: GridShape {
            degrees: GRID_DEGREES,
            columns: COLS,
            rows: ROWS,
        },
        nights_counted: counted,
        measured: (span == Span::Year && send_measured).then(|| {
            use base64::Engine;
            let measured: Vec<&[bool]> = grids.iter().map(|grid| grid.as_slice()).collect();
            Measured {
                in_view: base64::engine::general_purpose::STANDARD.encode(fill::pack(&measured)),
                bytes_a_night: (COLS * ROWS).div_ceil(8),
                turn_degrees_a_night: fill::TURN_DEGREES_A_NIGHT,
            }
        }),
        counts: {
            use base64::Engine;
            let bytes: Vec<u8> = counts
                .iter()
                .flat_map(|count| count.to_le_bytes())
                .collect();
            base64::engine::general_purpose::STANDARD.encode(bytes)
        },
        every_night,
        at_least,
        any_night,
    })))
}

/// What the rig's sky is judged with, read on one store snapshot. `422`
/// when the rig has no location, or limits that leave nothing to image.
pub fn read_inputs(store: &MetaStore, rig_id: Uuid) -> Result<Inputs, FeasibilityError> {
    let rig = store.rig(rig_id)?.ok_or(Error::Missing)?;
    // A rig with no profile yet can still use its site's location and
    // horizon; its limits are the defaults until it has one.
    let profile = store.rig_profile(rig_id)?;
    let placed = store.rig_site(rig_id, profile.as_ref())?;
    let profile = profile.unwrap_or_else(|| RigProfile::empty(rig_id, 0));
    // Global, then the rig's site, then the rig: the limits its Target
    // Scheduler projects start from.
    let scheduling = store
        .effective_observing_preferences(rig_id, None)?
        .scheduling
        .values;
    let Some(site) = placed.location else {
        return Err(FeasibilityError::NotReady(format!(
            "{} has no location. Choose a Planning site in Rig setup.",
            rig.name
        )));
    };
    let limits = combined_limits(
        &profile.limits.value,
        scheduling.minimum_altitude_degrees,
        scheduling.maximum_altitude_degrees,
        scheduling.horizon_offset_degrees,
    )
    .map_err(|limits| {
        FeasibilityError::NotReady(format!(
            "{}: the altitude limits leave nothing to image ({limits}).",
            rig.name
        ))
    })?;
    Ok(Inputs {
        rig,
        placed,
        site,
        limits,
        rig_minimum_minutes: scheduling.minimum_time_minutes,
    })
}

/// The nights a request asks for by date: `nights` of them, one of every
/// `every`, from `first`. `400` with the reason when `first` is not a
/// night, or the nights run past the last one the astronomy times.
pub fn nights_asked(
    first: &str,
    nights: u32,
    every: u32,
) -> Result<Vec<NightDate>, FeasibilityError> {
    let first = first.parse::<NightDate>().map_err(|_| {
        FeasibilityError::Rejected(
            "first_night must be a date from 1970-01-02 to 2098-12-31, written YYYY-MM-DD.".into(),
        )
    })?;
    let dates = nights_from(first, nights, every);
    if dates.len() != nights as usize {
        return Err(FeasibilityError::Rejected(
            "The last night must be 2098-12-31 or earlier.".into(),
        ));
    }
    Ok(dates)
}

/// Asks the work to stop when the request that started it is dropped, as
/// it is when its caller hangs up or cancels.
pub(crate) struct StopWhenDropped(pub(crate) Stop);

impl Drop for StopWhenDropped {
    fn drop(&mut self) {
        self.0.request();
    }
}

/// What both requests say about the rig, the minimum and the nights.
struct Asked {
    rig: Uuid,
    minimum_minutes: Option<u32>,
    first_night: Option<String>,
    nights: Option<u32>,
    span: Option<Span>,
    priority: Priority,
}

/// Read the rig, settle the nights and the minimum, and measure off the
/// request's thread.
async fn answer<S: Host>(
    state: Arc<S>,
    asked: Asked,
    wanted: Wanted,
) -> Result<Answer, FeasibilityError> {
    let service = enabled(&state)?;
    let span = asked.span.unwrap_or(Span::Now);
    let (nights, every) = match (asked.span, asked.nights) {
        (Some(Span::Year), None) => (YEAR_NIGHTS, YEAR_EVERY_NIGHTS),
        (Some(Span::Year), Some(_)) => {
            return Err(FeasibilityError::Rejected(
                "Leave nights out with span year: a year always measures 53 nights, one a week."
                    .into(),
            ));
        }
        (Some(Span::Now), None) => (MOST_NIGHTS, 1),
        (_, nights) => (nights.unwrap_or(1), 1),
    };
    if every == 1 && !(1..=MOST_NIGHTS).contains(&nights) {
        return Err(FeasibilityError::Rejected(format!(
            "nights must be between 1 and {MOST_NIGHTS}."
        )));
    }
    if asked
        .minimum_minutes
        .is_some_and(|minutes| minutes > MAX_MINIMUM_MINUTES)
    {
        return Err(FeasibilityError::Rejected(format!(
            "minimum_minutes must be at most {MAX_MINIMUM_MINUTES}."
        )));
    }
    let rig_id = asked.rig;
    let inputs = service
        .clone()
        .with_reader(move |store| read_inputs(store, rig_id))
        .await?;
    let nights = match asked.first_night.as_deref() {
        Some(first) => Nights::Dates(nights_asked(first, nights, every)?),
        // No date: from the night that is coming at the rig's site.
        None => Nights::Coming {
            nights,
            every,
            now_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
        },
    };
    let minimum_minutes = asked
        .minimum_minutes
        .unwrap_or(inputs.rig_minimum_minutes)
        .min(MAX_MINIMUM_MINUTES);
    // No store slot is held while the sky is measured. The work runs on a
    // blocking thread that outlives this request, so it is told when the
    // request is dropped.
    let stop = Stop::new();
    let gone = StopWhenDropped(stop.clone());
    let priority = asked.priority;
    let answer = blocking(move || {
        compute(
            &state,
            &service,
            SkyQuestion {
                inputs,
                nights,
                minimum_minutes,
                span,
                wanted,
            },
            priority,
            &stop,
        )
    })
    .await??;
    drop(gone);
    Ok(answer)
}

pub async fn evaluate<S: Host>(
    State(state): State<Arc<S>>,
    Json(request): Json<Request>,
) -> Result<Json<ApiResponse<View>>, FeasibilityError> {
    let asked = Asked {
        rig: request.rig,
        minimum_minutes: request.minimum_minutes,
        first_night: request.first_night,
        nights: request.nights,
        span: request.span,
        priority: request.priority.priority(),
    };
    if request.measured && request.span != Some(Span::Year) {
        return Err(FeasibilityError::Rejected(
            "Send measured only with span year: only a year has measured nights to send.".into(),
        ));
    }
    let wanted = Wanted::Picture {
        measured: request.measured,
    };
    match answer(state, asked, wanted).await? {
        Answer::Picture(view) => Ok(Json(ApiResponse::success(*view))),
        Answer::Places(_) => Err(Error::Internal.into()),
    }
}

/// The most places one request counts.
const MOST_PLACES: usize = 16;

/// What `/sky/visible-places` is asked: the rig, minimum and nights as
/// for the picture, and the places to count them for.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorVisiblePlacesRequest")]
pub struct PlacesRequest {
    rig: Uuid,
    #[serde(default)]
    #[ts(optional = nullable)]
    minimum_minutes: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    first_night: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    nights: Option<u32>,
    #[serde(default)]
    #[ts(optional = nullable)]
    span: Option<Span>,
    /// Who began the request. Without it, a page did.
    #[serde(default)]
    #[ts(as = "Option<AskedBy>", optional)]
    priority: AskedBy,
    /// ICRS degrees.
    places: Vec<IcrsPosition>,
}

/// On how many of the nights some places are in view: each place measured
/// itself, not read off the grid, so words about a place agree with the
/// lines drawn beside them.
pub async fn places<S: Host>(
    State(state): State<Arc<S>>,
    Json(request): Json<PlacesRequest>,
) -> Result<Json<ApiResponse<PlacesView>>, FeasibilityError> {
    let on_the_sky = |place: &IcrsPosition| {
        (0.0..360.0).contains(&place.ra_degrees) && (-90.0..=90.0).contains(&place.dec_degrees)
    };
    if request.places.is_empty()
        || request.places.len() > MOST_PLACES
        || !request.places.iter().all(on_the_sky)
    {
        return Err(FeasibilityError::Rejected(format!(
            "places must be 1 to {MOST_PLACES} positions, each with ra_degrees from 0 up to 360 and dec_degrees from -90 to 90."
        )));
    }
    let asked = Asked {
        rig: request.rig,
        minimum_minutes: request.minimum_minutes,
        first_night: request.first_night,
        nights: request.nights,
        span: request.span,
        priority: request.priority.priority(),
    };
    match answer(state, asked, Wanted::Places(request.places)).await? {
        Answer::Places(view) => Ok(Json(ApiResponse::success(view))),
        Answer::Picture(_) => Err(Error::Internal.into()),
    }
}

#[cfg(test)]
mod year_check;

/// The types this module's routes send and receive, for the browser's
/// generated types (`psf_guard::server::api_types`).
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<PlacesRequest>(),
        declaration::<Request>(),
        declaration::<PlacesView>(),
        declaration::<View>(),
        declaration::<AskedBy>(),
        declaration::<AtLeast>(),
        declaration::<GridShape>(),
        declaration::<HorizonKind>(),
        declaration::<Measured>(),
        declaration::<NightSpan>(),
        declaration::<PlaceNights>(),
        declaration::<Region>(),
        declaration::<Span>(),
        declaration::<Limits>(),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_that_cannot_be_judged_fails_the_region() {
        // A cap around the north pole: its edge has crossings to place.
        let cap: Vec<bool> = (0..COLS * ROWS).map(|index| index / COLS >= 70).collect();
        // The lowest row in view is at +50°; the sky is in view from +48.6°.
        let placed = region(&cap, &|at| Ok(at.dec_degrees >= 48.6)).unwrap();
        assert_eq!(placed.lines.len(), 1);
        assert!(placed.lines[0]
            .iter()
            .all(|point| (point[1] - 48.6).abs() < 0.13));
        let failed = region(&cap, &|_| Err(Failure::Night(NightError::InvalidRequest)));
        assert_eq!(
            failed.err(),
            Some(Failure::Night(NightError::InvalidRequest))
        );
        // The caller going while crossings are placed ends it the same way.
        assert_eq!(
            region(&cap, &|_| Err(Failure::Stopped)).err(),
            Some(Failure::Stopped)
        );
    }

    /// The grids and lines of `nights` from `first_noon` at a site, by the
    /// shortcut or by the plain rule: the same steps the endpoint takes.
    fn regions(
        site: Site,
        first_noon: u64,
        nights: u64,
        horizon: &Horizon,
        minimum_degrees: f64,
        needed: u32,
        plain: bool,
    ) -> (Vec<Vec<bool>>, Region, Region) {
        let limits = AltitudeLimits {
            rig_minimum_degrees: minimum_degrees,
            project_minimum_degrees: -90.0,
            horizon_offset_degrees: 0.0,
            rig_maximum_degrees: 90.0,
            project_maximum_degrees: 90.0,
        };
        let skies: Vec<NightSky> = (0..nights)
            .map(|night| NightSky::new(site, first_noon + night * 86_400_000, STEP_MS).unwrap())
            .collect();
        let runs: Vec<DarkRuns<'_>> = skies
            .iter()
            .map(|sky| {
                if plain {
                    DarkRuns::plain(sky, horizon, limits, DARK_BELOW_DEGREES).unwrap()
                } else {
                    DarkRuns::new(sky, horizon, limits, DARK_BELOW_DEGREES).unwrap()
                }
            })
            .collect();
        let wanted: Vec<usize> = (0..runs.len()).collect();
        let rows: Vec<Vec<Vec<bool>>> = (0..ROWS)
            .into_par_iter()
            .map(|row| grid_rows(&runs, &wanted, row, needed).unwrap())
            .collect();
        let mut grids: Vec<Vec<bool>> = wanted.iter().map(|_| Vec::new()).collect();
        for row in rows {
            for (grid, row) in grids.iter_mut().zip(row) {
                grid.extend(row);
            }
        }
        let on_nights = |at: IcrsPosition, every: bool| -> Result<bool, Failure> {
            let placed = place_over(&runs, at)?;
            for (night, runs) in runs.iter().enumerate() {
                if runs.reaches_placed(at, needed, &placed, night)? != every {
                    return Ok(!every);
                }
            }
            Ok(every)
        };
        let every: Vec<bool> = (0..COLS * ROWS)
            .map(|index| grids.iter().all(|grid| grid[index]))
            .collect();
        let any: Vec<bool> = (0..COLS * ROWS)
            .map(|index| grids.iter().any(|grid| grid[index]))
            .collect();
        let every = region(&every, &|at| on_nights(at, true)).unwrap();
        let any = region(&any, &|at| on_nights(at, false)).unwrap();
        (grids, every, any)
    }

    #[test]
    fn the_shortcut_draws_the_lines_the_plain_rule_draws() {
        let point = |azimuth_degrees: f64, altitude_degrees: f64| {
            psf_guard_director_core::visibility::HorizonPoint {
                azimuth_degrees,
                altitude_degrees,
            }
        };
        let wall = Horizon::Custom {
            points: vec![
                point(0.0, 10.0),
                point(119.0, 10.0),
                point(120.0, 65.0),
                point(150.0, 65.0),
                point(151.0, 10.0),
                point(360.0, 10.0),
            ],
        };
        // A mast one degree wide, due south.
        let narrow = Horizon::Custom {
            points: vec![
                point(0.0, 5.0),
                point(179.5, 5.0),
                point(180.0, 70.0),
                point(181.0, 70.0),
                point(181.5, 5.0),
                point(360.0, 5.0),
            ],
        };
        let flat = Horizon::FixedMinimum {};
        let site = |latitude_degrees: f64, longitude_degrees: f64| Site {
            latitude_degrees,
            longitude_degrees,
            elevation_meters: 100.0,
        };
        // Local noon on the first night, near enough: the instant's night.
        let noon = |date: &str, longitude: f64| {
            date.parse::<NightDate>().unwrap().span(longitude).start_ms
        };
        let cases: [(&str, Site, &str, u64, &Horizon, f64, u32); 6] = [
            (
                "the scratch site and its wall",
                site(40.0, -105.3),
                "2026-11-15",
                4,
                &wall,
                20.0,
                6,
            ),
            (
                "the same at one sample",
                site(40.0, -105.3),
                "2026-11-15",
                3,
                &wall,
                20.0,
                1,
            ),
            (
                "52° north in June, a short dark",
                site(52.0, 0.0),
                "2027-06-05",
                4,
                &flat,
                25.0,
                6,
            ),
            (
                "Tromsø as the dark returns",
                site(69.6, 18.9),
                "2027-09-10",
                5,
                &flat,
                20.0,
                2,
            ),
            (
                "Cape Town and the wall",
                site(-33.9, 18.5),
                "2027-01-10",
                3,
                &wall,
                15.0,
                12,
            ),
            (
                "a mast one degree wide",
                site(40.0, -105.3),
                "2027-03-01",
                3,
                &narrow,
                0.0,
                3,
            ),
        ];
        for (name, site, date, nights, horizon, minimum, needed) in cases {
            let first = noon(date, site.longitude_degrees);
            let (grids, every, any) = regions(site, first, nights, horizon, minimum, needed, false);
            let (plain_grids, plain_every, plain_any) =
                regions(site, first, nights, horizon, minimum, needed, true);
            // Node for node and point for point: no difference at all.
            assert_eq!(grids, plain_grids, "{name}: grids");
            assert_eq!(every.lines, plain_every.lines, "{name}: every night");
            assert_eq!(any.lines, plain_any.lines, "{name}: any night");
            assert_eq!(every.sky_fraction, plain_every.sky_fraction, "{name}");
            assert_eq!(any.sky_fraction, plain_any.sky_fraction, "{name}");
            // And there was something to compare.
            assert!(
                !any.lines.is_empty() && any.sky_fraction > 0.05,
                "{name}: {}",
                any.sky_fraction
            );
        }
    }

    #[test]
    fn the_nights_asked_stay_inside_the_years_the_astronomy_times() {
        let asked = |first, nights| nights_asked(first, nights, 1);
        let dates = asked("1970-01-02", 2).ok().unwrap();
        assert_eq!(dates[1].to_string(), "1970-01-03");
        assert_eq!(asked("2098-12-31", 1).ok().unwrap().len(), 1);
        for (first, nights) in [
            ("1970-01-01", 1),
            ("2099-01-01", 1),
            ("2098-12-31", 2),
            ("2098-12-02", 31),
            ("2026-9-24", 1),
            ("tonight", 1),
        ] {
            assert!(
                matches!(asked(first, nights), Err(FeasibilityError::Rejected(_))),
                "{first} for {nights}"
            );
        }
        assert_eq!(asked("2098-12-01", 31).ok().unwrap().len(), 31);
        // A year: one night a week, 53 of them, the last a day short of a
        // year after the first.
        let year = nights_asked("2026-11-16", YEAR_NIGHTS, YEAR_EVERY_NIGHTS)
            .ok()
            .unwrap();
        assert_eq!(year.len(), 53);
        assert_eq!(year[0].to_string(), "2026-11-16");
        assert_eq!(year[1].to_string(), "2026-11-23");
        assert_eq!(year[52].to_string(), "2027-11-15");
        assert!(year.windows(2).all(|pair| pair[0].days_until(pair[1]) == 7));
        // A year that would run past the last night is refused whole.
        assert!(matches!(
            nights_asked("2098-01-10", YEAR_NIGHTS, YEAR_EVERY_NIGHTS),
            Err(FeasibilityError::Rejected(_))
        ));
    }

    #[test]
    fn with_no_date_the_first_night_is_the_one_that_is_coming() {
        // Los Angeles. The night of 2026-09-24 opens at local mean noon,
        // 19:53 UTC, and is dark from about 02:50 to 12:40 UTC on the 25th.
        let site = Site {
            latitude_degrees: 34.2,
            longitude_degrees: -118.3,
            elevation_meters: 400.0,
        };
        let night: NightDate = "2026-09-24".parse().unwrap();
        let noon = night.span(site.longitude_degrees).start_ms;
        let sky = NightSky::new(site, noon, STEP_MS).unwrap();
        let (dusk, dawn) = sky.darkness(DARK_BELOW_DEGREES).unwrap();
        // The first night for an instant, as a request without a date
        // finds it.
        let first = |now_ms: u64| {
            let under_way = NightDate::at(now_ms, site.longitude_degrees).unwrap();
            let sky = NightSky::new(
                site,
                under_way.span(site.longitude_degrees).start_ms,
                STEP_MS,
            )
            .unwrap();
            coming_night(under_way, &sky, now_ms).unwrap().to_string()
        };
        // In the afternoon and evening, before dusk: tonight.
        assert_eq!(first(noon + 1), "2026-09-24");
        assert_eq!(first(dusk - 1), "2026-09-24");
        // While it is dark, the night under way, past midnight too.
        assert_eq!(first(dusk + 3_600_000), "2026-09-24");
        assert_eq!(first(dawn - 1), "2026-09-24");
        // From dawn the night has ended: the next one is counted first,
        // all morning, and still is after noon, when it is tonight.
        assert_eq!(first(dawn), "2026-09-25");
        assert_eq!(first(noon + 86_400_000 - 1), "2026-09-25");
        assert_eq!(first(noon + 86_400_000 + 1), "2026-09-25");
        // The morning before: the night of the 23rd has ended.
        assert_eq!(first(noon - 3_600_000), "2026-09-24");
        // Tromsø at midsummer never gets dark: the night under way stands
        // until six in the morning, local mean time.
        let north = Site {
            latitude_degrees: 69.6,
            longitude_degrees: 18.9,
            elevation_meters: 10.0,
        };
        let midsummer: NightDate = "2026-06-20".parse().unwrap();
        let noon = midsummer.span(north.longitude_degrees).start_ms;
        let light = NightSky::new(north, noon, STEP_MS).unwrap();
        assert_eq!(light.darkness(DARK_BELOW_DEGREES), None);
        let hour = 3_600_000;
        assert_eq!(
            coming_night(midsummer, &light, noon + 17 * hour),
            Some(midsummer)
        );
        assert_eq!(
            coming_night(midsummer, &light, noon + 18 * hour),
            midsummer.next()
        );
        // On the last night there is, nothing follows.
        let last: NightDate = "2098-12-31".parse().unwrap();
        let noon = last.span(site.longitude_degrees).start_ms;
        let sky = NightSky::new(site, noon, STEP_MS).unwrap();
        assert_eq!(coming_night(last, &sky, noon + 23 * hour), None);
    }
}
