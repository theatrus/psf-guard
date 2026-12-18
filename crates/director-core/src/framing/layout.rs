//! A mosaic as a set of panels, each with a stable id, its own place and a
//! lock. A grid is one way to make such a set, not the stored shape.
//!
//! Places are measured on the tangent plane at the framing's center, along
//! the camera's axes, in panel sizes: `x` in panel widths toward the
//! camera's right (west at camera angle zero), `y` in panel heights toward
//! its up (north at angle zero). Planned panels share the framing's panel
//! size and camera angle. A locked panel measured from its frames keeps
//! the field and angle it was shot with ([`MeasuredGeometry`]); overlaps are
//! read from the panels' outlines in the camera's frame, so turning the
//! mosaic never changes one.

use super::measured::MeasuredGeometry;
use super::shape::{shape_issues, PanelShape};
use super::{FramingError, Mosaic, MAX_PANELS};
use serde::{Deserialize, Serialize};

/// The longest panel id: activation records it beside the target, and
/// Target Scheduler shows it at the end of the target's name.
pub const MAX_PANEL_ID_LEN: usize = 32;
/// The longest name a person gives a panel, in characters. Target Scheduler
/// shows the name after the target's, and N.I.N.A. writes it into the file
/// names of the panel's frames.
pub const MAX_PANEL_NAME_LEN: usize = 40;
/// Characters a Windows file name cannot hold. N.I.N.A. saves a panel's
/// frames under its target's name, so a panel's name has none of them.
pub const PANEL_NAME_FORBIDDEN: [char; 9] = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
/// A name pattern is checked with this number in place of `{n}` and
/// `{a}`, so a name stays within the limit however many panels are added.
const PATTERN_CHECK_NUMBER: usize = 9999;
/// Overlap and gap comparisons forgive this much of a panel side, far below
/// a pixel, so a place snapped to the minimum reads as the minimum.
pub const PLACE_TOLERANCE: f64 = 1e-6;
/// Panels this close on both axes are one place: activation would write
/// two targets on the same sky.
const SAME_PLACE: f64 = 1e-6;
/// Two panels that share at least this much of a side along their seam sit
/// side by side, and their seam should carry the minimum overlap; less is a
/// corner.
pub const SIDE_BY_SIDE: f64 = 0.5;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "DirectorPanelPlacement"))]
pub struct PanelPlacement {
    /// Stable for the panel's life. A grid names its panels `r{row}c{column}`
    /// and a panel added since gets `p{n}`; neither changes when it moves.
    pub id: String,
    /// Panel widths toward the camera's right from the framing's center.
    pub x: f64,
    /// Panel heights toward the camera's up from the framing's center.
    pub y: f64,
    /// Fixed in place: a save may not move it, or the framing's center,
    /// angle or panel size under it, while it stays locked.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(as = "Option<bool>", optional))]
    pub locked: bool,
    /// Unlocked by hand although its target has frames, so the framing view
    /// does not lock it again. Locking it clears this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(as = "Option<bool>", optional))]
    pub unlocked_by_hand: bool,
    /// Where a locked panel's frames were really shot. When present the
    /// panel is drawn, checked and activated as shot, not as planned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub measured: Option<MeasuredGeometry>,
    /// For a locked panel measured from its frames: activation sets its
    /// target's angle to the angle the frames were shot at, so they are
    /// graded against that angle. The target keeps its frames.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(as = "Option<bool>", optional))]
    pub plan_at_shot_angle: bool,
    /// The panel's own turn from the framing's angle on the plane, degrees,
    /// counter-clockwise as the camera sees the sky (the way a larger
    /// position angle turns), -180 to 180. Most panels keep 0.
    #[serde(default, skip_serializing_if = "is_unturned")]
    #[cfg_attr(feature = "ts", ts(as = "Option<f64>", optional))]
    pub angle_offset_degrees: f64,
    /// The name a person gave the panel, or the layout's name pattern gave
    /// it when it was added. It is shown in place of the id, and activation
    /// writes it after the target's name. Without one the id is the name,
    /// and activation leaves the name of a target that already exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub name: Option<String>,
}

fn is_unturned(degrees: &f64) -> bool {
    *degrees == 0.0
}

impl PanelPlacement {
    /// A planned panel, unlocked, at `x` and `y` in panel sizes.
    pub fn at(id: impl Into<String>, x: f64, y: f64) -> Self {
        Self {
            id: id.into(),
            x,
            y,
            locked: false,
            unlocked_by_hand: false,
            measured: None,
            plan_at_shot_angle: false,
            angle_offset_degrees: 0.0,
            name: None,
        }
    }

    /// What the panel is called: its name, or its id without one.
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }
}

/// Whether `name` can be a panel's name: one to 40 characters with no
/// space at either end, no control character and none a file name cannot
/// hold.
pub fn valid_panel_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_PANEL_NAME_LEN
        && name.trim() == name
        && !name
            .chars()
            .any(|c| c.is_control() || PANEL_NAME_FORBIDDEN.contains(&c))
}

/// A panel's letter: 1 is `A`, 26 is `Z`, 27 is `AA`.
fn panel_letters(mut number: usize) -> String {
    let mut letters = Vec::new();
    while number > 0 {
        number -= 1;
        letters.push(b'A' + (number % 26) as u8);
        number /= 26;
    }
    letters.reverse();
    String::from_utf8(letters).unwrap_or_default()
}

/// The name a pattern gives panel `number`, counted from one: `{n}` becomes
/// the number and `{a}` its letter, so `Panel {n}` names the third panel
/// `Panel 3` and `{a}` names it `C`.
pub fn pattern_name(pattern: &str, number: usize) -> String {
    pattern
        .replace("{n}", &number.to_string())
        .replace("{a}", &panel_letters(number))
}

/// Words that come before a panel's number or letter in a target's name,
/// as in N.I.N.A.'s `M31 Panel 2`. They belong to the panel's name, not to
/// the target's.
const PANEL_WORDS: [&str; 3] = ["panel", "pane", "tile"];

/// What the names of a mosaic's targets say its panels are called: the
/// target's name, which every name starts with, and what each adds after
/// one space. `M31 Panel 1` and `M31 Panel 2` are the panels `Panel 1` and
/// `Panel 2` of `M31`; `M31 Core` and `M31 West wing` are `Core` and
/// `West wing`. The target's name, a space and a panel's name give back
/// that target's name exactly, so an activation that writes them renames
/// nothing. `None` when the names share no whole word, or what they add is
/// not a valid panel name each panel has to itself.
pub fn panel_names_in(names: &[&str]) -> Option<(String, Vec<String>)> {
    let first = *names.first()?;
    if names.len() < 2 {
        return None;
    }
    // The longest start, up to a space, that every name has and adds to.
    let cut = first.match_indices(' ').map(|(at, _)| at).rfind(|at| {
        names
            .iter()
            .all(|name| name.len() > at + 1 && name.starts_with(&first[..=*at]))
    })?;
    let mut base = &first[..cut];
    let mut word = "";
    if let Some((head, last)) = base.rsplit_once(' ')
        && !head.is_empty()
        && PANEL_WORDS.contains(&last.to_lowercase().as_str())
    {
        base = head;
        word = last;
    }
    if base.is_empty() || base.trim() != base {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut panels = Vec::with_capacity(names.len());
    for name in names {
        let added = &name[cut + 1..];
        let panel = if word.is_empty() {
            added.to_owned()
        } else {
            format!("{word} {added}")
        };
        if !valid_panel_name(&panel) || !seen.insert(panel.to_lowercase()) {
            return None;
        }
        panels.push(panel);
    }
    Some((base.to_owned(), panels))
}

/// The pattern that makes every one of `names`, when one does: `Panel 1`
/// and `Panel 2` come from `Panel {n}`, `A` and `B` from `{a}`. Panels
/// added later are then named on from the highest. `None` for names no one
/// pattern makes, such as `Core` and `West wing`.
pub fn name_pattern_of(names: &[&str]) -> Option<String> {
    let first = *names.first()?;
    let numbered = first.trim_end_matches(|c: char| c.is_ascii_digit());
    let lettered = first.trim_end_matches(|c: char| c.is_ascii_uppercase());
    [(numbered, "{n}"), (lettered, "{a}")]
        .into_iter()
        .filter(|(stem, _)| stem.len() < first.len() && !stem.contains(['{', '}']))
        .map(|(stem, token)| format!("{stem}{token}"))
        .find(|pattern| {
            valid_name_pattern(pattern)
                && names.iter().all(|name| {
                    let Some(end) = name.strip_prefix(&pattern[..pattern.len() - 3]) else {
                        return false;
                    };
                    // The number or letter a name ends with, read back: a
                    // number as it is written, a letter up to `ZZ`.
                    if pattern.ends_with("{n}") {
                        end.parse::<usize>()
                            .is_ok_and(|n| n > 0 && n.to_string() == end)
                    } else {
                        (1..=2).contains(&end.len()) && end.chars().all(|c| c.is_ascii_uppercase())
                    }
                })
        })
}

/// Whether `pattern` can name panels: it holds `{n}` or `{a}`, so every
/// panel gets a name of its own, and the names it makes are valid.
pub fn valid_name_pattern(pattern: &str) -> bool {
    let made = pattern_name(pattern, PATTERN_CHECK_NUMBER);
    (pattern.contains("{n}") || pattern.contains("{a}"))
        && !made.contains(['{', '}'])
        && valid_panel_name(&made)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "DirectorLayout"))]
pub struct Layout {
    /// The least overlap two panels that sit side by side should share, as
    /// a percentage of the panel side across their seam, 0 to 90.
    pub min_overlap_percent: u32,
    pub panels: Vec<PanelPlacement>,
    /// How the planner names a panel added from now on ([`pattern_name`]).
    /// Without one a new panel has no name and is called by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub name_pattern: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "DirectorLayoutIssueKind"))]
pub enum LayoutIssueKind {
    /// Two panels side by side share less than the minimum overlap.
    ThinOverlap,
    /// Two panels side by side leave uncovered sky between them, narrower
    /// than a panel.
    Gap,
    /// A panel shares the minimum overlap with no other panel.
    Isolated,
    /// The panels fall into groups that do not overlap one another.
    Disconnected,
}

/// Something about a layout a person should look at. None of these refuse a
/// save: a gap may be filled later, and a lone panel may be meant.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(rename = "DirectorLayoutIssue"))]
pub struct LayoutIssue {
    pub kind: LayoutIssueKind,
    /// The panels involved, by id.
    pub panels: Vec<String>,
    /// The overlap (`thin_overlap`) or the gap (`gap`) as a percentage of
    /// the panel side across the seam.
    #[serde(default, deserialize_with = "Option::deserialize")]
    #[cfg_attr(feature = "ts", ts(optional = nullable))]
    pub percent: Option<f64>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_PANEL_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `r{row}c{column}`, one-based, as a grid names its panels.
pub fn grid_cell(id: &str) -> Option<(u32, u32)> {
    let rest = id.strip_prefix('r')?;
    let (row, column) = rest.split_once('c')?;
    if row.starts_with('0') || column.starts_with('0') {
        return None;
    }
    let (row, column) = (row.parse::<u32>().ok()?, column.parse::<u32>().ok()?);
    (row >= 1 && column >= 1).then_some((row, column))
}

impl Layout {
    /// One panel on the framing's center, as a grid of one names it.
    pub fn single(min_overlap_percent: u32) -> Self {
        Self::grid(Mosaic {
            rows: 1,
            columns: 1,
            overlap_percent: min_overlap_percent,
        })
    }

    /// The panels a rows-by-columns grid makes, centered on the framing:
    /// row one at the top as the camera sees it, column one at its left
    /// (east at angle zero), stepped by the unoverlapped share of a panel.
    /// The grid's overlap becomes the layout's minimum.
    pub fn grid(mosaic: Mosaic) -> Self {
        let keep = 1.0 - f64::from(mosaic.overlap_percent) / 100.0;
        let mut panels = Vec::with_capacity((mosaic.rows * mosaic.columns) as usize);
        for row in 0..mosaic.rows {
            let y = (f64::from(mosaic.rows.saturating_sub(1)) / 2.0 - f64::from(row)) * keep;
            for column in 0..mosaic.columns {
                let x =
                    (f64::from(column) - f64::from(mosaic.columns.saturating_sub(1)) / 2.0) * keep;
                panels.push(PanelPlacement::at(
                    format!("r{}c{}", row + 1, column + 1),
                    x,
                    y,
                ));
            }
        }
        Self {
            min_overlap_percent: mosaic.overlap_percent,
            panels,
            name_pattern: None,
        }
    }

    /// The grid this layout is, when it is one: every cell of a rows-by-
    /// columns grid named as a grid names it and sitting where the grid at
    /// the minimum overlap puts it. Locks do not matter.
    pub fn as_grid(&self) -> Option<Mosaic> {
        let mut rows = 0;
        let mut columns = 0;
        for panel in &self.panels {
            let (row, column) = grid_cell(&panel.id)?;
            rows = rows.max(row);
            columns = columns.max(column);
        }
        let mosaic = Mosaic {
            rows,
            columns,
            overlap_percent: self.min_overlap_percent,
        };
        if mosaic.validate().is_err() || (rows * columns) as usize != self.panels.len() {
            return None;
        }
        let grid = Self::grid(mosaic);
        let fits = grid.panels.iter().all(|cell| {
            self.panels.iter().any(|panel| {
                // A turned panel, or one drawn as shot, is off the grid.
                panel.id == cell.id
                    && (panel.x - cell.x).abs() <= PLACE_TOLERANCE
                    && (panel.y - cell.y).abs() <= PLACE_TOLERANCE
                    && panel.angle_offset_degrees == 0.0
                    && panel.measured.is_none()
            })
        });
        fits.then_some(mosaic)
    }

    pub fn panel(&self, id: &str) -> Option<&PanelPlacement> {
        self.panels.iter().find(|panel| panel.id == id)
    }

    pub fn has_locked(&self) -> bool {
        self.panels.iter().any(|panel| panel.locked)
    }

    /// A fresh id: `p{n}`, numbered on from the panels there are, so a
    /// panel added to a 2 by 2 grid is `p5`.
    pub fn next_panel_id(&self) -> String {
        let highest = self
            .panels
            .iter()
            .filter_map(|panel| panel.id.strip_prefix('p')?.parse::<usize>().ok())
            .max()
            .unwrap_or(0);
        let mut n = highest.max(self.panels.len()) + 1;
        while self.panel(&format!("p{n}")).is_some() {
            n += 1;
        }
        format!("p{n}")
    }

    /// The structure a save needs: one to 256 panels with distinct ids and
    /// places, finite offsets, and a minimum overlap up to 90%. A panel's
    /// name and the name pattern must be valid, and no two panels may be
    /// called the same, whatever the letters' case: activation would write
    /// two targets of one name. Gaps and thin overlaps are
    /// [`Layout::issues`], not errors.
    pub fn validate(&self) -> Result<(), FramingError> {
        if self.panels.is_empty() || self.panels.len() > MAX_PANELS || self.min_overlap_percent > 90
        {
            return Err(FramingError::InvalidMosaic);
        }
        if self
            .name_pattern
            .as_deref()
            .is_some_and(|pattern| !valid_name_pattern(pattern))
        {
            return Err(FramingError::InvalidMosaic);
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut labels = std::collections::BTreeSet::new();
        for panel in &self.panels {
            if !valid_id(&panel.id) || !ids.insert(panel.id.as_str()) {
                return Err(FramingError::InvalidMosaic);
            }
            if panel
                .name
                .as_deref()
                .is_some_and(|name| !valid_panel_name(name))
                || !labels.insert(panel.label().to_lowercase())
            {
                return Err(FramingError::InvalidMosaic);
            }
            if !panel.x.is_finite()
                || !panel.y.is_finite()
                || !(-180.0..=180.0).contains(&panel.angle_offset_degrees)
            {
                return Err(FramingError::InvalidMosaic);
            }
            // Only a locked panel follows its shots.
            if let Some(measured) = &panel.measured
                && (!panel.locked || !measured.is_valid())
            {
                return Err(FramingError::InvalidMosaic);
            }
        }
        for (i, a) in self.panels.iter().enumerate() {
            for b in &self.panels[i + 1..] {
                if (a.x - b.x).abs() < SAME_PLACE && (a.y - b.y).abs() < SAME_PLACE {
                    return Err(FramingError::InvalidMosaic);
                }
            }
        }
        Ok(())
    }

    /// From the leftmost panel's left edge to the rightmost's right edge,
    /// and bottom to top, in panel sizes.
    pub fn span(&self) -> (f64, f64) {
        let Some(first) = self.panels.first() else {
            return (0.0, 0.0);
        };
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
        for panel in &self.panels[1..] {
            min_x = min_x.min(panel.x);
            max_x = max_x.max(panel.x);
            min_y = min_y.min(panel.y);
            max_y = max_y.max(panel.y);
        }
        (max_x - min_x + 1.0, max_y - min_y + 1.0)
    }

    /// Each panel's row and column for listing them in order: row one holds
    /// the panels furthest up, column one those furthest left, with places
    /// within a tenth of a panel counted as one. A grid's panels get their
    /// own cells; a free layout gets the sparse grid its panels fall on.
    pub fn cells(&self) -> Vec<(u32, u32)> {
        cells_at(&self.panels.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>())
    }

    /// Where the layout falls short of the minimum overlap rule, read from
    /// each planned panel as an unturned unit square at its place; see
    /// [`shape_issues`]. A turn needs the panel's size to draw, so a framing
    /// with a panel size reads turned panels turned, and measured panels as
    /// shot ([`super::FramingRequest::issues`]).
    pub fn issues(&self) -> Vec<LayoutIssue> {
        let shapes: Vec<PanelShape> = self
            .panels
            .iter()
            .map(|panel| PanelShape::rectangle(panel.id.clone(), [panel.x, panel.y], 1.0, 1.0))
            .collect();
        shape_issues(&shapes, self.min_overlap_percent)
    }
}

/// Rows and columns of places given in panel sizes (right, up): row one
/// furthest up, column one furthest left, within a tenth of a panel as one.
pub fn cells_at(places: &[[f64; 2]]) -> Vec<(u32, u32)> {
    let ys: Vec<f64> = places.iter().map(|p| -p[1]).collect();
    let xs: Vec<f64> = places.iter().map(|p| p[0]).collect();
    let rows = bands(&ys, 0.1);
    let columns = bands(&xs, 0.1);
    rows.into_iter().zip(columns).collect()
}

/// One-based band per value: values sorted, a new band where the next value
/// sits more than `tolerance` past the last.
fn bands(values: &[f64], tolerance: f64) -> Vec<u32> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|a, b| values[*a].total_cmp(&values[*b]));
    let mut out = vec![0; values.len()];
    let mut band = 0;
    let mut last: Option<f64> = None;
    for index in order {
        let value = values[index];
        if last.is_none_or(|last| value - last > tolerance) {
            band += 1;
        }
        last = Some(value);
        out[index] = band;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(id: &str, x: f64, y: f64) -> PanelPlacement {
        PanelPlacement::at(id, x, y)
    }

    fn layout(panels: Vec<PanelPlacement>) -> Layout {
        Layout {
            min_overlap_percent: 20,
            name_pattern: None,
            panels,
        }
    }

    fn kinds(layout: &Layout) -> Vec<(LayoutIssueKind, Vec<String>)> {
        layout
            .issues()
            .into_iter()
            .map(|issue| (issue.kind, issue.panels))
            .collect()
    }

    fn named(id: &str, x: f64, name: &str) -> PanelPlacement {
        let mut panel = place(id, x, 0.0);
        panel.name = Some(name.into());
        panel
    }

    #[test]
    fn a_panel_is_called_by_its_name_and_by_its_id_without_one() {
        assert_eq!(place("r1c2", 0.0, 0.0).label(), "r1c2");
        assert_eq!(named("r1c2", 0.0, "Core").label(), "Core");
        // A layout stored before panels had names reads as it did, and a
        // layout without names is stored as it was.
        let stored =
            r#"{"min_overlap_percent":20,"panels":[{"id":"r1c1","x":0.0,"y":0.0,"locked":false}]}"#;
        let read: Layout = serde_json::from_str(stored).unwrap();
        assert_eq!(read, Layout::single(20));
        assert_eq!(serde_json::to_string(&read).unwrap(), stored);
    }

    #[test]
    fn target_names_say_what_their_panels_are_called() {
        // As N.I.N.A.'s framing assistant names a mosaic's targets.
        let (target, panels) =
            panel_names_in(&["M31 Panel 1", "M31 Panel 2", "M31 Panel 10"]).unwrap();
        assert_eq!(target, "M31");
        assert_eq!(panels, ["Panel 1", "Panel 2", "Panel 10"]);
        assert_eq!(
            name_pattern_of(&["Panel 1", "Panel 2", "Panel 10"]).as_deref(),
            Some("Panel {n}")
        );
        // Names someone typed, and a target's name of several words.
        let (target, panels) =
            panel_names_in(&["Lantern Field Core", "Lantern Field West wing"]).unwrap();
        assert_eq!(target, "Lantern Field");
        assert_eq!(panels, ["Core", "West wing"]);
        assert_eq!(name_pattern_of(&["Core", "West wing"]), None);
        // The target's name, a space and the panel's name give the target back.
        for names in [
            vec!["M31 Panel 1", "M31 Panel 2"],
            vec!["Wide field tile A", "Wide field tile B"],
            vec!["Panel 1", "Panel 2"],
            vec!["M31 r1c1", "M31 r1c2"],
        ] {
            let (target, panels) = panel_names_in(&names).unwrap();
            for (name, panel) in names.iter().zip(&panels) {
                assert_eq!(format!("{target} {panel}"), *name);
            }
        }
        assert_eq!(panel_names_in(&["Panel 1", "Panel 2"]).unwrap().0, "Panel");
        assert_eq!(name_pattern_of(&["A", "B", "AA"]).as_deref(), Some("{a}"));
        assert_eq!(name_pattern_of(&["P1", "P2"]).as_deref(), Some("P{n}"));
        // A number written with a zero in front is not one the pattern makes.
        assert_eq!(name_pattern_of(&["P01", "P02"]), None);
        assert_eq!(name_pattern_of(&["P1", "Q2"]), None);
        assert_eq!(name_pattern_of(&["NORTH", "SOUTH"]), None);
        // Nothing shared up to a space, two targets of one name, another
        // separator, or a part no file name can hold: no panel names.
        for names in [
            vec!["M31", "M33"],
            vec!["M31 Core", "M31 Core"],
            vec!["M31 Core", "M31 core"],
            vec!["M31-P1", "M31-P2"],
            vec!["M31  Core", "M31  Halo"],
            vec!["M31 a/b", "M31 c"],
            vec!["M31 Core"],
            vec![],
        ] {
            assert_eq!(panel_names_in(&names), None, "{names:?}");
        }
    }

    #[test]
    fn a_pattern_numbers_or_letters_each_panel() {
        assert_eq!(pattern_name("Panel {n}", 3), "Panel 3");
        assert_eq!(pattern_name("{a}", 1), "A");
        assert_eq!(pattern_name("{a}", 26), "Z");
        assert_eq!(pattern_name("{a}", 27), "AA");
        assert_eq!(pattern_name("{a}", 52), "AZ");
        assert_eq!(pattern_name("{a}", 53), "BA");
        assert_eq!(pattern_name("Tile {a}-{n}", 2), "Tile B-2");
        for pattern in ["Panel {n}", "{a}", "P{n}", "{n}"] {
            assert!(valid_name_pattern(pattern), "{pattern}");
        }
        // Every panel needs a name of its own, and a name a file can hold.
        for pattern in [
            "",
            "Panel",
            "Panel {x}",
            "{n} ",
            "a/{n}",
            "{n}{",
            &format!("{}{{n}}", "x".repeat(MAX_PANEL_NAME_LEN - 3)),
        ] {
            assert!(!valid_name_pattern(pattern), "{pattern}");
        }
    }

    #[test]
    fn a_save_refuses_a_bad_name_and_two_panels_called_the_same() {
        let with = |panels: Vec<PanelPlacement>| layout(panels).validate();
        assert!(with(vec![
            named("r1c1", 0.0, "Core"),
            named("r1c2", 0.8, "East wing")
        ])
        .is_ok());
        // A name may be another panel's id once that panel has its own name.
        assert!(with(vec![named("r1c1", 0.0, "r1c2"), named("r1c2", 0.8, "r1c1")]).is_ok());
        for bad in [
            "",
            " Core",
            "Core ",
            "a/b",
            "a:b",
            "tab\there",
            &"x".repeat(MAX_PANEL_NAME_LEN + 1),
        ] {
            assert_eq!(
                with(vec![named("r1c1", 0.0, bad)]),
                Err(FramingError::InvalidMosaic),
                "{bad:?}"
            );
        }
        assert!(with(vec![named("r1c1", 0.0, &"é".repeat(MAX_PANEL_NAME_LEN))]).is_ok());
        // The same name twice, whatever the case, or a name that is the id
        // another panel goes by.
        assert_eq!(
            with(vec![named("r1c1", 0.0, "Core"), named("r1c2", 0.8, "core")]),
            Err(FramingError::InvalidMosaic)
        );
        assert_eq!(
            with(vec![named("r1c1", 0.0, "R1C2"), place("r1c2", 0.8, 0.0)]),
            Err(FramingError::InvalidMosaic)
        );
        let mut patterned = layout(vec![place("r1c1", 0.0, 0.0)]);
        patterned.name_pattern = Some("Panel {n}".into());
        assert!(patterned.validate().is_ok());
        patterned.name_pattern = Some("Panel".into());
        assert_eq!(patterned.validate(), Err(FramingError::InvalidMosaic));
    }

    #[test]
    fn a_grid_names_its_cells_and_reads_back_as_itself() {
        let mosaic = Mosaic {
            rows: 2,
            columns: 3,
            overlap_percent: 20,
        };
        let grid = Layout::grid(mosaic);
        assert_eq!(grid.panels.len(), 6);
        assert_eq!(grid.panels[0].id, "r1c1");
        // Row one is up, column one is left: east at camera angle zero.
        assert!((grid.panels[0].x + 0.8).abs() < 1e-12 && (grid.panels[0].y - 0.4).abs() < 1e-12);
        assert_eq!(grid.panels[5].id, "r2c3");
        assert_eq!(grid.as_grid(), Some(mosaic));
        assert!(grid.issues().is_empty(), "{:?}", grid.issues());
        assert_eq!(
            grid.cells(),
            vec![(1, 1), (1, 2), (1, 3), (2, 1), (2, 2), (2, 3)]
        );
        let mut moved = grid.clone();
        moved.panels[2].x += 0.01;
        assert_eq!(moved.as_grid(), None);
        let mut added = grid.clone();
        added.panels.push(place("p7", 1.6, 0.4));
        assert_eq!(added.as_grid(), None);
        assert_eq!(added.next_panel_id(), "p8");
        assert_eq!(Layout::single(15).next_panel_id(), "p2");
    }

    #[test]
    fn panels_side_by_side_at_the_minimum_are_neighbours() {
        let pair = layout(vec![place("r1c1", 0.0, 0.0), place("p2", -0.8, 0.0)]);
        assert!(pair.issues().is_empty(), "{:?}", pair.issues());
        // A diagonal step at the minimum shares a corner of the minimum both ways.
        let diagonal = layout(vec![place("r1c1", 0.0, 0.0), place("p2", 0.8, 0.8)]);
        assert!(diagonal.issues().is_empty(), "{:?}", diagonal.issues());
        // Half a panel along a brick row still sits side by side.
        let brick = layout(vec![place("r1c1", 0.0, 0.0), place("p2", 0.8, 0.5)]);
        assert!(brick.issues().is_empty(), "{:?}", brick.issues());
    }

    #[test]
    fn a_thin_overlap_a_gap_and_a_lone_panel_are_named() {
        let thin = layout(vec![place("r1c1", 0.0, 0.0), place("p2", 0.9, 0.1)]);
        let issues = thin.issues();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, LayoutIssueKind::ThinOverlap);
        assert_eq!(issues[0].percent, Some(10.0));
        let touching = layout(vec![place("r1c1", 0.0, 0.0), place("p2", 0.0, 1.0)]);
        assert_eq!(touching.issues()[0].kind, LayoutIssueKind::ThinOverlap);
        assert_eq!(touching.issues()[0].percent, Some(0.0));
        let gap = layout(vec![place("r1c1", 0.0, 0.0), place("p2", 1.25, 0.0)]);
        let issues = gap.issues();
        assert_eq!(issues[0].kind, LayoutIssueKind::Gap);
        assert_eq!(issues[0].percent, Some(25.0));
        let far = layout(vec![place("r1c1", 0.0, 0.0), place("p2", 3.0, 3.0)]);
        assert_eq!(
            kinds(&far),
            vec![
                (LayoutIssueKind::Isolated, vec!["r1c1".to_string()]),
                (LayoutIssueKind::Isolated, vec!["p2".to_string()]),
            ]
        );
    }

    #[test]
    fn a_gap_another_panel_covers_is_no_gap() {
        // Three in a row: the outer two face each other across the middle one.
        let row = layout(vec![
            place("r1c1", -0.8, 0.0),
            place("r1c2", 0.0, 0.0),
            place("r1c3", 0.8, 0.0),
        ]);
        assert!(row.issues().is_empty(), "{:?}", row.issues());
        // Take the middle away and the outer two leave a gap between them.
        let holed = layout(vec![place("r1c1", -0.8, 0.0), place("r1c3", 0.8, 0.0)]);
        assert_eq!(holed.issues()[0].kind, LayoutIssueKind::Gap);
    }

    #[test]
    fn two_islands_are_disconnected() {
        let islands = layout(vec![
            place("r1c1", 0.0, 0.0),
            place("p2", 0.8, 0.0),
            place("p3", 4.0, 0.0),
            place("p4", 4.8, 0.0),
        ]);
        assert_eq!(
            kinds(&islands),
            vec![(
                LayoutIssueKind::Disconnected,
                vec!["r1c1".to_string(), "p3".to_string()]
            )]
        );
    }

    #[test]
    fn structure_is_checked_and_issues_are_not() {
        assert!(layout(vec![]).validate().is_err());
        assert!(layout(vec![place("a", 0.0, 0.0), place("a", 1.0, 0.0)])
            .validate()
            .is_err());
        assert!(layout(vec![place("a", 0.0, 0.0), place("b", 0.0, 0.0)])
            .validate()
            .is_err());
        assert!(layout(vec![place("a b", 0.0, 0.0)]).validate().is_err());
        assert!(layout(vec![place("r1c1~3", 0.0, 0.0)]).validate().is_err());
        assert!(layout(vec![place(&"x".repeat(33), 0.0, 0.0)])
            .validate()
            .is_err());
        assert!(layout(vec![place("a", f64::NAN, 0.0)]).validate().is_err());
        let mut wide = layout(vec![place("a", 0.0, 0.0)]);
        wide.min_overlap_percent = 91;
        assert!(wide.validate().is_err());
        // A gap is a matter for the person, not a refusal.
        assert!(layout(vec![place("a", 0.0, 0.0), place("b", 5.0, 0.0)])
            .validate()
            .is_ok());
    }

    #[test]
    fn grid_ids_parse_only_as_a_grid_writes_them() {
        assert_eq!(grid_cell("r2c3"), Some((2, 3)));
        assert_eq!(grid_cell("r0c1"), None);
        assert_eq!(grid_cell("r01c1"), None);
        assert_eq!(grid_cell("p5"), None);
        assert_eq!(grid_cell("r1"), None);
    }
}
