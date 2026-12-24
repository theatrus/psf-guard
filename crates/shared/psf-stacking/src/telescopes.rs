//! Which telescope and camera light frames were taken with, and which of a
//! mosaic's panels one telescope can stack onto one canvas.
//!
//! A filter's lights from several telescopes are stacked telescope by
//! telescope and then fused ([`crate::fuse`]). For a mosaic, one
//! telescope's panels that overlap make one stack. Panels that do not
//! touch, as when they were divided between telescopes, make a stack for
//! each group of panels that do.

use crate::frame_headers::FrameMeta;

/// Whether two names are the same, whatever their letters' case.
fn same_name(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// How far two focal lengths may differ and still be one telescope's: a
/// profile's focal length is often corrected by a few millimetres between
/// nights.
pub const SAME_FOCAL_LENGTH: f64 = 0.05;

/// The telescope and camera some of a filter's lights were taken with, as
/// far as their headers say.
#[derive(Debug, Clone, PartialEq)]
pub struct Instrument {
    telescope: Option<String>,
    camera: Option<String>,
    focal_length_mm: Option<f64>,
    /// The frames' width and height in pixels.
    size: (Option<i64>, Option<i64>),
    binning: (Option<i64>, Option<i64>),
    one_shot_color: bool,
}

impl Instrument {
    pub fn of(light: &FrameMeta) -> Self {
        let named = |name: &Option<String>| {
            name.as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
        };
        Self {
            telescope: named(&light.telescope),
            camera: named(&light.camera),
            focal_length_mm: light
                .focal_length_mm
                .filter(|focal| focal.is_finite() && *focal > 0.0),
            size: (light.width, light.height),
            binning: (light.binning_x, light.binning_y),
            one_shot_color: light.bayer_pattern.is_some(),
        }
    }

    /// Whether a light of `other` may be one of this instrument's: nothing
    /// both headers record differs. A header without a telescope, a camera
    /// or a focal length matches any, so one night's missing header does
    /// not make a second telescope.
    pub fn takes(&self, other: &Self) -> bool {
        let names = |left: &Option<String>, right: &Option<String>| match (left, right) {
            (Some(left), Some(right)) => same_name(left, right),
            _ => true,
        };
        let focal = match (self.focal_length_mm, other.focal_length_mm) {
            (Some(left), Some(right)) => {
                (left - right).abs() <= SAME_FOCAL_LENGTH * left.max(right)
            }
            _ => true,
        };
        self.size == other.size
            && self.binning == other.binning
            && self.one_shot_color == other.one_shot_color
            && names(&self.telescope, &other.telescope)
            && names(&self.camera, &other.camera)
            && focal
    }

    /// What `other`'s header records that this one's did not.
    fn learn(&mut self, other: &Self) {
        self.telescope = self.telescope.take().or_else(|| other.telescope.clone());
        self.camera = self.camera.take().or_else(|| other.camera.clone());
        self.focal_length_mm = self.focal_length_mm.or(other.focal_length_mm);
    }

    /// The instrument as part of a file name, the same from one run to the
    /// next whatever other instruments the filter has.
    fn file_part(&self) -> String {
        let number = |value: Option<i64>| value.map_or(String::new(), |value| value.to_string());
        let name = format!(
            "{}_{}_{}x{}_bin{}_f{}",
            self.telescope.as_deref().unwrap_or(""),
            self.camera.as_deref().unwrap_or(""),
            number(self.size.0),
            number(self.size.1),
            number(self.binning.0),
            self.focal_length_mm
                .map_or(String::new(), |focal| format!("{focal:.0}")),
        );
        let name: String = name
            .chars()
            .map(|letter| {
                if letter.is_whitespace() || letter == '.' {
                    '-'
                } else {
                    letter
                }
            })
            .collect();
        crate::hosted::sanitize_component(&name)
    }

    /// The descriptions a person may know the instrument by, the shortest
    /// first: its telescope, its camera, both, and both with what else
    /// tells two apart.
    fn descriptions(&self) -> [Option<String>; 4] {
        let both = match (&self.telescope, &self.camera) {
            (Some(telescope), Some(camera)) => Some(format!("{telescope} with {camera}")),
            _ => None,
        };
        let known = both
            .clone()
            .or_else(|| self.telescope.clone())
            .or_else(|| self.camera.clone());
        let mut detail = Vec::new();
        if let Some(focal) = self.focal_length_mm {
            detail.push(format!("{focal:.0} mm"));
        }
        if let (Some(width), Some(height)) = self.size {
            detail.push(format!("{width} × {height} pixels"));
        }
        if let (Some(binning), _) = self.binning
            && binning > 1
        {
            detail.push(format!("binned {binning} × {binning}"));
        }
        let detailed = (!detail.is_empty()).then(|| match known {
            Some(known) => format!("{known}, {}", detail.join(", ")),
            None => capitalized(&detail.join(", ")),
        });
        [self.telescope.clone(), self.camera.clone(), both, detailed]
    }
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// The lights of one telescope and camera among a filter's lights.
#[derive(Debug, Clone)]
pub struct InstrumentLights<'a> {
    /// What a person calls the instrument, different for each of a
    /// filter's instruments.
    pub label: String,
    /// The instrument in the names of its stack's files.
    pub file_part: String,
    pub lights: Vec<&'a FrameMeta>,
}

/// A filter's `lights` sorted by the telescope and camera they were taken
/// with, the one with the most lights first. One entry when every light is
/// from one instrument.
pub fn instruments<'a>(lights: &[&'a FrameMeta]) -> Vec<InstrumentLights<'a>> {
    let mut found: Vec<(Instrument, Vec<&'a FrameMeta>)> = Vec::new();
    for &light in lights {
        let of = Instrument::of(light);
        match found.iter_mut().find(|(known, _)| known.takes(&of)) {
            Some((known, lights)) => {
                known.learn(&of);
                lights.push(light);
            }
            None => found.push((of, vec![light])),
        }
    }
    found.sort_by_key(|(_, lights)| std::cmp::Reverse(lights.len()));
    // The shortest description that tells every instrument from the others.
    let described: Vec<[Option<String>; 4]> = found
        .iter()
        .map(|(instrument, _)| instrument.descriptions())
        .collect();
    let level = (0..4).find(|&level| {
        let labels: Vec<&String> = described
            .iter()
            .filter_map(|descriptions| descriptions[level].as_ref())
            .collect();
        labels.len() == described.len()
            && labels
                .iter()
                .enumerate()
                .all(|(at, label)| !labels[..at].iter().any(|known| same_name(known, label)))
    });
    found
        .into_iter()
        .enumerate()
        .map(|(at, (instrument, lights))| InstrumentLights {
            label: match level {
                Some(level) => described[at][level]
                    .clone()
                    .expect("every one is described"),
                None => format!("Telescope {}", at + 1),
            },
            file_part: instrument.file_part(),
            lights,
        })
        .collect()
}

/// One panel of a mosaic as one telescope's frame shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PanelField {
    /// The middle of the frame, right ascension and declination in degrees.
    pub center: Option<(f64, f64)>,
    /// The frame's width and height in degrees.
    pub size: Option<(f64, f64)>,
}

/// Whether two panels overlap, as far as their middles and sizes say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
    Yes,
    No,
    /// It depends on how the frames are turned on the sky.
    DependsOnAngle,
}

/// How much of a frame's side two panels share at least when they overlap.
/// Seiza's mosaic registers a panel that shares 5% of its area.
const LEAST_OVERLAP: f64 = 0.06;

impl PanelField {
    /// Whether this panel and `other` overlap. Panels whose place or size
    /// is not known are taken to, as a mosaic's panels do.
    pub fn overlaps(&self, other: &Self) -> Overlap {
        let (Some(left), Some(right), Some(size), Some(other_size)) =
            (self.center, other.center, self.size, other.size)
        else {
            return Overlap::Yes;
        };
        let apart = separation(left, right);
        let mean = |a: f64, b: f64| (a + b) / 2.0 * (1.0 - LEAST_OVERLAP);
        let (width, height) = (mean(size.0, other_size.0), mean(size.1, other_size.1));
        if apart <= width.min(height) {
            Overlap::Yes
        } else if apart >= width.hypot(height) {
            Overlap::No
        } else {
            Overlap::DependsOnAngle
        }
    }
}

/// The angle between two directions on the sky, in degrees.
fn separation(left: (f64, f64), right: (f64, f64)) -> f64 {
    let ((ra, dec), (other_ra, other_dec)) = (
        (left.0.to_radians(), left.1.to_radians()),
        (right.0.to_radians(), right.1.to_radians()),
    );
    let half = |angle: f64| (angle / 2.0).sin().powi(2);
    let across = half(other_dec - dec) + dec.cos() * other_dec.cos() * half(other_ra - ra);
    (2.0 * across.sqrt().min(1.0).asin()).to_degrees()
}

/// The first `panels` panels sorted into groups that hang together: each
/// panel of a group overlaps another of it, and none overlaps a panel of
/// another group. Groups are in the order of their first panels.
pub fn joined_panels(
    panels: usize,
    mut overlap: impl FnMut(usize, usize) -> bool,
) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..panels).collect();
    for left in 0..panels {
        for right in left + 1..panels {
            let (from, to) = (group[right], group[left]);
            // Panels already in one group need no other link.
            if from != to && overlap(left, right) {
                let (from, to) = (from.max(to), from.min(to));
                for at in &mut group {
                    if *at == from {
                        *at = to;
                    }
                }
            }
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for first in 0..panels {
        let members: Vec<usize> = (0..panels).filter(|&panel| group[panel] == first).collect();
        if !members.is_empty() {
            groups.push(members);
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_filter_s_lights_are_sorted_by_the_telescope_and_camera_they_were_taken_with() {
        let light =
            |path: &str, telescope: Option<&str>, camera: Option<&str>, width: i64| FrameMeta {
                path: PathBuf::from(path),
                telescope: telescope.map(str::to_string),
                camera: camera.map(str::to_string),
                width: Some(width),
                height: Some(4000),
                ..FrameMeta::default()
            };
        let lights = [
            light("a1", Some("Refractor"), Some("Mono 26"), 6000),
            light("b1", Some("Reflector"), Some("Mono 26"), 6000),
            light("a2", Some("refractor "), Some("Mono 26"), 6000),
            // A night whose header names no telescope is the first
            // telescope's that the rest of its header fits.
            light("a3", None, Some("Mono 26"), 6000),
            light("b2", Some("Reflector"), None, 6000),
        ];
        let refs: Vec<&FrameMeta> = lights.iter().collect();
        let found = instruments(&refs);
        let paths = |part: &InstrumentLights| -> Vec<String> {
            part.lights
                .iter()
                .map(|light| light.path.display().to_string())
                .collect()
        };
        assert_eq!(found.len(), 2);
        // The telescope with the most lights is first, and each is called
        // by the telescope's name, which tells the two apart.
        assert_eq!(found[0].label, "Refractor");
        assert_eq!(paths(&found[0]), ["a1", "a2", "a3"]);
        assert_eq!(found[1].label, "Reflector");
        assert_eq!(paths(&found[1]), ["b1", "b2"]);
        assert_eq!(found[0].file_part, "Refractor_Mono-26_6000x4000_bin_f");
        assert_ne!(found[0].file_part, found[1].file_part);

        // One telescope with two cameras is told apart by the camera, and
        // one camera at two focal lengths by the focal length.
        let cameras = [
            light("a", Some("Refractor"), Some("Mono 26"), 6000),
            light("b", Some("Refractor"), Some("Color 20"), 5000),
        ];
        let found = instruments(&cameras.iter().collect::<Vec<_>>());
        assert_eq!(
            found
                .iter()
                .map(|part| part.label.as_str())
                .collect::<Vec<_>>(),
            ["Mono 26", "Color 20"]
        );
        let focal = |path: &str, focal: f64| FrameMeta {
            focal_length_mm: Some(focal),
            ..light(path, Some("Scope"), Some("Camera"), 6000)
        };
        let reduced = [focal("a", 530.0), focal("b", 2000.0), focal("c", 533.0)];
        let found = instruments(&reduced.iter().collect::<Vec<_>>());
        assert_eq!(
            found
                .iter()
                .map(|part| part.label.as_str())
                .collect::<Vec<_>>(),
            [
                "Scope with Camera, 530 mm, 6000 × 4000 pixels",
                "Scope with Camera, 2000 mm, 6000 × 4000 pixels"
            ]
        );
        assert_eq!(paths(&found[0]), ["a", "c"]);
        // Lights of one telescope are one group.
        assert_eq!(instruments(&refs[..1]).len(), 1);
    }

    #[test]
    fn panels_overlap_by_their_places_and_sizes() {
        let panel = |ra: f64, dec: f64| PanelField {
            center: Some((ra, dec)),
            size: Some((3.0, 2.0)),
        };
        let at = panel(83.0, 0.0);
        assert_eq!(at.overlaps(&panel(84.7, 0.0)), Overlap::Yes);
        // Side by side along the frame's width, or apart along its height.
        assert_eq!(at.overlaps(&panel(85.6, 0.0)), Overlap::DependsOnAngle);
        assert_eq!(at.overlaps(&panel(86.6, 0.0)), Overlap::No);
        // Right ascension is narrower near the pole, and wraps at 0 hours.
        assert_eq!(panel(359.0, 60.0).overlaps(&panel(2.0, 60.0)), Overlap::Yes);
        assert_eq!(at.overlaps(&PanelField::default()), Overlap::Yes);
    }

    #[test]
    fn panels_that_do_not_touch_make_groups_of_their_own() {
        // Four panels in a row: 0 and 1 touch, and 2 and 3.
        let row = |left: usize, right: usize| matches!((left, right), (0, 1) | (2, 3));
        assert_eq!(joined_panels(4, row), [vec![0, 1], vec![2, 3]]);
        // A chain is one group, in whatever order its links are found.
        let chain = |left: usize, right: usize| matches!((left, right), (0, 3) | (1, 2) | (2, 3));
        assert_eq!(joined_panels(4, chain), [vec![0, 1, 2, 3]]);
        assert_eq!(joined_panels(3, |_, _| false), [vec![0], vec![1], vec![2]]);
        assert!(joined_panels(0, |_, _| true).is_empty());
    }
}
