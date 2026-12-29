//! A stacking workspace: light frames and calibration frames from folders a
//! person chose, stacked into one stack per filter, with no catalog for the
//! person to manage.
//!
//! PSF Studio starts a picture from one. The frames are sorted by their
//! headers, the calibration frames are matched to the lights and built into
//! masters, and each filter's lights are integrated, all by the code PSF
//! Guard's server stacks with: [`crate::calibration`] and
//! [`crate::stacking::integrate`]. Nothing is graded, and no frame is moved
//! or changed.
//!
//! A workspace is a folder:
//!
//! - `workspace.json`: what the person chose, a [`Request`];
//! - `index.sqlite`: the frames found there, in PSF Guard's calibration
//!   schema, with a table that gives each light a number that stays the same
//!   from one run to the next;
//! - `masters/`: the calibration masters built for the lights;
//! - `stacks/`: one stack per filter, named for the target and the filter;
//! - `work/`: each stack's checkpoint and a record of what it was built
//!   from, so a later run adds new frames to a stack instead of stacking
//!   every frame again;
//! - `work/parts/`: for a filter whose lights are from more than one
//!   telescope or camera, each one's stack, which the filter's stack is
//!   fused from ([`crate::fuse`]);
//! - `canvas.json`: for lights from more than one telescope, the part of
//!   the sky and the pixels every filter is placed on;
//! - `stacks/placed/`: the stacks of filters with one telescope's lights,
//!   placed on that canvas.
//!
//! [`Workspace::run`] is both the first build and every later one: it reads
//! the folders again and builds only the stacks whose frames or calibration
//! changed.

use crate::calibration::{AppliedCalibration, CalibrationKind, CalibrationMode};
use crate::concurrency::Stop;
use crate::frame_headers::FrameMeta;
use crate::fuse::{Canvas, Cover, SharedCanvas, StackPart};
use crate::stacking::integrate::{self, ChannelEvents, RestoredFrames};
use crate::stacking::{
    channel, execution, reference, snr, source_fingerprint, FinalPassProgress, PreparedFrame,
    PreparedGroup, StackFrameDecision, StackGpu, StackMethod, StackScoringSettings,
    StackSkyOrientation,
};
use crate::telescopes::{
    direction, instruments, mean_pointing, mosaic_hint, mosaic_pieces, panel_field, pointing_hint,
    InstrumentLights, Overlap, PanelField, Piece, Telescopes, JOINED_SHARE, SAME_FOCAL_LENGTH,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The name the checkpoints are filed under, where the server has a
/// database's slug.
const INDEX_NAME: &str = "workspace";
/// A workspace stacks one target.
const TARGET_ID: i32 = 1;
/// How often the progress line moves while frames are stacked.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(1);

mod labels;
pub use labels::{FilterCorrection, SolvedPanels};

/// What a person chose to stack: `workspace.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Folders and files with the target's lights and the calibration
    /// frames. Folders are read with the folders inside them.
    pub inputs: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corrections: Vec<FilterCorrection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solved_panels: Option<SolvedPanels>,
    /// The OBJECT header of the lights to stack. `None` stacks the only
    /// target the inputs have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default)]
    pub calibration: CalibrationMode,
    /// Filters of the target that are not stacked, by their FILTER header.
    /// [`NO_FILTER`] is the lights without one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leave_out: Vec<String>,
    /// The OBJECT headers of the targets that are the panels of one
    /// mosaic. Each filter's lights of every panel are stacked onto one
    /// canvas. Empty stacks `target` alone. For a mosaic, `target` is the
    /// picture's name, or `None` for [`mosaic_name`] of the panels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<String>,
    /// The panel a mosaic's canvas is laid out around, by its OBJECT
    /// header: that panel anchors the canvas's projection, so the panels
    /// far from it are the ones stretched most. A run chooses it
    /// ([`central_panel`]) when it builds the mosaic's first stack and
    /// keeps it for every later stack, so all of a picture's stacks are
    /// laid out alike. `None` is the first of `panels`: a mosaic with
    /// fewer than three panels, one whose lights do not record where the
    /// telescope pointed, and one stacked before a run chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// How each filter's lights are chosen and integrated.
    #[serde(default, skip_serializing_if = "StackingChoices::is_default")]
    pub stacking: StackingChoices,
}

/// How a workspace's stacks are made: the stacking method, and which lights
/// frame selection leaves out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StackingChoices {
    pub method: StackMethod,
    /// `None` stacks every light that registers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<FrameSelection>,
    /// What a run does with a filter's lights from more than one telescope
    /// or camera.
    pub telescopes: Telescopes,
    /// The part of the sky the stacks cover when the lights are from more
    /// than one telescope. A mosaic covers all of it, whatever this is
    /// ([`Request::cover`]).
    pub cover: Cover,
}

impl StackingChoices {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Refuse a method or limits Seiza cannot use.
    pub fn validate(&self) -> Result<(), String> {
        self.method.validate()?;
        if let Some(selection) = self.selection {
            selection
                .options()
                .validate()
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// The limits Seiza's frame selection leaves a light out by. Each is
/// relative to the filter's own lights, so a hazy night is not judged
/// against a clear one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameSelection {
    /// A light whose star signal over the sky is below this share of the
    /// median light's is left out: cloud, haze, or stars spread so far
    /// their light barely rises above the sky. 0 to 1.
    pub minimum_relative_signal: f32,
    /// A light with fewer stars than this share of the median light's is
    /// left out: cloud over part of the frame. 0 to 1.
    pub minimum_relative_stars: f32,
    /// A light whose stars are elongated more than this many robust spreads
    /// above the median light's is left out: wind, guiding or trailing.
    pub elongation_sigma: f32,
    /// A light whose stars are spread over more than this many robust
    /// spreads above the median light's area is left out: lost focus or a
    /// burst of poor seeing.
    pub star_size_sigma: f32,
}

impl Default for FrameSelection {
    /// Seiza's defaults.
    fn default() -> Self {
        let options = seiza_stacking::FrameSelectionOptions::default();
        Self {
            minimum_relative_signal: options.minimum_relative_score,
            minimum_relative_stars: options.minimum_relative_stars,
            elongation_sigma: options.eccentricity_sigma,
            star_size_sigma: options.psf_area_sigma,
        }
    }
}

impl FrameSelection {
    pub fn options(&self) -> seiza_stacking::FrameSelectionOptions {
        seiza_stacking::FrameSelectionOptions {
            minimum_relative_score: self.minimum_relative_signal,
            minimum_relative_stars: self.minimum_relative_stars,
            eccentricity_sigma: self.elongation_sigma,
            psf_area_sigma: self.star_size_sigma,
            ..seiza_stacking::FrameSelectionOptions::default()
        }
    }

    /// Frame selection's levels: off, and three sets of limits. Standard is
    /// Seiza's.
    pub fn levels() -> [(&'static str, Option<Self>); 4] {
        let limits = |share: f32, sigma: f32| Self {
            minimum_relative_signal: share,
            minimum_relative_stars: share,
            elongation_sigma: sigma,
            star_size_sigma: sigma,
        };
        [
            ("Off", None),
            ("Lenient", Some(limits(0.3, 4.0))),
            ("Standard", Some(Self::default())),
            ("Strict", Some(limits(0.7, 2.0))),
        ]
    }
}

impl StackingChoices {
    /// How a workspace's stacking is chosen, for PSF Studio: the method's
    /// presets, sections and groups, then frame selection's level and its
    /// limits, which collapse under [`SELECTION_LIMITS`]. Paths are into a
    /// [`StackingChoices`]; the presets set its method.
    pub fn choice_list() -> crate::choices::ChoiceList {
        use crate::choices::{
            json, with_recommended, ChoiceGroup, ChoiceList, ChoiceOption, ChoiceSection,
            Condition, Control, Setting,
        };
        let method = crate::stacking::method_choices();
        let mut groups: Vec<ChoiceGroup> = method
            .groups
            .into_iter()
            .map(|group| group.under("method"))
            .collect();
        let default = json(&Self::default());
        let options = |options: Vec<ChoiceOption>| Control::Options {
            options: with_recommended(&default, options),
        };
        let option = |label: &str, help: String, sets: Vec<Setting>| ChoiceOption {
            label: label.to_string(),
            help,
            sets,
            recommended: false,
        };
        let level_help = |label: &str| match label {
            "Off" => "Every light that registers is stacked.".to_string(),
            "Lenient" => {
                "Leaves out only lights far worse than the filter's median light.".to_string()
            }
            "Standard" => "Seiza's limits.".to_string(),
            _ => {
                "Leaves out lights only a little worse than the filter's median light.".to_string()
            }
        };
        groups.push(ChoiceGroup {
            key: "selection".into(),
            legend: "Frame selection".into(),
            help: Some(format!(
                "Leaves out lights with few stars, faint stars, or elongated or spread-out stars, compared with the other lights of the filter, or of the panel in a mosaic. A filter with fewer than {SELECTION_MINIMUM_LIGHTS} measured lights keeps all of them. Setup lists each light left out and why."
            )),
            applies_when: None,
            needs_grades: false,
            section: None,
            short: None,
            control: options(
                FrameSelection::levels()
                    .into_iter()
                    .map(|(label, level)| {
                        option(label, level_help(label), vec![Setting::new("selection", level)])
                    })
                    .collect(),
            ),
        });
        let selected = Some(Condition {
            path: "selection".into(),
            equals: None,
        });
        let limit = |key: &str, legend: &str, help: &str, values: &[(&str, f32)]| ChoiceGroup {
            key: format!("selection.{key}"),
            legend: legend.into(),
            help: Some(help.into()),
            applies_when: selected.clone(),
            needs_grades: false,
            section: Some(SELECTION_LIMITS.into()),
            short: None,
            control: Control::Options {
                options: values
                    .iter()
                    .map(|&(label, value)| {
                        option(
                            label,
                            String::new(),
                            vec![Setting::new(format!("selection.{key}"), value)],
                        )
                    })
                    .collect(),
            },
        };
        let shares = [("30%", 0.3), ("50%", 0.5), ("70%", 0.7)];
        let sigmas = [("2σ", 2.0), ("3σ", 3.0), ("4σ", 4.0)];
        groups.extend([
            limit(
                "minimum_relative_stars",
                "Fewest stars",
                "Leaves out a light with fewer stars than this share of the median light's: cloud over part of the frame.",
                &shares,
            ),
            limit(
                "minimum_relative_signal",
                "Star signal",
                "Leaves out a light whose stars stand out from the sky less than this share of the median light's: haze, cloud or lost focus.",
                &shares,
            ),
            limit(
                "elongation_sigma",
                "Elongation",
                "Leaves out a light whose stars are this many robust spreads more elongated than the median light's: wind, guiding or trailing.",
                &sigmas,
            ),
            limit(
                "star_size_sigma",
                "Star size",
                "Leaves out a light whose stars are this many robust spreads larger than the median light's: lost focus or poor seeing.",
                &sigmas,
            ),
        ]);
        groups.extend(crate::telescopes::choices(
            &default,
            "What a picture from several telescopes covers. Every filter is placed on the same pixels. A mosaic covers all of its panels, whichever you choose. A color picture is cropped to the sky that all of its filters cover; to show more, choose Whole for the final picture's crop. The picture keeps its frame when you add lights later. Changing this for a picture you have edited moves its crop and masks off their places.",
        ));
        let mut sections = method.sections;
        sections.push(ChoiceSection {
            key: SELECTION_LIMITS.into(),
            legend: "Selection limits".into(),
            follows: Some("selection".into()),
        });
        ChoiceList {
            presets: method.presets,
            presets_at: Some("method".into()),
            sections,
            groups,
        }
    }
}

/// The section frame selection's limits collapse under. The selection
/// levels stand for them: it opens by itself while the limits are no level's.
pub const SELECTION_LIMITS: &str = "selection_limits";

/// A name for the mosaic of `panels`: what the panels' names begin with,
/// without a last word that counts panels, so `M31 Panel 1` and `M31 Panel
/// 2` make `M31`. Panels with nothing in common make `Mosaic`.
pub fn mosaic_name(panels: &[String]) -> String {
    let mut names = panels.iter().map(|panel| panel.trim());
    let Some(first) = names.next() else {
        return "Mosaic".to_string();
    };
    let mut shared = first.chars().count();
    for name in names {
        shared = first
            .chars()
            .zip(name.chars())
            .take(shared)
            .take_while(|(left, right)| left.to_lowercase().eq(right.to_lowercase()))
            .count();
    }
    let separators = |letter: char| letter.is_whitespace() || "-_.,#".contains(letter);
    let mut name: String = first.chars().take(shared).collect();
    // What is shared ends with a word: `M42` and `M43` share no word, and
    // `M31 p1` and `M31 p2` share `M31`.
    let mid_word = !name.ends_with(separators)
        && panels.iter().any(|panel| {
            panel
                .trim()
                .chars()
                .nth(shared)
                .is_some_and(|next| !separators(next))
        });
    if mid_word {
        name.truncate(name.rfind(separators).unwrap_or(0));
    }
    name.truncate(name.trim_end_matches(separators).len());
    // `M31 Panel 1` and `M31 Panel 2` share `M31 Panel`.
    let lowered = name.to_lowercase();
    for word in ["panel", "pane", "p"] {
        if let Some(before) = lowered.strip_suffix(word)
            && before.ends_with(separators)
        {
            name.truncate(before.trim_end_matches(separators).len());
            break;
        }
    }
    if name.is_empty() {
        "Mosaic".to_string()
    } else {
        name
    }
}

/// Which of a mosaic's panels is nearest the middle of them all, by its
/// place in `pointings`: each panel's right ascension and declination in
/// degrees. A canvas laid out around that panel stretches the panels at
/// the far edges least.
///
/// The first of the panels within 5% of the nearest one's distance is
/// chosen, so panels that are equally central keep their order. `None`
/// for fewer than three panels, where neither is nearer the middle, and
/// when a panel's pointing is not known.
pub fn central_panel(pointings: &[Option<(f64, f64)>]) -> Option<usize> {
    if pointings.len() < 3 {
        return None;
    }
    let directions: Vec<[f64; 3]> = pointings
        .iter()
        .map(|pointing| pointing.map(|(ra, dec)| direction(ra, dec)))
        .collect::<Option<_>>()?;
    // The mean of the directions, which is right for a field that crosses
    // zero hours of right ascension too.
    let mut middle = [0.0_f64; 3];
    for direction in &directions {
        for (sum, part) in middle.iter_mut().zip(direction) {
            *sum += part;
        }
    }
    let length = middle.iter().map(|part| part * part).sum::<f64>().sqrt();
    if length < 1e-10 {
        return None;
    }
    let distances: Vec<f64> = directions
        .iter()
        .map(|direction| {
            let along: f64 = direction.iter().zip(&middle).map(|(a, b)| a * b).sum();
            (along / length).clamp(-1.0, 1.0).acos()
        })
        .collect();
    let nearest = distances.iter().copied().fold(f64::INFINITY, f64::min);
    distances
        .iter()
        .position(|distance| *distance <= nearest * 1.05)
}

/// What lights without a FILTER header are called in
/// [`Request::leave_out`] and in a run's progress.
pub const NO_FILTER: &str = "No filter";

impl Request {
    /// Whether the request stacks several targets as the panels of one
    /// mosaic.
    pub fn is_mosaic(&self) -> bool {
        !self.panels.is_empty()
    }

    /// The panel `target` is, counted from 1 in the order the request
    /// lists its panels: the number the stack tells a mosaic's panels
    /// apart by. `None` for a target that is no panel of the request.
    pub fn panel_number(&self, target: &str) -> Option<i32> {
        self.panels
            .iter()
            .position(|panel| same_name(panel.trim(), target.trim()))
            .map(|at| at as i32 + 1)
    }

    /// The part of the sky a picture from several telescopes covers. A
    /// mosaic covers all of its panels: one telescope's frame can be a few
    /// of them.
    pub fn cover(&self) -> Cover {
        match self.is_mosaic() {
            true => Cover::AllSky,
            false => self.stacking.cover,
        }
    }

    /// Whether `other` is a mosaic of the same panels, in any order and
    /// whatever their letters' case.
    fn same_panels(&self, other: &Request) -> bool {
        self.is_mosaic() && self.panel_names() == other.panel_names()
    }

    /// The panels' names in lower case and in order, the same for a mosaic
    /// of the same panels however they are listed.
    fn panel_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .panels
            .iter()
            .map(|panel| panel.trim().to_lowercase())
            .collect();
        names.sort();
        names
    }

    /// Whether the request leaves `channel` out of the picture.
    pub fn leaves_out(&self, channel: &ChannelSummary) -> bool {
        let label = channel.filter.as_deref().unwrap_or(NO_FILTER);
        self.leave_out
            .iter()
            .any(|left_out| same_name(left_out.trim(), label))
    }
}

/// The frames found in a request's inputs, sorted by their headers.
#[derive(Debug, Default)]
pub struct Scan {
    pub lights: Vec<FrameMeta>,
    pub calibration: Vec<FrameMeta>,
    /// Frame files whose header could not be read.
    pub unreadable: Vec<PathBuf>,
    /// Frame files that are neither a light nor a calibration frame, such
    /// as a stack.
    pub other: usize,
    /// Whether the lights are stacked images. Inputs with stacked images
    /// and no light frames have their stacked images stacked: they are
    /// the panels of a mosaic, or several stacks of one field.
    pub stacked_lights: bool,
    /// The stacked images among `other` that were left out because the
    /// inputs also have light frames.
    pub stacks_set_aside: usize,
    /// Frame files in folders named for rejects, which are not read: a
    /// person, N.I.N.A. or PSF Guard set those frames aside.
    pub set_aside: usize,
    /// For each frame file, which of the inputs it was found in, by the
    /// input's place in the list. A file in two inputs counts for the
    /// first.
    found_in: HashMap<PathBuf, usize>,
    /// The frame files the inputs had when they were read.
    pub seen: InputsSeen,
}

/// The frame files of a request's inputs at one moment: how many, and a
/// digest of their paths, sizes and times. Two that are equal had the same
/// files, so a run would read what the earlier one read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputsSeen {
    /// Frame files, without those in folders named for rejects.
    pub files: usize,
    pub digest: String,
    /// The inputs that are not on this computer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<PathBuf>,
}

/// The frame files `inputs` have now. No header is read.
pub fn inputs_seen(inputs: &[PathBuf], stop: &Stop) -> InputsSeen {
    let (files, _) = frame_files(inputs, stop);
    let files: Vec<PathBuf> = files.into_iter().map(|(file, _)| file).collect();
    seen_of(inputs, &files)
}

fn seen_of(inputs: &[PathBuf], files: &[PathBuf]) -> InputsSeen {
    let mut digest = Sha256::new();
    for file in files {
        let (size, changed) = std::fs::metadata(file)
            .map(|metadata| {
                let changed = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |since| since.as_nanos());
                (metadata.len(), changed)
            })
            .unwrap_or_default();
        digest.update(file.as_os_str().as_encoded_bytes());
        digest.update(format!("|{size}|{changed}\n").as_bytes());
    }
    InputsSeen {
        files: files.len(),
        digest: hex(&digest.finalize()),
        missing: inputs
            .iter()
            .filter(|input| !input.exists())
            .cloned()
            .collect(),
    }
}

/// One target's lights in a scan.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TargetSummary {
    /// The OBJECT header, or an empty name for lights without one.
    pub name: String,
    pub channels: Vec<ChannelSummary>,
}

impl TargetSummary {
    /// The lights of a mosaic's `panels` as one target named `name`: each
    /// filter with the lights of every panel.
    pub fn of_panels(name: String, panels: &[&TargetSummary]) -> Self {
        let mut channels: Vec<ChannelSummary> = Vec::new();
        for channel in panels.iter().flat_map(|panel| &panel.channels) {
            let same = |known: &ChannelSummary| match (&known.filter, &channel.filter) {
                (Some(left), Some(right)) => same_name(left, right),
                (None, None) => true,
                _ => false,
            };
            match channels.iter_mut().find(|known| same(known)) {
                Some(known) => {
                    known.frames += channel.frames;
                    for telescope in &channel.telescopes {
                        if !known.telescopes.contains(telescope) {
                            known.telescopes.push(telescope.clone());
                        }
                    }
                    known.exposure_seconds += channel.exposure_seconds;
                    known.one_shot_color |= channel.one_shot_color;
                    known.matched = match (known.matched, channel.matched) {
                        (Some(left), Some(right)) => Some(MatchedLights {
                            bias: left.bias + right.bias,
                            dark: left.dark + right.dark,
                            dark_flat: left.dark_flat + right.dark_flat,
                            flat: left.flat + right.flat,
                        }),
                        _ => None,
                    };
                }
                None => channels.push(channel.clone()),
            }
        }
        channels.sort_by_key(|channel| channel.filter.as_deref().map(str::to_lowercase));
        Self { name, channels }
    }

    pub fn frames(&self) -> usize {
        self.channels.iter().map(|channel| channel.frames).sum()
    }

    pub fn exposure_seconds(&self) -> f64 {
        self.channels
            .iter()
            .map(|channel| channel.exposure_seconds)
            .sum()
    }
}

/// One filter's lights of a target.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChannelSummary {
    /// The FILTER header, or `None` for lights without one.
    pub filter: Option<String>,
    pub frames: usize,
    pub exposure_seconds: f64,
    /// Whether the lights are from a one-shot-color camera.
    pub one_shot_color: bool,
    /// The lights the scan's calibration frames match, from
    /// [`Scan::match_calibration`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched: Option<MatchedLights>,
    /// The telescopes and cameras the lights were taken with, each with
    /// the same name for every filter and target of the scan. A run stacks
    /// each one's lights on their own and fuses the stacks
    /// ([`Telescopes::Fuse`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub telescopes: Vec<String>,
}

/// How many of a filter's lights have calibration frames of each kind that
/// match them by their headers. A run calibrates with these frames unless
/// a master cannot be built from them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct MatchedLights {
    pub bias: usize,
    pub dark: usize,
    pub dark_flat: usize,
    pub flat: usize,
}

/// How many calibration frames of each kind a scan found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct CalibrationCounts {
    pub bias: usize,
    pub dark: usize,
    pub dark_flat: usize,
    pub flat: usize,
}

impl CalibrationCounts {
    pub fn total(&self) -> usize {
        self.bias + self.dark + self.dark_flat + self.flat
    }
}

/// A light's target as the scan groups it: its OBJECT header, trimmed.
fn target_name(light: &FrameMeta) -> String {
    light
        .object
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// A light's filter as the scan groups it: its FILTER header, trimmed.
fn filter_name(light: &FrameMeta) -> Option<String> {
    light
        .filter
        .as_deref()
        .map(str::trim)
        .filter(|filter| !filter.is_empty())
        .map(str::to_string)
}

/// Two names are one target, or one filter, whatever their letters' case.
fn same_name(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// Two lights' filters are one: the same name, or both without one.
fn same_filter(left: &Option<String>, right: &Option<String>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => same_name(left, right),
        (None, None) => true,
        _ => false,
    }
}

impl Scan {
    /// The targets among the lights, the one with the most frames first.
    pub fn targets(&self) -> Vec<TargetSummary> {
        let mut targets: Vec<TargetSummary> = Vec::new();
        for light in &self.lights {
            let name = target_name(light);
            let filter = filter_name(light);
            let target = match targets
                .iter()
                .position(|target| same_name(&target.name, &name))
            {
                Some(at) => &mut targets[at],
                None => {
                    targets.push(TargetSummary {
                        name,
                        channels: Vec::new(),
                    });
                    targets.last_mut().expect("just pushed")
                }
            };
            let same_filter = |channel: &ChannelSummary| match (&channel.filter, &filter) {
                (Some(left), Some(right)) => same_name(left, right),
                (None, None) => true,
                _ => false,
            };
            let channel = match target.channels.iter().position(same_filter) {
                Some(at) => &mut target.channels[at],
                None => {
                    target.channels.push(ChannelSummary {
                        filter,
                        frames: 0,
                        exposure_seconds: 0.0,
                        one_shot_color: false,
                        matched: None,
                        telescopes: Vec::new(),
                    });
                    target.channels.last_mut().expect("just pushed")
                }
            };
            channel.frames += 1;
            channel.exposure_seconds += light.exposure_s.unwrap_or(0.0);
            channel.one_shot_color |= light.bayer_pattern.is_some();
        }
        // Sorted over every target, so that a telescope has one name in
        // all of a mosaic's panels.
        let telescopes = instruments(&self.lights.iter().collect::<Vec<_>>());
        for target in &mut targets {
            for channel in &mut target.channels {
                channel.telescopes = telescopes
                    .iter()
                    .filter(|telescope| {
                        telescope.lights.iter().any(|light| {
                            same_name(&target_name(light), &target.name)
                                && same_filter(&filter_name(light), &channel.filter)
                        })
                    })
                    .map(|telescope| telescope.label.clone())
                    .collect();
            }
            target
                .channels
                .sort_by_key(|channel| channel.filter.as_deref().map(str::to_lowercase));
        }
        targets.sort_by(|left, right| {
            right
                .frames()
                .cmp(&left.frames())
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
        targets
    }

    /// Where the telescope pointed for the lights of `target`, of every
    /// filter: the mean of the right ascensions and declinations their
    /// headers record, in degrees. `None` when no light of the target
    /// records both.
    pub fn pointing_of(&self, target: &str) -> Option<(f64, f64)> {
        mean_pointing(
            self.lights
                .iter()
                .filter(|light| same_name(&target_name(light), target.trim())),
        )
    }

    /// The panel the canvas of the mosaic of `panels` is laid out around:
    /// the one nearest the middle of them ([`central_panel`]). `None`
    /// leaves it the first panel.
    pub fn central_panel(&self, panels: &[String]) -> Option<String> {
        let pointings: Vec<Option<(f64, f64)>> =
            panels.iter().map(|panel| self.pointing_of(panel)).collect();
        central_panel(&pointings).map(|at| panels[at].clone())
    }

    pub fn calibration_counts(&self) -> CalibrationCounts {
        let mut counts = CalibrationCounts::default();
        for frame in &self.calibration {
            match crate::calibration::kind_from_meta(frame) {
                Some(CalibrationKind::Bias) => counts.bias += 1,
                Some(CalibrationKind::Dark) => counts.dark += 1,
                Some(CalibrationKind::DarkFlat) => counts.dark_flat += 1,
                Some(CalibrationKind::Flat) => counts.flat += 1,
                None => {}
            }
        }
        counts
    }

    /// Counts, for each filter of `targets`, the lights that the scan's
    /// calibration frames match ([`ChannelSummary::matched`]). The frames
    /// are matched as a run matches them, in an index that is not kept, and
    /// no master is built.
    pub fn match_calibration(&self, targets: &mut [TargetSummary]) -> anyhow::Result<()> {
        let mut index = rusqlite::Connection::open_in_memory()?;
        crate::calibration::ensure_schema(&index)?;
        {
            let transaction = index.transaction()?;
            crate::calibration::import_calibration_frames(&transaction, &self.calibration, None)?;
            transaction.commit()?;
        }
        let library = crate::calibration::LibrarySnapshot::load(&index)?;
        for target in targets.iter_mut() {
            for channel in &mut target.channels {
                channel.matched = Some(MatchedLights::default());
            }
        }
        for light in &self.lights {
            let (name, filter) = (target_name(light), filter_name(light));
            let Some(channel) = targets
                .iter_mut()
                .find(|target| same_name(&target.name, &name))
                .and_then(|target| {
                    target
                        .channels
                        .iter_mut()
                        .find(|channel| match (&channel.filter, &filter) {
                            (Some(left), Some(right)) => same_name(left, right),
                            (None, None) => true,
                            _ => false,
                        })
                })
            else {
                continue;
            };
            let selected = library.select(light);
            let matched = channel.matched.get_or_insert_with(Default::default);
            matched.bias += usize::from(!selected.bias.is_empty());
            matched.dark += usize::from(!selected.dark.is_empty());
            matched.dark_flat += usize::from(!selected.dark_flat.is_empty());
            matched.flat += usize::from(!selected.flat.is_empty());
        }
        Ok(())
    }

    /// How many lights and how many calibration frames were found in the
    /// input at place `input` in the list the scan read. A folder reached
    /// through a link counts for the input the link is in.
    pub fn frames_in(&self, input: usize) -> (usize, usize) {
        let within = |frames: &[FrameMeta]| {
            frames
                .iter()
                .filter(|frame| self.found_in.get(&frame.path) == Some(&input))
                .count()
        };
        (within(&self.lights), within(&self.calibration))
    }

    /// The target a request stacks: the one it names, or the only one the
    /// inputs have.
    pub fn target_of(&self, request: &Request) -> Result<TargetSummary, String> {
        self.select_target(request, false)
    }

    fn select_target(
        &self,
        request: &Request,
        updating_mosaic: bool,
    ) -> Result<TargetSummary, String> {
        let targets = self.targets();
        if request.is_mosaic() {
            let mut panels: Vec<&TargetSummary> = Vec::new();
            for (index, wanted) in request.panels.iter().enumerate() {
                if request.panels[..index]
                    .iter()
                    .any(|panel| same_name(panel.trim(), wanted.trim()))
                {
                    return Err(format!("The panel {wanted} is listed twice"));
                }
                match targets
                    .iter()
                    .find(|target| same_name(&target.name, wanted.trim()))
                {
                    Some(panel) => panels.push(panel),
                    // Keep the original panel numbers in the request. Each
                    // channel reports its own gaps, including this one.
                    None if updating_mosaic => continue,
                    None => {
                        return Err(format!("No light frames of the panel {wanted} were found"))
                    }
                }
            }
            if panels.len() < 2 {
                return Err(
                    "A mosaic needs at least two panels: choose another target as a panel, or stack this one as a picture of one target"
                        .to_string(),
                );
            }
            let name = match &request.target {
                Some(name) if !name.trim().is_empty() => name.trim().to_string(),
                _ => mosaic_name(&request.panels),
            };
            return Ok(TargetSummary::of_panels(name, &panels));
        }
        match &request.target {
            Some(wanted) => targets
                .into_iter()
                .find(|target| same_name(&target.name, wanted.trim()))
                .ok_or_else(|| format!("No light frames of {wanted} were found")),
            None if targets.len() == 1 => Ok(targets.into_iter().next().expect("one target")),
            None if targets.is_empty() => Err("No light frames were found".to_string()),
            None => Err(format!(
                "The frames are of {} targets ({}): choose one",
                targets.len(),
                targets
                    .iter()
                    .map(|target| display_target(&target.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }
}

/// A target's name for a sentence.
pub fn display_target(name: &str) -> &str {
    if name.is_empty() {
        "no target name"
    } else {
        name
    }
}

/// Whether a folder's name says its frames were set aside: it has `reject`
/// in it, in any case, as `LIGHT_REJECT` and `RejectLight` do, or it is PSF
/// Guard's trash folder.
fn holds_rejects(name: &str) -> bool {
    name.to_ascii_lowercase().contains("reject") || name == crate::hosted::TRASH_DIR
}

/// How many frame files are in `folder` and the folders inside it.
fn count_frames(folder: &Path, stop: &Stop) -> usize {
    let mut count = 0;
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if stop.requested() {
            break;
        }
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if crate::image_io::is_image_path(&path) {
                count += 1;
            }
        }
    }
    count
}

/// The frame files in `inputs`, each once, in name order, and how many
/// frame files were set aside. A folder gives the frames in it and in the
/// folders inside it. A folder inside it whose name starts with a dot is
/// not read, nor is one named for rejects ([`holds_rejects`]), whose frames
/// are counted as set aside. A folder named for rejects that is itself an
/// input is read, with every folder inside it.
fn frame_files(inputs: &[PathBuf], stop: &Stop) -> (Vec<(PathBuf, usize)>, usize) {
    // Each file with the place of the input it was found in.
    let mut files: Vec<(PathBuf, usize)> = Vec::new();
    let mut set_aside = 0;
    // Each folder to read, the place of its input, and whether a person
    // chose its rejects.
    let mut folders: Vec<(PathBuf, usize, bool)> = Vec::new();
    for (place, input) in inputs.iter().enumerate() {
        if input.is_dir() {
            let chosen_rejects = input
                .file_name()
                .is_some_and(|name| holds_rejects(&name.to_string_lossy()));
            folders.push((input.clone(), place, chosen_rejects));
        } else if crate::image_io::is_image_path(input) {
            files.push((input.clone(), place));
        }
    }
    while let Some((folder, place, chosen_rejects)) = folders.pop() {
        if stop.requested() {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if holds_rejects(&name) && !chosen_rejects {
                    set_aside += count_frames(&path, stop);
                } else {
                    folders.push((path, place, chosen_rejects));
                }
            } else if crate::image_io::is_image_path(&path) {
                files.push((path, place));
            }
        }
    }
    let mut files: Vec<(PathBuf, usize)> = files
        .into_iter()
        .map(|(file, place)| (std::fs::canonicalize(&file).unwrap_or(file), place))
        .collect();
    files.sort();
    files.dedup_by(|later, first| later.0 == first.0);
    (files, set_aside)
}

/// Read the header of every frame in `inputs` and sort the frames into
/// lights and calibration frames. `progress` hears how many headers are
/// read, of how many. A stop leaves the scan short; the caller checks
/// `stop`.
pub fn scan(inputs: &[PathBuf], stop: &Stop, progress: &mut dyn FnMut(usize, usize)) -> Scan {
    let (found, set_aside) = frame_files(inputs, stop);
    let files: Vec<PathBuf> = found.iter().map(|(file, _)| file.clone()).collect();
    let mut scan = Scan {
        set_aside,
        seen: seen_of(inputs, &files),
        found_in: found.into_iter().collect(),
        ..Scan::default()
    };
    let workers = crate::concurrency::plan_workers(
        None,
        &crate::concurrency::WorkerPolicy::default(),
        crate::concurrency::Priority::Interactive,
        None,
    )
    .workers;
    let pool = crate::concurrency::ComputePool::take("workspace-scan", workers).ok();
    progress(0, files.len());
    let mut done = 0;
    let mut stacked: Vec<FrameMeta> = Vec::new();
    for chunk in files.chunks(workers.max(1) * 8) {
        if stop.requested() {
            break;
        }
        let read = || {
            chunk
                .par_iter()
                .map(|file| crate::frame_headers::read_frame_meta(file))
                .collect::<Vec<_>>()
        };
        let metas = match &pool {
            Some(pool) => pool.install(read),
            None => chunk
                .iter()
                .map(|file| crate::frame_headers::read_frame_meta(file))
                .collect(),
        };
        for meta in metas {
            if !meta.readable {
                scan.unreadable.push(meta.path);
            } else if crate::calibration::kind_from_meta(&meta).is_some() {
                scan.calibration.push(meta);
            } else if meta.is_light() {
                scan.lights.push(meta);
            } else if meta.class.kind == crate::image_io::FrameKind::Integration {
                stacked.push(meta);
            } else {
                scan.other += 1;
            }
        }
        done += chunk.len();
        progress(done, files.len());
    }
    // Stacked images are stacked only when they are all there is to
    // stack: beside light frames they are an earlier result of those
    // frames.
    if scan.lights.is_empty() && !stacked.is_empty() {
        name_panels(&mut stacked);
        scan.lights = stacked;
        scan.stacked_lights = true;
    } else {
        scan.stacks_set_aside = stacked.len();
        scan.other += stacked.len();
    }
    scan
}

/// How far apart two stacked images of one target point, as a share of
/// the smaller one's field, before they are two panels of a mosaic. A
/// mosaic's panels overlap by a tenth or two of a field, so their middles
/// are most of a field apart; stacks of one field from two telescopes or
/// two sessions point within a few percent of each other.
const PANELS_APART: f64 = 0.25;

/// The shorter side of a frame's field on the sky, in degrees, when its
/// header gives its size and its pixel scale.
fn field_degrees(frame: &FrameMeta) -> Option<f64> {
    let scale = frame.image_scale_arcsec.filter(|scale| *scale > 0.0)?;
    let side = frame.width?.min(frame.height?);
    (side > 0).then(|| scale * side as f64 / 3600.0)
}

/// Gives the stacked images of one target that are the panels of a mosaic
/// a name each, `M31 panel 1` and so on, so they are targets of their own
/// as a mosaic's panels are.
///
/// A program that stacks a mosaic's panels often writes the same `OBJECT`
/// into each stack. The panels are told apart by where their headers
/// record they point: stacked images farther apart than [`PANELS_APART`]
/// of a field are different panels, numbered in the order of their files.
/// The same panel in another filter gets the same name. A target whose
/// stacked images all point at one field keeps its name, and so does a
/// target with a stacked image whose header lacks its pointing or its
/// pixel scale.
///
/// A mosaic's panels are one telescope's, so a target is a mosaic only
/// when two of its stacked images with the same pixel scale point apart.
/// Two telescopes' stacks of one target keep its name however they are
/// framed, and are fused.
fn name_panels(stacked: &mut [FrameMeta]) {
    let mut order: Vec<usize> = (0..stacked.len()).collect();
    order.sort_by(|left, right| stacked[*left].path.cmp(&stacked[*right].path));
    let mut targets: Vec<(String, Vec<usize>)> = Vec::new();
    for at in order {
        let name = target_name(&stacked[at]);
        match targets
            .iter_mut()
            .find(|(target, _)| same_name(target, &name))
        {
            Some((_, frames)) => frames.push(at),
            None => targets.push((name, vec![at])),
        }
    }
    for (name, frames) in targets {
        // Each panel: where its first stacked image points, that image's
        // field, and the panel's stacked images.
        let mut panels: Vec<([f64; 3], f64, Vec<usize>)> = Vec::new();
        let mut known = true;
        for &at in &frames {
            let frame = &stacked[at];
            let (Some(ra), Some(dec), Some(field)) =
                (frame.ra_deg, frame.dec_deg, field_degrees(frame))
            else {
                known = false;
                break;
            };
            let points = direction(ra, dec);
            let same_panel = panels.iter_mut().find(|(middle, of_panel, _)| {
                let cosine: f64 = middle.iter().zip(points).map(|(a, b)| a * b).sum();
                cosine.clamp(-1.0, 1.0).acos().to_degrees() < PANELS_APART * field.min(*of_panel)
            });
            match same_panel {
                Some((_, _, of_panel)) => of_panel.push(at),
                None => panels.push((points, field, vec![at])),
            }
        }
        if !known || panels.len() < 2 {
            continue;
        }
        let scale = |at: &usize| stacked[*at].image_scale_arcsec.unwrap_or(0.0);
        let one_telescope = |left: &usize, right: &usize| {
            (scale(left) - scale(right)).abs() <= SAME_FOCAL_LENGTH * scale(left).max(scale(right))
        };
        let mosaic = panels.iter().enumerate().any(|(index, (_, _, panel))| {
            panels[index + 1..].iter().any(|(_, _, other)| {
                panel
                    .iter()
                    .any(|left| other.iter().any(|right| one_telescope(left, right)))
            })
        });
        if !mosaic {
            continue;
        }
        for (number, (_, _, of_panel)) in panels.iter().enumerate() {
            let panel = match name.is_empty() {
                true => format!("Panel {}", number + 1),
                false => format!("{name} panel {}", number + 1),
            };
            for &at in of_panel {
                stacked[at].object = Some(panel.clone());
            }
        }
    }
}

/// How a run stacks, beyond the request's [`StackingChoices`].
#[derive(Clone, Default)]
pub struct RunOptions {
    pub gpu: StackGpu,
    /// Stack every frame again: the stacks' checkpoints and the records
    /// of what they were built from are forgotten first. The masters are
    /// kept, and built again only when their frames changed.
    pub fresh: bool,
    /// The folder with the star catalog and the blind index, which fusing
    /// the stacks of different telescopes plate solves with. `None` is
    /// Seiza's standard places.
    pub catalogs: Option<PathBuf>,
}

/// What a run reports while it works.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// Work before the filters are stacked, as a sentence: the frame
    /// headers are read and the calibration frames are sorted.
    Reading(String),
    /// The filters the run stacks, in the order it stacks them. A run
    /// reports them once, when the frames are sorted.
    Filters(Vec<FilterPlan>),
    /// Work on a filter's stack.
    Filter {
        /// The FILTER header, or [`NO_FILTER`].
        filter: String,
        /// What is being done, such as `stacking frame 59 of 120`.
        doing: String,
    },
    /// The work on a filter's stack ended.
    Ended {
        filter: String,
        result: FilterResult,
    },
}

impl Progress {
    /// The report as one sentence for a progress line. The filters a run
    /// stacks and a filter's result are no sentence.
    pub fn sentence(&self) -> Option<String> {
        match self {
            Self::Reading(sentence) => Some(sentence.clone()),
            Self::Filter { filter, doing } => Some(format!("{filter}: {doing}")),
            Self::Filters(_) | Self::Ended { .. } => None,
        }
    }
}

/// A filter a run stacks, with its lights in the inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterPlan {
    /// The FILTER header, or [`NO_FILTER`].
    pub filter: String,
    pub frames: usize,
    pub exposure_seconds: f64,
}

/// How the work on a filter's stack ended.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterResult {
    /// The run built the stack from `accepted` of the filter's `frames`
    /// lights.
    Built { accepted: usize, frames: usize },
    /// The stack was already built from the same frames and calibration,
    /// and the run left it as it is.
    UpToDate { accepted: usize, frames: usize },
    /// The stack could not be built, with the reason.
    Failed(String),
}

/// One filter's stack after a run.
#[derive(Debug, Clone, Serialize)]
pub struct ChannelStack {
    pub filter: Option<String>,
    /// The stack, a FITS file in the workspace's `stacks` folder.
    pub path: PathBuf,
    /// Lights of the filter in the inputs.
    pub frames: usize,
    /// Lights in the stack.
    pub accepted: usize,
    /// Lights the stack left out, each with the reason.
    pub rejected: Vec<RejectedFrame>,
    /// The exposure time of the lights in the stack.
    pub exposure_seconds: f64,
    pub calibration: AppliedCalibration,
    /// Whether this run built the stack. False when the stack was already
    /// built from the same frames and calibration.
    pub built: bool,
    /// Sentences about how the stack was built.
    pub notes: Vec<String>,
    /// How the stack was fused from the stacks of the telescopes its
    /// lights are from. `None` for the lights of one telescope. The counts
    /// above are then of every telescope's lights, and `calibration` is of
    /// the telescope whose pixels the stack is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fused: Option<crate::fuse::Fused>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RejectedFrame {
    pub path: PathBuf,
    pub reason: String,
}

/// A filter whose stack could not be built.
#[derive(Debug, Clone, Serialize)]
pub struct FailedChannel {
    pub filter: Option<String>,
    pub error: String,
}

/// What a run left in the workspace.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    /// What the run stacked: the folders, the target and the choices.
    pub request: Request,
    /// When the run ended, in seconds since 1970.
    pub finished_at: i64,
    /// The frame files the folders had when the run read them.
    pub inputs: InputsSeen,
    pub target: String,
    pub channels: Vec<ChannelStack>,
    pub failed: Vec<FailedChannel>,
    pub calibration_frames: CalibrationCounts,
    /// Frame files whose header could not be read.
    pub unreadable: usize,
    /// Frame files in folders named for rejects, which were not read.
    pub set_aside: usize,
    /// The stacks an earlier run built that this run removed, by file
    /// name: those of a filter that is left out now, or whose lights are
    /// no longer in the folders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

impl Outcome {
    /// The stacks, in the order of `channels`.
    pub fn stack_files(&self) -> Vec<PathBuf> {
        self.channels
            .iter()
            .map(|channel| channel.path.clone())
            .collect()
    }

    /// Adds what became of one filter, and says it for the progress.
    fn take(
        &mut self,
        filter: Option<String>,
        built: Result<ChannelStack, String>,
    ) -> FilterResult {
        match built {
            Ok(stack) => {
                let (accepted, frames) = (stack.accepted, stack.frames);
                let result = if stack.built {
                    FilterResult::Built { accepted, frames }
                } else {
                    FilterResult::UpToDate { accepted, frames }
                };
                self.channels.push(stack);
                result
            }
            Err(error) => {
                self.failed.push(FailedChannel {
                    filter,
                    error: error.clone(),
                });
                FilterResult::Failed(error)
            }
        }
    }

    /// Whether this run built or removed any stack, so that a picture
    /// made from the stacks needs preparing again.
    pub fn changed(&self) -> bool {
        self.channels.iter().any(|channel| channel.built) || !self.removed.is_empty()
    }
}

/// A stack's note when its lights were stacked images.
pub const STACKED_LIGHTS_NOTE: &str = "The lights are stacked images. They were stacked as they \
     are: no calibration frames were applied, and frame selection did not judge them.";

/// How the reason for a light frame selection left out begins.
const SELECTED_OUT: &str = "Left out by frame selection: ";

/// The fewest lights frame selection judges: with fewer, a median says
/// little about what a good light of the night is.
const SELECTION_MINIMUM_LIGHTS: usize = 3;

/// Which of `frames` Seiza's frame selection keeps, by their `scores`:
/// `Ok` for a kept light, or the reason it was left out. A mosaic's panels
/// are judged each against its own lights. A panel or filter with too few
/// lights keeps them all, and a note says so.
fn select_lights(
    frames: &[PreparedFrame],
    scores: &[Option<reference::Score>],
    selection: &FrameSelection,
    notes: &mut Vec<String>,
) -> Result<Vec<Result<(), String>>, String> {
    let options = selection.options();
    let mut verdicts = vec![Ok(()); frames.len()];
    let mut panels: Vec<i32> = frames.iter().map(|frame| frame.target_id).collect();
    panels.sort_unstable();
    panels.dedup();
    for panel in panels {
        let members: Vec<usize> = (0..frames.len())
            .filter(|&index| frames[index].target_id == panel)
            .collect();
        let panel_scores: Vec<_> = members.iter().map(|&index| scores[index].clone()).collect();
        if panel_scores.iter().flatten().count() < SELECTION_MINIMUM_LIGHTS {
            let note = format!(
                "Frame selection skipped: it needs at least {SELECTION_MINIMUM_LIGHTS} measured lights"
            );
            if !notes.contains(&note) {
                notes.push(note);
            }
            continue;
        }
        let chosen = seiza_stacking::select_frames(&panel_scores, &options)
            .map_err(|error| format!("Frame selection failed: {error}"))?;
        for (verdict, &index) in chosen.verdicts.iter().zip(&members) {
            if let Err(rejection) = verdict {
                verdicts[index] = Err(format!("{SELECTED_OUT}{rejection}"));
            }
        }
    }
    // An empty panel need not cost the other panels their mosaic.
    if verdicts.iter().all(Result::is_err) {
        return Err(
            "Frame selection left out every light. Loosen its limits, or turn it off".into(),
        );
    }
    Ok(verdicts)
}

/// What a filter's stack was built from, kept in `work/` beside its
/// checkpoint. A run whose frames, calibration and settings match it leaves
/// the stack as it is.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct BuiltRecord {
    /// A panel with no lights in this filter still changes its coverage note.
    #[serde(default)]
    panels: Vec<String>,
    stacking_version: String,
    method: String,
    calibration_mode: CalibrationMode,
    /// The calibration frames of the workspace when the stack was built:
    /// a digest of their paths and fingerprints.
    calibration_library: String,
    /// The applied calibration's fingerprint: which frames were chosen for
    /// the lights, and which masters they made.
    calibration_fingerprint: String,
    /// The lights in the order they were stacked, the reference first.
    lights: Vec<BuiltLight>,
    accepted: usize,
    rejected: Vec<RejectedFrame>,
    exposure_seconds: f64,
    calibration: AppliedCalibration,
    notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct BuiltLight {
    path: PathBuf,
    fingerprint: String,
}

/// What a filter's fused stack was made from, kept where a stack of one
/// telescope's lights has its [`BuiltRecord`]. Neither reads as the other,
/// so a filter that changes from one to the other is built again.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct FusedRecord {
    /// The version of Seiza's stacking the stacks were fused with.
    fused_with: String,
    parts: Vec<FusedFrom>,
    fused: crate::fuse::Fused,
}

/// One telescope's stack as a fused stack was made from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct FusedFrom {
    /// The stack's file name without its extension.
    name: String,
    /// The stack's file when it was fused ([`source_fingerprint`]).
    fingerprint: String,
}

/// The canvas a picture from several telescopes is on, kept so that every
/// later stack is placed on it too.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeptCanvas {
    /// The target the canvas was laid out for.
    target: String,
    /// A mosaic's panels when it was laid out ([`Request::panel_names`]). A
    /// mosaic with other panels covers other sky.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    panels: Vec<String>,
    canvas: SharedCanvas,
}

/// A light's frame on the sky, kept so that a run solves it only once.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SolvedLight {
    path: PathBuf,
    fingerprint: String,
    frame: Canvas,
}

/// The telescopes a picture's lights are from.
struct PictureTelescopes<'a> {
    lights: Vec<InstrumentLights<'a>>,
    /// For each telescope, the pairs of a mosaic's panels whose frames
    /// overlap, by their numbers, the lower first.
    joined: Vec<HashSet<(i32, i32)>>,
}

impl PictureTelescopes<'_> {
    /// A filter's `lights` as the pieces that are stacked on their own, the
    /// telescope with the most lights first.
    fn pieces<'a>(&self, request: &Request, lights: &[&'a FrameMeta]) -> Vec<Piece<'a>> {
        let mut pieces = Vec::new();
        for part in instruments(lights) {
            // A telescope is called the same for every filter.
            let at = self.lights.iter().position(|telescope| {
                telescope
                    .lights
                    .iter()
                    .any(|light| light.path == part.lights[0].path)
            });
            let label = at.map_or_else(|| part.label.clone(), |at| self.lights[at].label.clone());
            let mut panels: Vec<i32> = part
                .lights
                .iter()
                .filter_map(|light| request.panel_number(&target_name(light)))
                .collect();
            panels.sort_unstable();
            panels.dedup();
            if panels.is_empty() {
                pieces.push(Piece {
                    label,
                    file_part: part.file_part,
                    lights: part.lights,
                    panels: Vec::new(),
                });
                continue;
            }
            let named: Vec<(i32, String)> = panels
                .iter()
                .map(|&number| (number, request.panels[number as usize - 1].clone()))
                .collect();
            pieces.extend(mosaic_pieces(
                InstrumentLights { label, ..part },
                &named,
                |light| request.panel_number(&target_name(light)),
                |left, right| at.is_none_or(|at| self.joined[at].contains(&(left, right))),
            ));
        }
        pieces
    }
}

/// A filter's stacks, one for each telescope its lights are from, before
/// they are placed on the picture's canvas.
struct Stacked<'a> {
    /// The filter as progress and the outcome have it.
    label: String,
    build: ChannelBuild<'a>,
    stacks: TelescopeStacks,
    /// What a person should know about the filter's lights.
    notes: Vec<String>,
}

/// The stacks of the telescopes a filter's lights are from.
struct TelescopeStacks {
    parts: Vec<TelescopeStack>,
    /// The part whose pixels the filter's stack was on after the last run.
    before: Option<usize>,
}

/// The stack of one telescope's lights of a filter.
struct TelescopeStack {
    /// The stack's file name without its extension.
    name: String,
    stack: ChannelStack,
    part: StackPart,
}

/// A stacking workspace's folder.
#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn request_path(&self) -> PathBuf {
        self.root.join("workspace.json")
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("index.sqlite")
    }

    fn masters(&self) -> PathBuf {
        self.root.join("masters")
    }

    /// Where the stacks are written.
    pub fn stacks(&self) -> PathBuf {
        self.root.join("stacks")
    }

    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    /// Where a filter's stack is written after it was placed on the
    /// picture's canvas, when all of its lights are from one telescope. The
    /// stack itself stays in [`Self::stacks`], so new lights extend it.
    fn placed(&self) -> PathBuf {
        self.stacks().join("placed")
    }

    fn canvas_path(&self) -> PathBuf {
        self.root.join("canvas.json")
    }

    /// The canvas the picture of `target` that `request` stacks has.
    fn kept_canvas(&self, target: &str, request: &Request) -> Option<SharedCanvas> {
        let text = std::fs::read(self.canvas_path()).ok()?;
        let kept: KeptCanvas = serde_json::from_slice(&text).ok()?;
        (kept.target == target
            && kept.canvas.cover == request.cover()
            && kept.panels == request.panel_names())
        .then_some(kept.canvas)
    }

    fn keep_canvas(
        &self,
        target: &str,
        request: &Request,
        canvas: &SharedCanvas,
    ) -> Result<(), String> {
        psf_studio_core::tools::write_json_atomic(
            &self.canvas_path(),
            &KeptCanvas {
                target: target.to_string(),
                panels: request.panel_names(),
                canvas: canvas.clone(),
            },
        )
    }

    /// A mosaic that was stacked with all of its telescopes' lights
    /// together stays on that stack's frame when its stacks are fused, so
    /// its crop and masks stay in place. This solves the stack and keeps
    /// its frame as the picture's canvas. A stack that cannot be solved
    /// leaves the canvas to be laid out for the new stacks.
    fn keep_mosaic_frame(
        &self,
        target: &TargetSummary,
        request: &Request,
        catalogs: Option<&Path>,
        progress: &mut (dyn FnMut(String) + Send),
    ) -> Result<(), String> {
        if self.kept_canvas(&target.name, request).is_some() {
            return Ok(());
        }
        // The stack with the most lights is the likeliest to be solved.
        let earlier = target
            .channels
            .iter()
            .filter_map(|channel| {
                let name = stack_name(&target.name, channel);
                let path = self.stacks().join(format!("{name}.fits"));
                path.is_file().then_some((channel.frames, path))
            })
            .max_by_key(|(frames, _)| *frames);
        let Some((_, path)) = earlier else {
            return Ok(());
        };
        let mut part = StackPart {
            lights: Default::default(),
            path,
            label: "the mosaic as it is".to_string(),
            hint: Default::default(),
            solution: None,
        };
        match crate::fuse::solve_part(&mut part, &fuse_with(catalogs), progress) {
            Ok(()) => {}
            Err(error) => {
                tracing::warn!("The mosaic gets a new canvas: {error}");
                return Ok(());
            }
        }
        let solved = part.solution.expect("the stack was just solved");
        let canvas = SharedCanvas::of_stack(&solved, request.cover(), "the mosaic's first stack");
        self.keep_canvas(&target.name, request, &canvas)
    }

    /// The telescopes `lights` are from, and for a mosaic, which of its
    /// panels each one's frames join.
    ///
    /// Where the headers do not settle whether two panels overlap, because
    /// that depends on how the frames are turned, a light of each is plate
    /// solved. Panels that cannot be solved then count as apart: they are
    /// stacked on their own, and fusion joins them.
    fn picture_telescopes<'a>(
        &self,
        request: &Request,
        lights: &[&'a FrameMeta],
        catalogs: Option<&Path>,
        stop: &Stop,
        progress: &mut (dyn FnMut(String) + Send),
    ) -> Result<PictureTelescopes<'a>, String> {
        let telescopes = instruments(lights);
        if !request.is_mosaic() || telescopes.len() < 2 {
            return Ok(PictureTelescopes {
                joined: vec![HashSet::new(); telescopes.len()],
                lights: telescopes,
            });
        }
        let kept: Vec<SolvedLight> = std::fs::read(self.solved_lights_path())
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let mut solved = Vec::new();
        let mut joined = Vec::with_capacity(telescopes.len());
        for telescope in &telescopes {
            // The telescope's lights of each panel, by the panel's number.
            let mut panels: BTreeMap<i32, Vec<&FrameMeta>> = BTreeMap::new();
            for &light in &telescope.lights {
                if let Some(number) = request.panel_number(&target_name(light)) {
                    panels.entry(number).or_default().push(light);
                }
            }
            let fields: Vec<(i32, PanelField)> = panels
                .iter()
                .map(|(number, lights)| (*number, panel_field(lights)))
                .collect();
            let mut frames: HashMap<i32, Option<Canvas>> = HashMap::new();
            let mut pairs = HashSet::new();
            for (at, (left, field)) in fields.iter().enumerate() {
                for (right, other) in &fields[at + 1..] {
                    let overlaps = match field.overlaps(other) {
                        Overlap::Yes => true,
                        Overlap::No => false,
                        Overlap::DependsOnAngle => {
                            for number in [left, right] {
                                if stop.requested() {
                                    return Err(STOPPED.to_string());
                                }
                                if !frames.contains_key(number) {
                                    progress(format!(
                                        "Finding which panels of {} overlap",
                                        telescope.label
                                    ));
                                    let frame = solved_light(&panels[number], &kept, catalogs);
                                    solved.extend(frame.clone());
                                    frames.insert(*number, frame.map(|light| light.frame));
                                }
                            }
                            match (&frames[left], &frames[right]) {
                                (Some(left), Some(right)) => left.shares(right) >= JOINED_SHARE,
                                _ => false,
                            }
                        }
                    };
                    if overlaps {
                        pairs.insert((*left, *right));
                    }
                }
            }
            joined.push(pairs);
        }
        psf_studio_core::tools::write_json_atomic(&self.solved_lights_path(), &solved)?;
        Ok(PictureTelescopes {
            lights: telescopes,
            joined,
        })
    }

    fn solved_lights_path(&self) -> PathBuf {
        self.work().join("panels.json")
    }

    /// Where the stacks of one telescope's lights are written, for a
    /// filter whose stack is fused from them.
    fn parts(&self) -> PathBuf {
        self.work().join("parts")
    }

    /// The request the workspace stacks: the one it was last run with, or
    /// the one saved since ([`Self::save_request`]).
    pub fn request(&self) -> Option<Request> {
        let text = std::fs::read(self.request_path()).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// Saves the request the next run stacks, as when a person changes the
    /// folders. Nothing is stacked.
    pub fn save_request(&self, request: &Request) -> Result<(), String> {
        std::fs::create_dir_all(&self.root)
            .map_err(|error| format!("Creating {}: {error}", self.root.display()))?;
        psf_studio_core::tools::write_json_atomic(&self.request_path(), request)
    }

    /// Forgets what the stacks were built from, and their checkpoints, so
    /// the next run stacks every frame again. The stacks and the masters
    /// stay until that run replaces them.
    fn forget_builds(&self) {
        let _ = std::fs::remove_dir_all(self.work());
    }

    /// The panel this workspace's mosaic is laid out around, when it has
    /// a stack of the panels `request` asks for: `Some(None)` is the first
    /// panel. `None` when no stack of them is built yet, so the run
    /// chooses.
    fn laid_out_around(&self, request: &Request) -> Option<Option<String>> {
        let previous = self.request()?;
        let built = std::fs::read_dir(self.work())
            .ok()?
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().ends_with(".built.json"));
        (built && request.same_panels(&previous)).then_some(previous.anchor)
    }

    // A request can be saved even if the run fails. Only a completed
    // stack can confirm that a missing name was a panel of this mosaic.
    fn built_panels(&self, request: &Request) -> bool {
        #[derive(Deserialize)]
        struct Coverage {
            panels: Vec<String>,
        }
        let wanted = request.panel_names();
        std::fs::read_dir(self.work())
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.to_string_lossy().ends_with(".built.json"))
            .chain(std::iter::once(self.canvas_path()))
            .filter_map(|path| std::fs::read(path).ok())
            .filter_map(|bytes| serde_json::from_slice::<Coverage>(&bytes).ok())
            .any(|coverage| {
                Request {
                    panels: coverage.panels,
                    ..Default::default()
                }
                .panel_names()
                    == wanted
            })
    }

    fn record_path(&self, key: &str) -> PathBuf {
        self.work().join(format!("{key}.built.json"))
    }

    fn record(&self, key: &str) -> Option<BuiltRecord> {
        let text = std::fs::read(self.record_path(key)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    fn fused_record(&self, key: &str) -> Option<FusedRecord> {
        let text = std::fs::read(self.record_path(key)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// Read the request's inputs again and build each filter's stack that is
    /// missing or whose frames, calibration or settings changed. `progress`
    /// hears what is being done: [`Progress::sentence`] is a sentence for a
    /// progress line, and the other reports say which filters are stacked
    /// and how each one ended.
    ///
    /// A filter that fails is reported in the outcome and the others are
    /// still stacked; the run fails when no filter has a stack. A stop ends
    /// the run with an error, and the stacks built before it stay.
    pub fn run(
        &self,
        request: &Request,
        options: RunOptions,
        stop: &Stop,
        progress: &mut (dyn FnMut(Progress) + Send),
    ) -> Result<Outcome, String> {
        // A folder on a disk that is not connected would otherwise take
        // its lights out of the stacks.
        let missing: Vec<String> = request
            .inputs
            .iter()
            .filter(|input| !input.exists())
            .map(|input| input.display().to_string())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "Nothing was stacked: {} {} not on this computer. Connect the disk the frames \
                 are on, or change the folders, then stack again",
                missing.join(", "),
                if missing.len() == 1 { "is" } else { "are" }
            ));
        }
        // Read before the builds are forgotten: a picture stacked again
        // from every frame keeps its canvas, so its crop and its masks
        // stay where they are.
        let laid_out = self.laid_out_around(request);
        let stacked_before = laid_out.is_some();
        let updating_mosaic = stacked_before && self.built_panels(request);
        if options.fresh {
            self.forget_builds();
        }
        for folder in [self.masters(), self.stacks(), self.work(), self.parts()] {
            std::fs::create_dir_all(&folder)
                .map_err(|error| format!("Creating {}: {error}", folder.display()))?;
        }
        psf_studio_core::tools::write_json_atomic(&self.request_path(), request)?;

        let mut scan = scan(&request.inputs, stop, &mut |done, total| {
            progress(Progress::Reading(format!(
                "Reading frame headers: {done} of {total}"
            )));
        });
        if stop.requested() {
            return Err(STOPPED.to_string());
        }
        let mut updated;
        let mut unsolved = Vec::new();
        let request = if let Some(mut grouping) = request.solved_panels.clone() {
            if scan.stacked_lights {
                return Err("Panel solving needs the original light frames.".into());
            }
            unsolved = scan.solve_panels(
                &mut grouping,
                options.catalogs.as_deref(),
                stop,
                |done, total| {
                    progress(Progress::Reading(format!(
                        "Solving lights: {done} of {total}"
                    )));
                },
            );
            if stop.requested() {
                return Err(STOPPED.into());
            }
            updated = request.clone();
            updated.solved_panels = Some(grouping);
            self.save_request(&updated)?;
            &updated
        } else {
            request
        };
        if !request.corrections.is_empty() {
            progress(Progress::Reading(
                "Making working copies with corrected filters".into(),
            ));
            scan.correct_filters(
                &request.inputs,
                &request.corrections,
                Some(&self.root),
                stop,
            )?;
        }
        // A mosaic's first stack decides the panel its canvas is laid out
        // around, and every later stack follows it.
        let decided;
        let request = match request.is_mosaic() {
            true => {
                decided = Request {
                    anchor: match laid_out {
                        Some(anchor) => anchor,
                        None => scan.central_panel(&request.panels),
                    },
                    ..request.clone()
                };
                psf_studio_core::tools::write_json_atomic(&self.request_path(), &decided)?;
                &decided
            }
            false => request,
        };
        let target = scan.select_target(request, updating_mosaic)?;
        // A mosaic's lights are those of every panel.
        let lights: Vec<&FrameMeta> = scan
            .lights
            .iter()
            .filter(|light| {
                let name = target_name(light);
                if request.is_mosaic() {
                    request.panel_number(&name).is_some()
                } else {
                    same_name(&name, &target.name)
                }
            })
            .collect();

        progress(Progress::Reading(
            "Sorting the calibration frames".to_string(),
        ));
        let mut index = rusqlite::Connection::open(self.index_path())
            .map_err(|error| format!("Opening the workspace's index: {error}"))?;
        let _ = index.busy_timeout(Duration::from_secs(30));
        let library =
            sync_index(&mut index, &scan).map_err(|error| format!("Indexing frames: {error:#}"))?;
        let ids = light_ids(&mut index, &lights)
            .map_err(|error| format!("Indexing light frames: {error:#}"))?;

        let mut outcome = Outcome {
            request: request.clone(),
            finished_at: 0,
            inputs: scan.seen.clone(),
            target: target.name.clone(),
            channels: Vec::new(),
            failed: Vec::new(),
            calibration_frames: scan.calibration_counts(),
            unreadable: scan.unreadable.len(),
            set_aside: scan.set_aside,
            removed: Vec::new(),
        };
        let mut kept = HashSet::new();
        // The telescopes the picture's lights are from.
        let telescopes = match request.stacking.telescopes {
            Telescopes::Fuse => {
                let stacked: Vec<&FrameMeta> = lights
                    .iter()
                    .copied()
                    .filter(|light| {
                        target.channels.iter().any(|channel| {
                            !request.leaves_out(channel)
                                && same_filter(&filter_name(light), &channel.filter)
                        })
                    })
                    .collect();
                Some(self.picture_telescopes(
                    request,
                    &stacked,
                    options.catalogs.as_deref(),
                    stop,
                    &mut |doing| progress(Progress::Reading(doing)),
                )?)
            }
            Telescopes::Together => None,
        }
        .filter(|telescopes| telescopes.lights.len() > 1);
        if telescopes.is_some() && request.is_mosaic() && stacked_before {
            self.keep_mosaic_frame(
                &target,
                request,
                options.catalogs.as_deref(),
                &mut |doing| progress(Progress::Reading(doing)),
            )?;
        }
        let mut waiting: Vec<Stacked> = Vec::new();
        if target
            .channels
            .iter()
            .all(|channel| request.leaves_out(channel))
        {
            return Err(format!(
                "Every filter of {} is left out: choose at least one to stack",
                display_target(&target.name)
            ));
        }
        let label = |channel: &ChannelSummary| {
            channel
                .filter
                .clone()
                .unwrap_or_else(|| NO_FILTER.to_string())
        };
        progress(Progress::Filters(
            target
                .channels
                .iter()
                .filter(|channel| !request.leaves_out(channel))
                .map(|channel| FilterPlan {
                    filter: label(channel),
                    frames: channel.frames,
                    exposure_seconds: channel.exposure_seconds,
                })
                .collect(),
        ));
        for channel in &target.channels {
            if stop.requested() {
                return Err(STOPPED.to_string());
            }
            // A filter left out has no stack: one built by an earlier run
            // is removed with the stacks of filters that are gone.
            if request.leaves_out(channel) {
                continue;
            }
            let frames: Vec<&FrameMeta> = lights
                .iter()
                .copied()
                .filter(|light| same_filter(&filter_name(light), &channel.filter))
                .collect();
            let name = stack_name(&target.name, channel);
            kept.insert(name.clone());
            let build = ChannelBuild {
                workspace: self,
                index: self.index_path(),
                request,
                options: &options,
                library: &library,
                filter: channel.filter.clone(),
                name,
                folder: self.stacks(),
                panels: request.panels.clone(),
                reference_of: None,
                stacked: scan.stacked_lights,
                ids: &ids,
                stop,
            };
            let filter = label(channel);
            let mut doing = |doing: String| {
                progress(Progress::Filter {
                    filter: filter.clone(),
                    doing,
                })
            };
            // A mosaic's stack tells its panels apart by their lights.
            let absent: Vec<&str> = request
                .panels
                .iter()
                .filter(|panel| {
                    !frames
                        .iter()
                        .any(|light| same_name(&target_name(light), panel.trim()))
                })
                .map(String::as_str)
                .collect();
            if let Some(telescopes) = &telescopes {
                let pieces = telescopes.pieces(request, &frames);
                match build.run_pieces(pieces, &mut kept, &mut doing) {
                    Ok(Some(stacks)) => {
                        doing("stacked. It is placed with the other filters next".to_string());
                        waiting.push(Stacked {
                            label: filter,
                            build,
                            stacks,
                            notes: absent_note(&absent).into_iter().collect(),
                        });
                    }
                    Ok(None) => return Err(STOPPED.to_string()),
                    Err(error) => {
                        let result = outcome.take(channel.filter.clone(), Err(error));
                        progress(Progress::Ended { filter, result });
                    }
                }
                continue;
            }
            let built = build.run(&frames, &mut doing);
            let Some(built) = built.transpose() else {
                return Err(STOPPED.to_string());
            };
            let result = outcome.take(channel.filter.clone(), built);
            progress(Progress::Ended { filter, result });
        }
        if !waiting.is_empty() {
            let canvas = self.canvas_of(&mut waiting, &target.name, &options, stop, progress)?;
            let mut on_canvas = false;
            for filter in waiting {
                let label = filter.label.clone();
                let channel = filter.build.filter.clone();
                let placed = filter.place(canvas.as_ref(), &mut kept, &mut |doing| {
                    progress(Progress::Filter {
                        filter: label.clone(),
                        doing,
                    })
                });
                let Some(placed) = placed.transpose() else {
                    return Err(STOPPED.to_string());
                };
                if let Some(canvas) = &canvas
                    && placed.is_ok()
                    && !on_canvas
                {
                    self.keep_canvas(&target.name, request, canvas)?;
                    on_canvas = true;
                }
                let result = outcome.take(channel, placed);
                progress(Progress::Ended {
                    filter: label,
                    result,
                });
            }
        }
        if !unsolved.is_empty() {
            for channel in &mut outcome.channels {
                channel.notes.push(format!(
                    "Left out {} lights whose positions could not be solved. The first was {}.",
                    unsolved.len(),
                    unsolved[0].display()
                ));
            }
        }
        outcome.removed = self.remove_other_stacks(&kept);
        outcome.finished_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64);
        if outcome.channels.is_empty() {
            return Err(match outcome.failed.as_slice() {
                [] => "No light frames were found".to_string(),
                failed => failed
                    .iter()
                    .map(|channel| {
                        format!(
                            "{}: {}",
                            channel.filter.as_deref().unwrap_or("No filter"),
                            channel.error
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            });
        }
        Ok(outcome)
    }

    /// The canvas the stacks of `filters` are placed on: the one the
    /// picture has, or one laid out for the stacks now. `None` when no
    /// stack could be plate solved.
    ///
    /// A picture with stacks from before it had a canvas stays on the
    /// pixels of its first filter's stack. The caller keeps the canvas once
    /// a filter has its stack: a run in which every filter fails, as when a
    /// stack cannot be plate solved, leaves the next run to lay it out.
    fn canvas_of(
        &self,
        filters: &mut [Stacked],
        target: &str,
        options: &RunOptions,
        stop: &Stop,
        progress: &mut (dyn FnMut(Progress) + Send),
    ) -> Result<Option<SharedCanvas>, String> {
        let request = filters[0].build.request;
        if let Some(kept) = self.kept_canvas(target, request) {
            return Ok(Some(kept));
        }
        for filter in filters.iter_mut() {
            for part in &mut filter.stacks.parts {
                if stop.requested() {
                    return Err(STOPPED.to_string());
                }
                // A stack that cannot be solved is reported when its
                // filter is placed.
                let _ = crate::fuse::solve_part(
                    &mut part.part,
                    &fuse_with(options.catalogs.as_deref()),
                    &mut |doing| {
                        progress(Progress::Filter {
                            filter: filter.label.clone(),
                            doing,
                        })
                    },
                );
            }
        }
        let mut solved: Vec<&StackPart> = Vec::new();
        let mut before = None;
        for filter in filters.iter() {
            for (at, part) in filter.stacks.parts.iter().enumerate() {
                if part.part.solution.is_some() {
                    if before.is_none() && filter.stacks.before == Some(at) {
                        before = Some(solved.len());
                    }
                    solved.push(&part.part);
                }
            }
        }
        if solved.is_empty() {
            return Ok(None);
        }
        let most = crate::fuse::largest_canvas(
            filters
                .iter()
                .map(|filter| filter.stacks.parts.len())
                .max()
                .unwrap_or(1),
            1,
        );
        let canvas = SharedCanvas::lay_out(&solved, request.cover(), before, most)?;
        Ok(Some(canvas))
    }

    /// Remove the stacks, records and checkpoints of filters the inputs no
    /// longer have. Only files this module wrote are removed.
    fn remove_other_stacks(&self, kept: &HashSet<String>) -> Vec<String> {
        let mut removed = Vec::new();
        let Ok(entries) = std::fs::read_dir(self.work()) else {
            return removed;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let Some(name) = file.strip_suffix(".built.json") else {
                continue;
            };
            if kept.contains(name) {
                continue;
            }
            let _ = std::fs::remove_file(entry.path());
            if let Some(name) = name.strip_suffix(PLACED) {
                let stack = format!("{name}.fits");
                if std::fs::remove_file(self.placed().join(&stack)).is_ok() {
                    removed.push(stack);
                }
                continue;
            }
            let stack = format!("{name}.fits");
            let _ = std::fs::remove_file(self.parts().join(&stack));
            if std::fs::remove_file(self.stacks().join(&stack)).is_ok() {
                removed.push(stack);
            }
            let _ = std::fs::remove_file(self.work().join(format!("{name}.clipped.fits")));
        }
        removed.sort();
        removed
    }
}

/// What the record of a placed stack has after the stack's name.
const PLACED: &str = ".placed";

/// The error a stopped run ends with.
pub const STOPPED: &str = "Stopped";

/// A stack's file name without its extension: the target and the filter, so
/// PSF Studio reads the channel from the name when the FILTER header does
/// not give it. Lights without a filter are luminance, or one-shot color.
fn stack_name(target: &str, channel: &ChannelSummary) -> String {
    let target = if target.is_empty() { "stack" } else { target };
    let filter = match &channel.filter {
        Some(filter) => filter.as_str(),
        None if channel.one_shot_color => "OSC",
        None => "L",
    };
    crate::hosted::sanitize_component(&format!("{target}_{filter}"))
}

/// Bring the index up to date with the calibration frames of a scan: new
/// and changed frames are recorded, and the records of frames no longer in
/// the inputs are forgotten with the masters built from them. Returns a
/// digest of the calibration frames, which changes when any of them does.
fn sync_index(index: &mut rusqlite::Connection, scan: &Scan) -> anyhow::Result<String> {
    crate::calibration::ensure_schema(index)?;
    index.execute_batch(
        "CREATE TABLE IF NOT EXISTS workspace_light (
             id   INTEGER PRIMARY KEY AUTOINCREMENT,
             path TEXT NOT NULL UNIQUE
         );",
    )?;
    {
        let transaction = index.transaction()?;
        crate::calibration::import_calibration_frames(&transaction, &scan.calibration, None)?;
        transaction.commit()?;
    }
    let present: HashSet<String> = scan
        .calibration
        .iter()
        .map(|frame| frame.path.to_string_lossy().into_owned())
        .collect();
    let recorded: Vec<(String, String, String)> = {
        let mut statement = index.prepare(
            "SELECT frame_uuid, source_path, source_fingerprint
             FROM psf_guard_calibration_frame ORDER BY source_path",
        )?;
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?
    };
    let gone: Vec<String> = recorded
        .iter()
        .filter(|(_, path, _)| !present.contains(path))
        .map(|(uuid, _, _)| uuid.clone())
        .collect();
    crate::calibration::forget_frames(index, &gone)?;
    let mut digest = Sha256::new();
    for (_, path, fingerprint) in recorded
        .iter()
        .filter(|(_, path, _)| present.contains(path))
    {
        digest.update(path.as_bytes());
        digest.update([0]);
        digest.update(fingerprint.as_bytes());
        digest.update([0]);
    }
    Ok(hex(&digest.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Each light's number in the index. A light keeps its number from run to
/// run, which is how a checkpoint recognizes the frames it already holds.
fn light_ids(
    index: &mut rusqlite::Connection,
    lights: &[&FrameMeta],
) -> anyhow::Result<HashMap<PathBuf, i32>> {
    let transaction = index.transaction()?;
    let mut ids = HashMap::with_capacity(lights.len());
    {
        let mut insert =
            transaction.prepare("INSERT OR IGNORE INTO workspace_light (path) VALUES (?1)")?;
        let mut select = transaction.prepare("SELECT id FROM workspace_light WHERE path = ?1")?;
        for light in lights {
            let path = light.path.to_string_lossy();
            insert.execute([path.as_ref()])?;
            let id: i32 = select.query_row([path.as_ref()], |row| row.get(0))?;
            ids.insert(light.path.clone(), id);
        }
    }
    transaction.commit()?;
    Ok(ids)
}

/// One filter's build.
struct ChannelBuild<'a> {
    workspace: &'a Workspace,
    /// The index's file. The calibration plan reads it on a connection of
    /// its own, on the thread that builds the masters.
    index: PathBuf,
    request: &'a Request,
    options: &'a RunOptions,
    library: &'a str,
    filter: Option<String>,
    /// The stack's file name without its extension.
    name: String,
    /// The folder the stack is written in.
    folder: PathBuf,
    /// The mosaic's panels the lights are of. Lights of two panels or more
    /// are stacked on a canvas that covers those panels.
    panels: Vec<String>,
    /// An earlier stack of the filter whose reference frame this build
    /// keeps when it has no stack of its own yet: the filter's one stack
    /// from before its lights were sorted by telescope. The stack then
    /// stays on the pixels the picture is edited on.
    reference_of: Option<&'a BuiltRecord>,
    /// Whether the lights are stacked images: they are calibrated already,
    /// and frame selection, which compares a night's frames, does not
    /// judge them.
    stacked: bool,
    ids: &'a HashMap<PathBuf, i32>,
    stop: &'a Stop,
}

impl ChannelBuild<'_> {
    fn stack_path(&self) -> PathBuf {
        self.folder.join(format!("{}.fits", self.name))
    }

    /// How the lights are calibrated: as the request says, except that
    /// stacked images, which are calibrated already, are stacked as they
    /// are.
    fn calibration(&self) -> CalibrationMode {
        match self.stacked {
            true => CalibrationMode::Off,
            false => self.request.calibration,
        }
    }

    /// Build the stack of each of `pieces`, the filter's lights sorted by
    /// telescope. `kept` hears each stack's name, so its files stay.
    /// Returns the stacks and which of them the filter's stack was on the
    /// pixels of before, or `None` when the run was stopped.
    fn run_pieces(
        &self,
        pieces: Vec<Piece>,
        kept: &mut HashSet<String>,
        progress: &mut (dyn FnMut(String) + Send),
    ) -> Result<Option<TelescopeStacks>, String> {
        // The filter's stack from before this run: one telescope's stack,
        // all of the lights stacked together, or a fused stack.
        let one_stack = self.workspace.record(&self.name);
        let fused = self.workspace.fused_record(&self.name);
        let has = |piece: &Piece, path: &Path| piece.lights.iter().any(|light| light.path == path);
        let several = pieces.len() > 1;
        let mut stacks = Vec::with_capacity(pieces.len());
        for piece in &pieces {
            let label = piece.label.clone();
            // The stack of a filter with one telescope's lights is built
            // where it is without the others, so that adding a telescope
            // to the picture does not stack its lights again.
            let build = &ChannelBuild {
                index: self.index.clone(),
                filter: self.filter.clone(),
                name: match several {
                    true => format!("{}.{}", self.name, piece.file_part),
                    false => self.name.clone(),
                },
                folder: match several {
                    true => self.workspace.parts(),
                    false => self.folder.clone(),
                },
                panels: piece.panels.clone(),
                reference_of: one_stack.as_ref().filter(|_| several),
                ..*self
            };
            kept.insert(build.name.clone());
            let built = build
                .run(&piece.lights, &mut |doing| {
                    progress(format!("{label}: {doing}"))
                })
                .map_err(|error| format!("{label}: {error}"))?;
            let Some(stack) = built else {
                return Ok(None);
            };
            stacks.push(TelescopeStack {
                name: build.name.clone(),
                part: StackPart {
                    lights: Default::default(),
                    path: stack.path.clone(),
                    label,
                    hint: match piece.panels.len() > 1 {
                        true => mosaic_hint(&piece.lights, &stack.path, |light| {
                            target_name(light).to_lowercase()
                        }),
                        false => pointing_hint(&piece.lights, &stack.path),
                    },
                    solution: None,
                },
                stack,
            });
        }
        let before = match (&fused, &one_stack) {
            (Some(record), _) => record
                .parts
                .get(record.fused.grid)
                .and_then(|on| stacks.iter().position(|part| part.name == on.name)),
            (None, Some(record)) => record
                .lights
                .first()
                .and_then(|reference| pieces.iter().position(|piece| has(piece, &reference.path))),
            (None, None) => None,
        };
        Ok(Some(TelescopeStacks {
            parts: stacks,
            before,
        }))
    }

    fn stack_of(&self, record: BuiltRecord, frames: usize, built: bool) -> ChannelStack {
        ChannelStack {
            filter: self.filter.clone(),
            path: self.stack_path(),
            frames,
            accepted: record.accepted,
            rejected: record.rejected,
            exposure_seconds: record.exposure_seconds,
            calibration: record.calibration,
            built,
            notes: record.notes,
            fused: None,
        }
    }

    /// Build the filter's stack, or leave it when it is already built from
    /// these frames. `None` when the run was stopped.
    fn run(
        &self,
        lights: &[&FrameMeta],
        progress: &mut (dyn FnMut(String) + Send),
    ) -> Result<Option<ChannelStack>, String> {
        let work = self.workspace.work();
        let previous = self.workspace.record(&self.name);
        let method = self.request.stacking.method;
        let order = snr::StackFrameOrder::Capture;
        let mosaic = self.panels.len() > 1;
        let mut frames: Vec<PreparedFrame> = lights
            .iter()
            .map(|light| PreparedFrame {
                image_id: self.ids[&light.path],
                // A mosaic's frames carry their panel's number, which the
                // stack tells the panels apart by.
                target_id: self
                    .request
                    .panel_number(&target_name(light))
                    .filter(|_| mosaic)
                    .unwrap_or(TARGET_ID),
                acquired_date: light.timestamp,
                quality_score: None,
                source_fingerprint: source_fingerprint(&light.path),
                path: light.path.clone(),
                expected_target: None,
                exposure_seconds: light.exposure_s.unwrap_or(0.0),
                read_fingerprint: None,
            })
            .collect();
        frames.sort_by_key(|frame| (frame.acquired_date.unwrap_or(0), frame.image_id));

        let budget = crate::concurrency::plan_workers(
            None,
            &crate::concurrency::WorkerPolicy::default(),
            crate::concurrency::Priority::Interactive,
            crate::concurrency::probe_frame_pixels(&frames[0].path),
        );
        let pool = crate::concurrency::ComputePool::take("workspace-stack", budget.workers)
            .map_err(|error| error.to_string())?;

        // Frame selection leaves out the lights Seiza's scores mark as poor
        // against the filter's own, each panel of a mosaic on its own.
        let mut selection_notes = Vec::new();
        let mut selected_out = Vec::new();
        let selection = self.request.stacking.selection.filter(|_| !self.stacked);
        if let Some(selection) = selection {
            let Some(scores) =
                reference::scores(&frames, &work, &pool, self.stop, |done, count| {
                    progress(format!(
                        "measuring the lights for frame selection, {done} of {count}"
                    ));
                })
            else {
                return Ok(None);
            };
            let kept = select_lights(&frames, &scores, &selection, &mut selection_notes)?;
            let mut index = 0;
            frames.retain(|frame| {
                let keep = match &kept[index] {
                    Ok(()) => true,
                    Err(reason) => {
                        selected_out.push(RejectedFrame {
                            path: frame.path.clone(),
                            reason: reason.clone(),
                        });
                        false
                    }
                };
                index += 1;
                keep
            });
        }

        // The stack keeps its reference frame from one run to the next, so
        // new frames extend it. A first build, or one whose reference is
        // gone or changed, takes Seiza's choice.
        let kept_reference = previous
            .as_ref()
            .or(self.reference_of)
            .filter(|_| !mosaic)
            .and_then(|record| {
                let reference = record.lights.first()?;
                frames.iter().position(|frame| {
                    frame.path == reference.path
                        && frame.source_fingerprint == reference.fingerprint
                })
            });
        // Nights taken at another rotator angle cannot be aligned with the
        // reference, so the reference comes from the angle most frames share.
        // A mosaic's canvas takes frames at any angle, so their angles
        // are not read.
        let rotator: HashMap<PathBuf, reference::Orientation> = if mosaic {
            HashMap::new()
        } else {
            pool.install(|| {
                frames
                    .par_iter()
                    .filter_map(|frame| {
                        Some((frame.path.clone(), rotator_orientation(&frame.path)?))
                    })
                    .collect()
            })
        };
        let chosen = match kept_reference {
            Some(chosen) => Some(chosen),
            // A mosaic has no one reference frame, and its frames stay in
            // the order they were taken.
            None if mosaic => None,
            None if frames.len() >= 2 => {
                let Some(scores) =
                    reference::scores(&frames, &work, &pool, self.stop, |done, count| {
                        progress(format!("choosing a reference frame, {done} of {count}"));
                    })
                else {
                    return Ok(None);
                };
                let orientations: Vec<_> = frames
                    .iter()
                    .map(|frame| rotator.get(&frame.path).copied())
                    .collect();
                reference::choose_oriented(
                    &scores,
                    &orientations,
                    method.reference_rotation_margin_degrees,
                )
                .index
            }
            None => None,
        };
        if let Some(chosen) = chosen {
            reference::reorder(&mut frames, chosen, order);
        }
        let rotation_note = turned_frames_note(&frames, &rotator);

        let built_lights: Vec<BuiltLight> = frames
            .iter()
            .map(|frame| BuiltLight {
                path: frame.path.clone(),
                fingerprint: frame.source_fingerprint.clone(),
            })
            .collect();
        let stacking_version = crate::hosted::SEIZA_STACKING_OUTPUT_VERSION.to_string();
        let same_request = |record: &BuiltRecord| {
            record.panels == self.panels
                && record.stacking_version == stacking_version
                && record.method == method.fingerprint()
                && record.calibration_mode == self.calibration()
                && record.lights == built_lights
                && self.stack_path().is_file()
        };
        if let Some(record) = previous.as_ref()
            && same_request(record)
            && record.calibration_library == self.library
        {
            // The same lights can follow from other selection limits: the
            // reasons are this run's.
            let mut record = record.clone();
            record
                .rejected
                .retain(|frame| !frame.reason.starts_with(SELECTED_OUT));
            record.rejected.extend(selected_out);
            return Ok(Some(self.stack_of(record, lights.len(), false)));
        }
        // Each panel of a mosaic is registered to the panel's best frame,
        // which Seiza's ranking of the panel's frames chooses.
        if mosaic {
            let Some(scores) =
                reference::scores(&frames, &work, &pool, self.stop, |done, count| {
                    progress(format!(
                        "choosing each panel's reference frame, {done} of {count}"
                    ));
                })
            else {
                return Ok(None);
            };
            let qualities = reference::panel_qualities(&frames, &scores);
            for (frame, quality) in frames.iter_mut().zip(qualities) {
                frame.quality_score = quality;
            }
        }

        let group = PreparedGroup {
            index: 0,
            mosaic,
            mosaic_panels: self
                .panels
                .iter()
                .filter_map(|panel| self.request.panel_number(panel))
                .collect(),
            mosaic_anchor: self
                .request
                .anchor
                .as_deref()
                .and_then(|anchor| self.request.panel_number(anchor)),
            calibration: self.calibration(),
            flat_star_masking: crate::calibration::flat_star_masking_enabled(),
            overscan: crate::calibration::overscan::geometry_for_path(&frames[0].path),
            filters: crate::calibration::rig_filters::for_path(&frames[0].path),
            frames,
            comet: None,
            fusion: None,
        };
        progress("matching calibration frames".to_string());
        let watch = {
            // The callback is shared with Seiza's threads; the sentence
            // waits here for this thread to pass it on.
            let said = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
            let report = said.clone();
            (
                crate::calibration::MasterBuildWatch {
                    report: Some(std::sync::Arc::new(move |progress| {
                        let progress: crate::calibration::MasterBuildProgress = progress;
                        *report.lock().expect("master progress") = Some(format!(
                            "building the master {}, {:.0}%",
                            kind_label(progress.kind),
                            progress.fraction * 100.0
                        ));
                    })),
                    stop: Some(self.stop.clone()),
                    ..Default::default()
                },
                said,
            )
        };
        let (watch, said) = watch;
        let masters = self.workspace.masters();
        let index = rusqlite::Connection::open(&self.index)
            .map_err(|error| format!("Opening the workspace's index: {error}"))?;
        let _ = index.busy_timeout(Duration::from_secs(30));
        let planned = &group;
        let calibrated = std::thread::scope(|scope| {
            let planning = scope.spawn(|| {
                pool.install(move || {
                    channel::calibrate(
                        channel::MasterSource {
                            catalog: &index,
                            masters_root: &masters,
                            directory_tree: None,
                        },
                        planned,
                        watch,
                        self.stop,
                    )
                })
            });
            while !planning.is_finished() {
                if let Some(sentence) = said.lock().expect("master progress").take() {
                    progress(sentence);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            planning.join()
        })
        .map_err(|_| "Matching calibration frames stopped unexpectedly".to_string())?;
        let Some(channel::ChannelCalibration {
            plan,
            applied,
            fingerprint: calibration_fingerprint,
        }) = calibrated?
        else {
            return Ok(None);
        };
        // The calibration frames changed, but not the ones these lights
        // use: the stack stands.
        if let Some(record) = previous.as_ref()
            && same_request(record)
            && record.calibration_fingerprint == calibration_fingerprint
        {
            let record = BuiltRecord {
                calibration_library: self.library.to_string(),
                ..record.clone()
            };
            psf_studio_core::tools::write_json_atomic(
                &self.workspace.record_path(&self.name),
                &record,
            )?;
            return Ok(Some(self.stack_of(record, group.frames.len(), false)));
        }

        let filter_key = self.name.clone();
        let scoring = StackScoringSettings::default();
        let identity = integrate::CheckpointIdentity {
            target_id: TARGET_ID,
            filter_name: filter_key,
            exposure_group_key: None,
        };
        let place = channel::CheckpointPlace {
            stack_root: &work,
            database_id: INDEX_NAME,
            identity: &identity,
        };
        let resumed = channel::resume_checkpoint(
            place,
            &group,
            channel::ChannelSettings {
                accepted_only: false,
                scoring,
                method,
                order,
            },
            &calibration_fingerprint,
        );
        let mut events = Reporter {
            panels: &self.request.panels,
            progress,
            total: group.frames.len(),
            paths: group
                .frames
                .iter()
                .map(|frame| (frame.image_id, frame.path.clone()))
                .collect(),
            decisions: BTreeMap::new(),
            exposures: group
                .frames
                .iter()
                .map(|frame| (frame.image_id, frame.exposure_seconds))
                .collect(),
            notes: Vec::new(),
            frame_time: None,
            said: Instant::now() - PROGRESS_INTERVAL,
        };
        for note in &selection_notes {
            events.note(note);
        }
        if let Some(note) = &rotation_note {
            events.note(note);
        }
        if self.stacked {
            events.note(STACKED_LIGHTS_NOTE);
        }
        if let Some(reason) = resumed.restacked {
            events
                .notes
                .push(format!("Every frame was stacked again: {reason}"));
        }
        let outputs = integrate::ChannelOutputs {
            filter: self.filter.clone(),
            fits: self.stack_path(),
            clipped: work.join(format!("{}.clipped.fits", self.name)),
            maps: crate::stacking::maps::stack_maps_path_beside(&self.stack_path()),
            checkpoint_context: place.context_path(),
            checkpoint_manifest: place.manifest_path(),
            scratch: work.join("scratch"),
            mosaic_scratch: work.join("mosaic"),
        };
        let policy = crate::concurrency::WorkerPolicy::default();
        // A mosaic that cannot be planned from its frames fails before any
        // frame is stacked.
        if mosaic {
            crate::stacking::mosaic::panel_references(&group, method.bayer_drizzle)?;
        }
        let integrated = integrate::integrate_channel(
            integrate::ChannelWork {
                job_id: &self.name,
                group: &group,
                plan: &plan,
                checkpoint: resumed.checkpoint,
                accepted_only: false,
                scoring,
                method,
                gpu: self.options.gpu,
                order,
                calibration_fingerprint: &calibration_fingerprint,
                identity: identity.clone(),
                orientation: if mosaic {
                    integrate::Orientation::MosaicCanvas
                } else {
                    integrate::Orientation::Reference { anchor: None }
                },
                outputs,
                pool: &pool,
                threads: execution::ThreadBudget::from_total(budget.workers),
                available_memory: crate::concurrency::available_memory_bytes(),
                worker_policy: &policy,
                cancel: self.stop,
            },
            &mut events,
        );
        let _ = std::fs::remove_dir_all(work.join("scratch"));
        match integrated.map_err(|error| error.to_string())? {
            integrate::ChannelOutcome::Built(_) => {}
            integrate::ChannelOutcome::Cancelled => return Ok(None),
        }
        let (accepted, exposure_seconds, mut rejected) = events.totals();
        rejected.extend(selected_out);
        let record = BuiltRecord {
            panels: self.panels.clone(),
            stacking_version,
            method: method.fingerprint(),
            calibration_mode: self.calibration(),
            calibration_library: self.library.to_string(),
            calibration_fingerprint,
            lights: built_lights,
            accepted,
            rejected,
            exposure_seconds,
            calibration: applied,
            notes: events.notes,
        };
        psf_studio_core::tools::write_json_atomic(
            &self.workspace.record_path(&self.name),
            &record,
        )?;
        Ok(Some(self.stack_of(record, lights.len(), true)))
    }
}

impl Stacked<'_> {
    /// The filter's stack on `canvas`: its telescopes' stacks fused, or its
    /// one stack placed there. What is already made from these stacks is
    /// left. `None` when the run was stopped.
    ///
    /// A stack with the canvas's pixel scale stays on its own pixels, and
    /// so does a filter's one stack when it cannot be placed: registration
    /// on stars may still line it up with the others.
    fn place(
        self,
        canvas: Option<&SharedCanvas>,
        kept: &mut HashSet<String>,
        progress: &mut (dyn FnMut(String) + Send),
    ) -> Result<Option<ChannelStack>, String> {
        let build = &self.build;
        let mut parts = self.stacks.parts;
        let workspace = build.workspace;
        let single = parts.len() == 1;
        if single {
            let part = &parts[0].part;
            let scale = match &part.solution {
                Some(solved) => Some(solved.wcs.scale_arcsec_per_px()),
                None => part.hint.scale_arcsec_per_pixel,
            };
            if canvas.is_some_and(|canvas| scale.is_some_and(|scale| canvas.leaves(scale))) {
                return Ok(parts.pop().map(|part| part.stack));
            }
        }
        let (record_name, output) = if single {
            let folder = workspace.placed();
            std::fs::create_dir_all(&folder)
                .map_err(|error| format!("Creating {}: {error}", folder.display()))?;
            (
                format!("{}{PLACED}", build.name),
                folder.join(format!("{}.fits", build.name)),
            )
        } else {
            (build.name.clone(), build.stack_path())
        };
        let from: Vec<FusedFrom> = parts
            .iter()
            .map(|part| FusedFrom {
                name: part.name.clone(),
                fingerprint: source_fingerprint(&part.stack.path),
            })
            .collect();
        let fused_with = crate::fuse::made_with();
        let up_to_date = workspace.fused_record(&record_name).filter(|record| {
            record.fused_with == fused_with
                && record.parts == from
                && canvas.is_some()
                && record.fused.canvas.as_ref() == canvas
                && output.is_file()
        });
        let (fused, built) = match up_to_date {
            Some(record) => (record.fused, false),
            None => {
                let inputs: Vec<StackPart> = parts.iter().map(|part| part.part.clone()).collect();
                let options = crate::fuse::FuseOptions {
                    catalogs: build.options.catalogs.as_deref(),
                    canvas,
                    ..crate::fuse::FuseOptions::default()
                };
                let fused =
                    crate::fuse::fuse_stacks(&inputs, &output, &options, build.stop, progress);
                let fused = match fused {
                    Ok(Some(fused)) => fused,
                    Ok(None) => return Ok(None),
                    Err(error) if single => {
                        let mut stack = parts.remove(0).stack;
                        stack.notes.push(format!(
                            "{error}. It stays on its own pixels, and is lined up with the other \
                             filters on stars alone."
                        ));
                        return Ok(Some(stack));
                    }
                    Err(error) => {
                        return Err(format!(
                            "{error}. To stack the telescopes' lights as one stack, choose Stack \
                             together under Lights from several telescopes"
                        ))
                    }
                };
                psf_studio_core::tools::write_json_atomic(
                    &workspace.record_path(&record_name),
                    &FusedRecord {
                        fused_with,
                        parts: from,
                        fused: fused.clone(),
                    },
                )?;
                if !single {
                    // A stack of all the lights together had a clipping
                    // map, which is not this stack's.
                    let map = format!("{}.clipped.fits", build.name);
                    let _ = std::fs::remove_file(workspace.work().join(map));
                }
                (fused, true)
            }
        };
        kept.insert(record_name);
        let mut notes = vec![fused.sentence()];
        notes.extend(fused.notes.iter().cloned());
        notes.extend(self.notes);
        let mut stack = ChannelStack {
            filter: build.filter.clone(),
            path: output,
            frames: 0,
            accepted: 0,
            rejected: Vec::new(),
            exposure_seconds: 0.0,
            calibration: parts[fused.grid.min(parts.len() - 1)]
                .stack
                .calibration
                .clone(),
            built,
            notes,
            fused: Some(fused),
        };
        for part in parts {
            let (label, built) = (part.part.label, part.stack);
            stack.frames += built.frames;
            stack.accepted += built.accepted;
            stack.exposure_seconds += built.exposure_seconds;
            stack.rejected.extend(built.rejected);
            stack.built |= built.built;
            stack
                .notes
                .extend(built.notes.iter().map(|note| format!("{label}: {note}")));
        }
        Ok(Some(stack))
    }
}

/// Fusion with the star catalog in `catalogs`.
fn fuse_with(catalogs: Option<&Path>) -> crate::fuse::FuseOptions<'_> {
    crate::fuse::FuseOptions {
        catalogs,
        ..crate::fuse::FuseOptions::default()
    }
}

/// What a person should know when the fused mosaic of a filter has no
/// lights of the panels `absent`.
fn absent_note(absent: &[&str]) -> Option<String> {
    (!absent.is_empty()).then(|| {
        format!(
            "No light frames of this filter were found for {}. That part of the picture is empty \
             unless another panel covers it.",
            absent.join(" and ")
        )
    })
}

/// The frame of one of a panel's `lights`: one that was solved before and
/// has not changed, or the first of two that can be plate solved now.
fn solved_light(
    lights: &[&FrameMeta],
    kept: &[SolvedLight],
    catalogs: Option<&Path>,
) -> Option<SolvedLight> {
    let known = |light: &&&FrameMeta| {
        kept.iter()
            .find(|solved| solved.path == light.path)
            .filter(|solved| solved.fingerprint == source_fingerprint(&light.path))
    };
    if let Some(solved) = lights.iter().find_map(|light| known(&light)) {
        return Some(solved.clone());
    }
    lights.iter().take(2).find_map(|light| {
        let mut part = StackPart {
            lights: Default::default(),
            path: light.path.clone(),
            label: target_name(light),
            hint: pointing_hint(&[*light], &light.path),
            solution: None,
        };
        crate::fuse::solve_part(&mut part, &fuse_with(catalogs), &mut |_| {})
            .inspect_err(|error| tracing::warn!("{error}"))
            .ok()?;
        Some(SolvedLight {
            path: light.path.clone(),
            fingerprint: source_fingerprint(&light.path),
            frame: Canvas::of(&part.solution?),
        })
    })
}

/// The rotator angle a frame's header records, as an orientation the
/// reference choice can group frames by. A workspace has no plate solves, so
/// this is the only orientation it knows before the frames are aligned.
fn rotator_orientation(path: &Path) -> Option<reference::Orientation> {
    let header = seiza_image_io::read_header(path).ok()?;
    ["ROTATANG", "ROTATOR"]
        .iter()
        .find_map(|wanted| {
            header
                .cards
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .and_then(|(_, value)| value.as_f64())
                .filter(|angle| angle.is_finite())
        })
        .map(|angle| (angle, false))
}

/// A sentence for the stack's notes when the headers show frames turned too
/// far from the reference frame, which is first in `frames`, to align with
/// it.
fn turned_frames_note(
    frames: &[PreparedFrame],
    rotator: &HashMap<PathBuf, reference::Orientation>,
) -> Option<String> {
    let limit = seiza_stacking::FrameAcceptanceCriteria::default().maximum_rotation_degrees;
    let (reference, _) = *rotator.get(&frames.first()?.path)?;
    let turned = frames
        .iter()
        .filter_map(|frame| rotator.get(&frame.path))
        .filter(|(angle, _)| crate::hosted::wrap_half_turn(angle - reference).abs() > limit)
        .count();
    (turned > 0).then(|| {
        format!(
            "{turned} of {} frames were taken with the rotator more than {limit:.0}\u{b0} from \
             the reference frame's angle. Frames turned that far cannot be aligned with the \
             reference frame, so the stack leaves them out",
            frames.len()
        )
    })
}

fn kind_label(kind: CalibrationKind) -> &'static str {
    match kind {
        CalibrationKind::Bias => "bias",
        CalibrationKind::Dark => "dark",
        CalibrationKind::DarkFlat => "dark flat",
        CalibrationKind::Flat => "flat",
    }
}

/// What a stack's build reports, turned into progress sentences and the
/// totals of the finished stack.
struct Reporter<'a> {
    panels: &'a [String],
    progress: &'a mut (dyn FnMut(String) + Send),
    total: usize,
    paths: HashMap<i32, PathBuf>,
    exposures: HashMap<i32, f64>,
    /// Each frame's latest decision, by its number.
    decisions: BTreeMap<i32, StackFrameDecision>,
    notes: Vec<String>,
    /// How long a frame takes, from the batches so far.
    frame_time: Option<Duration>,
    said: Instant,
}

impl Reporter<'_> {
    fn note(&mut self, note: &str) {
        if !self.notes.iter().any(|existing| existing == note) {
            self.notes.push(note.to_string());
        }
    }

    /// Frames in the stack, their exposure time, and the frames left out.
    fn totals(&self) -> (usize, f64, Vec<RejectedFrame>) {
        let mut accepted = 0;
        let mut exposure = 0.0;
        let mut rejected = Vec::new();
        for (id, decision) in &self.decisions {
            if decision.disposition == "rejected" {
                rejected.push(RejectedFrame {
                    path: self.paths.get(id).cloned().unwrap_or_default(),
                    reason: decision.reason.clone().unwrap_or_default(),
                });
            } else {
                accepted += 1;
                exposure += self.exposures.get(id).copied().unwrap_or(0.0);
            }
        }
        (accepted, exposure, rejected)
    }
}

impl ChannelEvents for Reporter<'_> {
    fn panel_label(&self, id: i32) -> String {
        self.panels
            .get(id.saturating_sub(1) as usize)
            .cloned()
            .unwrap_or_else(|| format!("panel {id}"))
    }

    fn calibration_note(&mut self, note: String) {
        self.note(&note);
    }

    fn resume_note(&mut self, note: &str) {
        self.note(note);
    }

    fn checkpoint_unusable(&mut self, why: &str) {
        self.note(&format!("Every frame was stacked again: {why}"));
    }

    fn frames_restored(&mut self, restored: RestoredFrames) {
        self.decisions = restored
            .frames
            .into_iter()
            .map(|decision| (decision.image_id, decision))
            .collect();
    }

    fn frame(&mut self, decision: StackFrameDecision, _exposure_seconds: f64) {
        self.decisions.insert(decision.image_id, decision);
        let done = self.decisions.len();
        if self.said.elapsed() >= PROGRESS_INTERVAL || done == self.total {
            self.said = Instant::now();
            (self.progress)(format!("stacking frame {done} of {}", self.total));
        }
    }

    fn snr(&mut self, _: snr::ProgressiveSnr) {}

    fn phase(&mut self, phase: String, final_pass: Option<FinalPassProgress>) {
        // The final pass reports every frame; one sentence a second is
        // enough.
        if final_pass.is_some() && self.said.elapsed() < PROGRESS_INTERVAL {
            return;
        }
        self.said = Instant::now();
        (self.progress)(phase);
    }

    fn integrated_fractions(&mut self, _: Vec<f32>) {}

    fn sky_orientation(&mut self, _: StackSkyOrientation) {}

    fn live(&mut self, _: &seiza_stacking::LiveStacker, _: u32, _: bool) {}

    /// Frames for the next batch: about a progress interval's worth, so
    /// the sentence keeps moving and a stop is noticed soon.
    fn batch_frames(&self) -> usize {
        self.frame_time.map_or(1, |frame| {
            (PROGRESS_INTERVAL.as_secs_f64() / frame.as_secs_f64().max(0.001))
                .floor()
                .max(1.0) as usize
        })
    }

    fn observe_batch(&mut self, elapsed: Duration, frames: usize) {
        if frames > 0 {
            self.frame_time = Some(elapsed / frames as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mosaic is named for what its panels' names share, and stacks
    /// each filter's lights of every panel as one target.
    #[test]
    fn a_mosaic_is_one_target_made_of_its_panels() {
        let names =
            |names: &[&str]| -> Vec<String> { names.iter().map(|name| name.to_string()).collect() };
        for (panels, name) in [
            (
                names(&[
                    "Heart and Soul Nebula Panel 1",
                    "Heart and Soul Nebula Panel 2",
                ]),
                "Heart and Soul Nebula",
            ),
            (names(&["M31 p1", "M31 p2", "M31 p3"]), "M31"),
            (names(&["Veil-Panel_1", "veil-panel_2"]), "Veil"),
            (names(&["Sh2-240 p2", "Sh2-240 p7"]), "Sh2-240"),
            // A name that only ends in the letter is not cut.
            (names(&["Deep 1", "Deep 2"]), "Deep"),
            (names(&["M42", "NGC 1977"]), "Mosaic"),
            (names(&["M42", "M43"]), "Mosaic"),
            (names(&["IC 1805 Panel 10", "IC 1805 Panel 11"]), "IC 1805"),
            (names(&["Rosette", "Rosette East"]), "Rosette"),
            (names(&[]), "Mosaic"),
        ] {
            assert_eq!(mosaic_name(&panels), name, "{panels:?}");
        }

        let channel = |filter: Option<&str>, frames: usize| ChannelSummary {
            filter: filter.map(str::to_string),
            frames,
            exposure_seconds: 60.0 * frames as f64,
            one_shot_color: false,
            matched: Some(MatchedLights {
                bias: frames,
                dark: frames,
                dark_flat: 0,
                flat: frames - 1,
            }),
            telescopes: Vec::new(),
        };
        let one = TargetSummary {
            name: "M31 Panel 1".to_string(),
            channels: vec![channel(Some("Ha"), 4), channel(Some("O3"), 2)],
        };
        let two = TargetSummary {
            name: "M31 Panel 2".to_string(),
            channels: vec![channel(Some("ha"), 3)],
        };
        let mosaic = TargetSummary::of_panels("M31".to_string(), &[&one, &two]);
        assert_eq!(mosaic.name, "M31");
        assert_eq!(
            mosaic
                .channels
                .iter()
                .map(|channel| (
                    channel.filter.as_deref(),
                    channel.frames,
                    channel.exposure_seconds,
                    channel.matched.map(|matched| matched.flat)
                ))
                .collect::<Vec<_>>(),
            [
                (Some("Ha"), 7, 420.0, Some(5)),
                (Some("O3"), 2, 120.0, Some(1))
            ]
        );

        let request = Request {
            panels: names(&["M31 Panel 1", " m31 panel 2 "]),
            ..Request::default()
        };
        assert!(request.is_mosaic());
        assert_eq!(request.panel_number("M31 PANEL 2"), Some(2));
        assert_eq!(request.panel_number("M31"), None);
        assert!(!Request::default().is_mosaic());
        // A request written before mosaics has no panels.
        let old: Request =
            serde_json::from_str(r#"{"inputs":["/frames"],"target":"M42"}"#).unwrap();
        assert!(old.panels.is_empty());
    }
    use crate::test_support::{noise, write_frame_with};

    /// A synthetic star field, the same for every frame.
    fn stars() -> Vec<(f64, f64, f64)> {
        let mut seed = 93_u64;
        let mut random = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u32
        };
        (0..500)
            .map(|_| {
                (
                    f64::from(random() % 640) - 20.0,
                    f64::from(random() % 480) - 20.0,
                    2_000.0 + f64::from(random() % 20_000),
                )
            })
            .collect()
    }

    const SIZE: (usize, usize) = (600, 440);

    /// A light of the star field, moved `shift` pixels, with the camera's
    /// 500 ADU offset and 200 ADU of dark signal under it.
    fn light(path: &Path, object: &str, minute: usize, shift: (f64, f64), seed: u64) {
        light_with(path, object, minute, shift, seed, &[]);
    }

    /// [`light`] with more header cards.
    fn light_with(
        path: &Path,
        object: &str,
        minute: usize,
        shift: (f64, f64),
        seed: u64,
        extra: &[&str],
    ) {
        light_of(path, object, minute, shift, seed, extra, &stars());
    }

    /// A light of `stars`, as [`light`] draws them.
    fn light_of(
        path: &Path,
        object: &str,
        minute: usize,
        shift: (f64, f64),
        seed: u64,
        extra: &[&str],
        stars: &[(f64, f64, f64)],
    ) {
        let mut image = vec![0.0_f64; SIZE.0 * SIZE.1];
        for &(sx, sy, amplitude) in stars {
            let (cx, cy) = (sx + shift.0, sy + shift.1);
            for dy in -5_i32..=5 {
                for dx in -5_i32..=5 {
                    let (x, y) = (cx.round() as i32 + dx, cy.round() as i32 + dy);
                    if x >= 0 && y >= 0 && (x as usize) < SIZE.0 && (y as usize) < SIZE.1 {
                        let (rx, ry) = (f64::from(x) - cx, f64::from(y) - cy);
                        image[y as usize * SIZE.0 + x as usize] +=
                            amplitude * (-(rx * rx + ry * ry) / 4.5).exp();
                    }
                }
            }
        }
        let object = format!("OBJECT  = '{object}'");
        let mut cards = vec![object.as_str()];
        cards.extend_from_slice(extra);
        write_frame_with(
            path,
            "LIGHT",
            SIZE,
            &format!("2026-09-09T04:{minute:02}:00"),
            &cards,
            |x, y| 900.0 + image[y * SIZE.0 + x] + 8.0 * noise(x, y, seed),
        );
    }

    /// Change a frame's FILTER card from Ha to O3, which is as long.
    fn make_oiii(path: &Path) {
        let mut bytes = std::fs::read(path).unwrap();
        let card = b"FILTER  = 'Ha'";
        let at = bytes
            .windows(card.len())
            .position(|window| window == card)
            .unwrap();
        bytes[at..at + card.len()].copy_from_slice(b"FILTER  = 'O3'");
        std::fs::write(path, bytes).unwrap();
    }

    fn calibration(folder: &Path) {
        std::fs::create_dir_all(folder).unwrap();
        for index in 0..3_u64 {
            write_frame_with(
                &folder.join(format!("bias-{index}.fits")),
                "BIAS",
                SIZE,
                &format!("2026-09-08T12:0{index}:00"),
                &[],
                |x, y| 500.0 + 4.0 * noise(x, y, 100 + index),
            );
            write_frame_with(
                &folder.join(format!("dark-{index}.fits")),
                "DARK",
                SIZE,
                &format!("2026-09-08T13:0{index}:00"),
                &[],
                |x, y| 700.0 + 4.0 * noise(x, y, 200 + index),
            );
            write_frame_with(
                &folder.join(format!("flat-{index}.fits")),
                "FLAT",
                SIZE,
                &format!("2026-09-08T14:0{index}:00"),
                &[],
                |x, y| 30_000.0 + 20.0 * noise(x, y, 300 + index),
            );
        }
    }

    #[test]
    fn frames_at_another_rotator_angle_do_not_supply_the_reference() {
        let folder = tempfile::tempdir().unwrap();
        // Two frames at 81°, three near 140°, and one with no rotator.
        let angles = [
            Some(81.25),
            Some(140.6),
            Some(81.25),
            Some(140.5),
            None,
            Some(140.9),
        ];
        let frames: Vec<PreparedFrame> = angles
            .iter()
            .enumerate()
            .map(|(index, angle)| {
                let path = folder.path().join(format!("light-{index}.fits"));
                let card = angle.map(|angle| format!("ROTATANG= {angle:20.2}"));
                let extra: Vec<&str> = card.iter().map(String::as_str).collect();
                write_frame_with(
                    &path,
                    "LIGHT",
                    (16, 12),
                    "2026-09-09T04:00:00",
                    &extra,
                    |_, _| 900.0,
                );
                PreparedFrame {
                    image_id: index as i32,
                    target_id: TARGET_ID,
                    acquired_date: None,
                    quality_score: None,
                    source_fingerprint: String::new(),
                    path,
                    expected_target: None,
                    exposure_seconds: 300.0,
                    read_fingerprint: None,
                }
            })
            .collect();
        let rotator: HashMap<PathBuf, reference::Orientation> = frames
            .iter()
            .filter_map(|frame| Some((frame.path.clone(), rotator_orientation(&frame.path)?)))
            .collect();
        assert_eq!(rotator.len(), 5);
        assert_eq!(rotator[&frames[0].path], (81.25, false));

        let orientations: Vec<_> = frames
            .iter()
            .map(|frame| rotator.get(&frame.path).copied())
            .collect();
        let (candidates, kept) = reference::orientation_candidates(&orientations, 1.0).unwrap();
        assert_eq!(candidates, [false, true, false, true, false, true]);
        assert_eq!(kept, 3);

        // With an 81° frame first, the three frames near 140° are turned too
        // far. With a 140° frame first, the two at 81° are.
        let note = turned_frames_note(&frames, &rotator).unwrap();
        assert!(note.starts_with("3 of 6 frames"), "{note}");
        let mut reordered = frames.clone();
        reordered.swap(0, 1);
        let note = turned_frames_note(&reordered, &rotator).unwrap();
        assert!(note.starts_with("2 of 6 frames"), "{note}");
        // Frames at one angle need no note, nor does a reference with no
        // rotator angle.
        assert_eq!(turned_frames_note(&reordered[..1], &rotator), None);
        reordered.swap(0, 4);
        assert_eq!(turned_frames_note(&reordered, &rotator), None);
    }

    #[test]
    fn frames_are_sorted_by_their_headers_into_targets_filters_and_calibration() {
        let folder = tempfile::tempdir().unwrap();
        let nested = folder.path().join("night one");
        std::fs::create_dir_all(&nested).unwrap();
        light(&nested.join("m42-ha-0.fits"), "M42", 0, (0.0, 0.0), 1);
        light(&nested.join("m42-ha-1.fits"), "m42 ", 1, (1.0, 0.0), 2);
        light(&nested.join("m42-o3-0.fits"), "M42", 2, (0.0, 1.0), 3);
        make_oiii(&nested.join("m42-o3-0.fits"));
        light(&folder.path().join("m43-0.fits"), "M43", 3, (0.0, 0.0), 4);
        calibration(&folder.path().join("calibration"));
        std::fs::write(folder.path().join("broken.fits"), b"not a frame").unwrap();
        std::fs::write(folder.path().join("notes.txt"), b"not a frame").unwrap();
        std::fs::create_dir_all(folder.path().join(".hidden")).unwrap();
        light(
            &folder.path().join(".hidden/m44.fits"),
            "M44",
            4,
            (0.0, 0.0),
            5,
        );
        // Frames set aside as rejects are not stacked.
        let rejects = nested.join("LIGHT_REJECT").join("rejected");
        std::fs::create_dir_all(&rejects).unwrap();
        light(&rejects.join("m42-ha-9.fits"), "M42", 9, (0.0, 0.0), 6);

        let inputs = [folder.path().to_path_buf()];
        let scan = scan(&inputs, &Stop::new(), &mut |_, _| {});
        let targets = scan.targets();
        assert_eq!(
            targets
                .iter()
                .map(|target| (target.name.as_str(), target.frames()))
                .collect::<Vec<_>>(),
            [("M42", 3), ("M43", 1)]
        );
        assert_eq!(
            targets[0]
                .channels
                .iter()
                .map(|channel| (channel.filter.as_deref(), channel.frames))
                .collect::<Vec<_>>(),
            [(Some("Ha"), 2), (Some("O3"), 1)]
        );
        assert_eq!(targets[0].channels[0].exposure_seconds, 600.0);
        assert_eq!(
            scan.calibration_counts(),
            CalibrationCounts {
                bias: 3,
                dark: 3,
                dark_flat: 0,
                flat: 3
            }
        );
        assert_eq!(scan.unreadable.len(), 1);
        assert_eq!(scan.set_aside, 1);
        assert_eq!(scan.frames_in(0), (4, 9));
        // Each frame counts for the input it was found in, and for the
        // first when two inputs have it.
        let apart = [
            nested.clone(),
            folder.path().join("calibration"),
            folder.path().to_path_buf(),
        ];
        let apart = super::scan(&apart, &Stop::new(), &mut |_, _| {});
        assert_eq!(
            [apart.frames_in(0), apart.frames_in(1), apart.frames_in(2)],
            [(3, 0), (0, 9), (1, 0)]
        );
        // Which lights the calibration frames match is known before a run.
        // The flats are Ha, so no O3 light has one.
        let mut matched = scan.targets();
        {
            let _settings = crate::test_support::POLICY_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            scan.match_calibration(&mut matched).unwrap();
        }
        assert_eq!(
            matched[0]
                .channels
                .iter()
                .map(|channel| channel.matched.unwrap())
                .map(|matched| (matched.bias, matched.dark, matched.flat))
                .collect::<Vec<_>>(),
            [(2, 2, 2), (1, 1, 0)]
        );
        // A folder of rejects a person chose is read.
        let chosen = super::scan(&[nested.join("LIGHT_REJECT")], &Stop::new(), &mut |_, _| {});
        assert_eq!((chosen.lights.len(), chosen.set_aside), (1, 0));

        // Two targets: the request says which.
        let unnamed = scan.target_of(&Request::default()).unwrap_err();
        assert!(unnamed.contains("M42, M43"), "{unnamed}");
        let named = Request {
            target: Some("m43".into()),
            ..Request::default()
        };
        assert_eq!(scan.target_of(&named).unwrap().name, "M43");
    }

    #[test]
    fn a_color_cameras_lights_make_one_color_stack() {
        // Matching reads the process-wide calibration settings, which other
        // tests change for a moment.
        let _settings = crate::test_support::POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let folder = tempfile::tempdir().unwrap();
        let lights = folder.path().join("lights");
        std::fs::create_dir_all(&lights).unwrap();
        for index in 0..4 {
            light_with(
                &lights.join(format!("osc-{index}.fits")),
                "M31",
                index,
                (index as f64 * 2.0, index as f64),
                40 + index as u64,
                &["BAYERPAT= 'RGGB'"],
            );
        }
        let workspace = Workspace::at(folder.path().join("picture.stacking"));
        let request = Request {
            inputs: vec![lights],
            ..Request::default()
        };
        let outcome = workspace
            .run(&request, RunOptions::default(), &Stop::new(), &mut |_| {})
            .unwrap();
        assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        assert_eq!(outcome.channels.len(), 1, "{outcome:#?}");
        let stack = &outcome.channels[0];
        assert_eq!((stack.frames, stack.accepted), (4, 4), "{stack:#?}");
        // The stack has a plane for each color, which Studio splits into
        // channels when it opens the picture.
        let header = seiza_image_io::read_header(&stack.path).unwrap();
        let planes = header
            .cards
            .iter()
            .find(|(name, _)| name == "NAXIS3")
            .and_then(|(_, value)| value.as_i64());
        assert_eq!(planes, Some(3));
        assert_eq!(
            crate::image_io::camera_of(&stack.path).as_deref(),
            Some("Camera")
        );
    }

    /// Four targets that are the panels of one field are stacked onto one
    /// canvas, which is larger than any panel.
    #[test]
    fn a_workspace_stacks_the_panels_of_a_mosaic_onto_one_canvas() {
        let _settings = crate::test_support::POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let folder = tempfile::tempdir().unwrap();
        let lights = folder.path().join("lights");
        std::fs::create_dir_all(&lights).unwrap();
        // One star field of 1160 by 850 pixels, and four panels of 600 by
        // 440 that overlap by 50 and 40 pixels.
        let (width, height) = (600_usize, 440_usize);
        let mut seed = 93_u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as u32
        };
        let stars: Vec<(i32, i32, f64)> = (0..1700)
            .map(|_| {
                (
                    (random() % 1160) as i32,
                    (random() % 850) as i32,
                    800.0 + f64::from(random() % 5000),
                )
            })
            .collect();
        for panel in 0..4_usize {
            for repeat in 0..2_usize {
                let (left, top) = ((panel % 2) * 550 + repeat, (panel / 2) * 400 + repeat);
                let mut image = vec![0.0_f64; width * height];
                for &(sx, sy, amplitude) in &stars {
                    for dy in -5_i32..=5 {
                        for dx in -5_i32..=5 {
                            let (x, y) = (sx + dx - left as i32, sy + dy - top as i32);
                            if x >= 0 && y >= 0 && x < width as i32 && y < height as i32 {
                                image[y as usize * width + x as usize] +=
                                    amplitude * (-f64::from(dx * dx + dy * dy) / 4.5).exp();
                            }
                        }
                    }
                }
                let object = format!("OBJECT  = 'Field Panel {}'", panel + 1);
                // Where the headers record the telescope pointed: the
                // third panel is the one nearest the middle of the four.
                let (ra, dec) = [(10.0, 40.0), (10.6, 40.0), (10.3, 40.2), (10.3, 40.9)][panel];
                let (ra, dec) = (
                    format!("RA      = {ra:20.4}"),
                    format!("DEC     = {dec:20.4}"),
                );
                write_frame_with(
                    &lights.join(format!("panel-{panel}-{repeat}.fits")),
                    "LIGHT",
                    (width, height),
                    &format!("2026-09-09T04:{:02}:00", panel * 2 + repeat),
                    &[object.as_str(), ra.as_str(), dec.as_str()],
                    |x, y| {
                        900.0
                            + image[y * width + x]
                            + 8.0 * noise(x, y, (panel * 2 + repeat) as u64)
                    },
                );
            }
        }

        let workspace = Workspace::at(folder.path().join("picture.stacking"));
        let panels: Vec<String> = (1..=4)
            .map(|panel| format!("Field Panel {panel}"))
            .collect();
        let request = Request {
            inputs: vec![lights.clone()],
            panels: panels.clone(),
            ..Request::default()
        };
        let scan = scan(&request.inputs, &Stop::new(), &mut |_, _| {});
        assert_eq!(scan.targets().len(), 4);
        let target = scan.target_of(&request).unwrap();
        assert_eq!((target.name.as_str(), target.frames()), ("Field", 8));
        // One panel is no mosaic, and a panel the folders lack is reported.
        let one = Request {
            panels: panels[..1].to_vec(),
            ..request.clone()
        };
        assert!(scan.target_of(&one).unwrap_err().contains("at least two"));
        let absent = Request {
            panels: vec![panels[0].clone(), "Field Panel 9".to_string()],
            ..request.clone()
        };
        assert!(scan
            .target_of(&absent)
            .unwrap_err()
            .contains("Field Panel 9"));
        let twice = Request {
            panels: vec![panels[0].clone(), panels[0].to_lowercase()],
            ..request.clone()
        };
        assert!(scan.target_of(&twice).unwrap_err().contains("listed twice"));

        assert_eq!(
            scan.central_panel(&panels).as_deref(),
            Some("Field Panel 3")
        );
        let pointing = scan.pointing_of("field panel 2").unwrap();
        assert!(
            (pointing.0 - 10.6).abs() < 1e-6 && (pointing.1 - 40.0).abs() < 1e-6,
            "{pointing:?}"
        );
        assert_eq!(scan.pointing_of("Field Panel 9"), None);

        let run = || workspace.run(&request, RunOptions::default(), &Stop::new(), &mut |_| {});
        let first = run().unwrap();
        // The run lays the canvas out around the central panel and keeps
        // that with the workspace.
        assert_eq!(first.request.anchor.as_deref(), Some("Field Panel 3"));
        assert_eq!(
            workspace.request().unwrap().anchor.as_deref(),
            Some("Field Panel 3")
        );
        assert_eq!(first.target, "Field");
        assert!(first.failed.is_empty(), "{:?}", first.failed);
        let stack = &first.channels[0];
        assert_eq!(
            (stack.frames, stack.accepted, stack.built),
            (8, 8, true),
            "{stack:#?}"
        );
        assert_eq!(
            crate::image_io::camera_of(&stack.path).as_deref(),
            Some("Camera")
        );
        assert_eq!(stack.path, workspace.stacks().join("Field_Ha.fits"));
        let canvas = crate::image_io::open_linear_frame(&stack.path).unwrap();
        assert!(
            canvas.image.width > 1000 && canvas.image.height > 750,
            "the canvas is {} by {}",
            canvas.image.width,
            canvas.image.height
        );
        // A second run finds the stack built from the same frames.
        let second = run().unwrap();
        assert!(!second.channels[0].built, "{:#?}", second.channels[0]);
        assert_eq!(second.request.anchor.as_deref(), Some("Field Panel 3"));

        // A mosaic stacked before a run chose is laid out around its first
        // panel. Its later runs keep that, also when every frame is
        // stacked again, so the picture's crop and masks stay in place.
        workspace.save_request(&request).unwrap();
        let later = run().unwrap();
        assert_eq!(later.request.anchor, None);
        assert_eq!(workspace.request().unwrap().anchor, None);
        let other_panels = Request {
            panels: panels[..3].to_vec(),
            ..request.clone()
        };
        assert_eq!(workspace.laid_out_around(&request), Some(None));
        assert_eq!(workspace.laid_out_around(&other_panels), None);

        // The last panel has O3 only. The three remaining Ha panels form
        // an L. O3 alone cannot make a mosaic.
        for repeat in 0..2 {
            make_oiii(&lights.join(format!("panel-3-{repeat}.fits")));
        }
        let partial = run().unwrap();
        assert_eq!(partial.failed.len(), 1, "{:?}", partial.failed);
        assert_eq!(partial.channels.len(), 1);
        let ha = &partial.channels[0];
        assert_eq!((ha.frames, ha.accepted), (6, 6));
        assert!(
            ha.notes.iter().any(|note| note.contains("Partial mosaic")
                && note.contains("Field Panel 4")
                && note.contains("no eligible frames")),
            "{:?}",
            ha.notes
        );
        let canvas = crate::image_io::open_linear_frame(&ha.path).unwrap();
        assert!(canvas.image.width > 1000 && canvas.image.height > 750);
        let reused = run().unwrap();
        assert!(!reused.channels[0].built);
        assert_eq!(reused.channels[0].notes, ha.notes);

        // Even when no filter has the fourth panel any more, the saved
        // selection still describes the intended coverage.
        for repeat in 0..2 {
            std::fs::remove_file(lights.join(format!("panel-3-{repeat}.fits"))).unwrap();
        }
        let missing = run().unwrap();
        assert_eq!(missing.request.panels, panels);
        assert_eq!(missing.channels[0].notes, ha.notes);
        let typo = Request {
            panels: [panels[..3].to_vec(), vec!["Field Panel 9".into()]].concat(),
            ..request.clone()
        };
        workspace.save_request(&typo).unwrap();
        assert!(workspace
            .run(&typo, RunOptions::default(), &Stop::new(), &mut |_| {})
            .unwrap_err()
            .contains("Field Panel 9"));

        // The same Ha files now cover the entire request.
        let complete = workspace
            .run(
                &other_panels,
                RunOptions::default(),
                &Stop::new(),
                &mut |_| {},
            )
            .unwrap();
        assert!(complete.channels[0].built);
        assert!(!complete.channels[0]
            .notes
            .iter()
            .any(|note| note.contains("Partial mosaic")));
    }

    /// Folders with stacked images and no light frames: the stacked images
    /// are stacked. Those of one target that point at different fields are
    /// a mosaic's panels and get a name each; they are stacked as they
    /// are, with no calibration and no frame selection.
    #[test]
    fn stacked_images_are_the_panels_of_a_mosaic() {
        let _settings = crate::test_support::POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let folder = tempfile::tempdir().unwrap();
        let stacks = folder.path().join("stacks");
        std::fs::create_dir_all(&stacks).unwrap();
        // One star field of 1160 by 850 pixels at 2 arcseconds per pixel,
        // and four panels of 600 by 440 that overlap by 50 and 40 pixels.
        let (width, height) = (600_usize, 440_usize);
        let mut seed = 57_u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as u32
        };
        let stars: Vec<(i32, i32, f64)> = (0..1700)
            .map(|_| {
                (
                    (random() % 1160) as i32,
                    (random() % 850) as i32,
                    800.0 + f64::from(random() % 5000),
                )
            })
            .collect();
        let panel_image = |left: usize, top: usize| {
            let mut image = vec![0.0_f64; width * height];
            for &(sx, sy, amplitude) in &stars {
                for dy in -5_i32..=5 {
                    for dx in -5_i32..=5 {
                        let (x, y) = (sx + dx - left as i32, sy + dy - top as i32);
                        if x >= 0 && y >= 0 && x < width as i32 && y < height as i32 {
                            image[y as usize * width + x as usize] +=
                                amplitude * (-f64::from(dx * dx + dy * dy) / 4.5).exp();
                        }
                    }
                }
            }
            image
        };
        // Every stack has the same OBJECT; its header records where the
        // panel points. 550 pixels are 0.306 degrees, 400 are 0.222.
        let scale = [
            "FOCALLEN=                387.8",
            "XPIXSZ  =                 3.76",
            "YPIXSZ  =                 3.76",
        ];
        let write = |name: &str, (ra, dec): (f64, f64), image: &[f64], seed: u64| {
            let (ra, dec) = (
                format!("RA      = {ra:20.4}"),
                format!("DEC     = {dec:20.4}"),
            );
            let mut cards = vec![
                "OBJECT  = 'Field'",
                "INTEGRAT= 'Integration'",
                ra.as_str(),
                dec.as_str(),
            ];
            cards.extend(scale);
            write_frame_with(
                &stacks.join(name),
                "LIGHT",
                (width, height),
                "2026-09-09T04:00:00",
                &cards,
                |x, y| 900.0 + image[y * width + x] + 3.0 * noise(x, y, seed),
            );
        };
        for panel in 0..4_usize {
            let image = panel_image((panel % 2) * 550, (panel / 2) * 400);
            let pointing = (
                10.0 - 0.4 * (panel % 2) as f64,
                40.2 - 0.222 * (panel / 2) as f64,
            );
            write(
                &format!("panel-{panel}.fits"),
                pointing,
                &image,
                panel as u64,
            );
        }

        let found = scan(std::slice::from_ref(&stacks), &Stop::new(), &mut |_, _| {});
        assert!(found.stacked_lights);
        assert_eq!(
            (found.lights.len(), found.other, found.stacks_set_aside),
            (4, 0, 0)
        );
        let mut names: Vec<String> = found
            .targets()
            .into_iter()
            .map(|target| target.name)
            .collect();
        names.sort();
        let panels: Vec<String> = (1..=4)
            .map(|panel| format!("Field panel {panel}"))
            .collect();
        assert_eq!(names, panels);
        // The panels are numbered in the order of their files.
        let first = found
            .lights
            .iter()
            .find(|light| light.path.ends_with("panel-0.fits"))
            .unwrap();
        assert_eq!(first.object.as_deref(), Some("Field panel 1"));

        let workspace = Workspace::at(folder.path().join("picture.stacking"));
        let request = Request {
            inputs: vec![stacks.clone()],
            panels: panels.clone(),
            // Neither applies to stacked images.
            calibration: CalibrationMode::On,
            stacking: StackingChoices {
                selection: FrameSelection::levels()[1].1,
                ..StackingChoices::default()
            },
            ..Request::default()
        };
        let outcome = workspace
            .run(&request, RunOptions::default(), &Stop::new(), &mut |_| {})
            .unwrap();
        assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        let stack = &outcome.channels[0];
        assert_eq!(
            (stack.frames, stack.accepted, stack.built),
            (4, 4, true),
            "{stack:#?}"
        );
        assert!(
            stack.notes.iter().any(|note| note == STACKED_LIGHTS_NOTE),
            "{:?}",
            stack.notes
        );
        let canvas = crate::image_io::open_linear_frame(&stack.path).unwrap();
        assert!(
            canvas.image.width > 1000 && canvas.image.height > 750,
            "the canvas is {} by {}",
            canvas.image.width,
            canvas.image.height
        );

        // A second stack of the first panel's field is that panel's too,
        // and two stacks of one field alone keep their target's name.
        let again = panel_image(3, 2);
        write("panel-0-again.fits", (10.001, 40.199), &again, 9);
        let found = scan(std::slice::from_ref(&stacks), &Stop::new(), &mut |_, _| {});
        let of_first: Vec<&FrameMeta> = found
            .lights
            .iter()
            .filter(|light| light.object.as_deref() == Some("Field panel 1"))
            .collect();
        assert_eq!(of_first.len(), 2);
        let one_field = folder.path().join("one field");
        std::fs::create_dir_all(&one_field).unwrap();
        for name in ["panel-0.fits", "panel-0-again.fits"] {
            std::fs::copy(stacks.join(name), one_field.join(name)).unwrap();
        }
        let found = scan(&[one_field], &Stop::new(), &mut |_, _| {});
        assert!(found.stacked_lights);
        assert_eq!(found.targets().len(), 1);
        assert_eq!(found.targets()[0].name, "Field");

        // Another telescope's stack of the field, framed a third of a
        // degree away, is no panel: the two are one target's, to fuse.
        let two_telescopes = folder.path().join("two telescopes");
        std::fs::create_dir_all(&two_telescopes).unwrap();
        std::fs::copy(
            stacks.join("panel-0.fits"),
            two_telescopes.join("wide.fits"),
        )
        .unwrap();
        write_frame_with(
            &two_telescopes.join("narrow.fits"),
            "LIGHT",
            (width, height),
            "2026-09-09T04:00:00",
            &[
                "OBJECT  = 'Field'",
                "INTEGRAT= 'Integration'",
                "RA      =               9.6000",
                "DEC     =              40.2000",
                "FOCALLEN=               2000.0",
                "XPIXSZ  =                 3.76",
                "YPIXSZ  =                 3.76",
            ],
            |x, y| 900.0 + again[y * width + x],
        );
        let found = scan(&[two_telescopes], &Stop::new(), &mut |_, _| {});
        assert_eq!(found.lights.len(), 2);
        assert_eq!(found.targets().len(), 1);
        assert_eq!(found.targets()[0].name, "Field");

        // Beside light frames, stacked images are set aside.
        let image = panel_image(0, 0);
        write_frame_with(
            &stacks.join("light.fits"),
            "LIGHT",
            (width, height),
            "2026-09-09T05:00:00",
            &["OBJECT  = 'Field'"],
            |x, y| 900.0 + image[y * width + x] + 8.0 * noise(x, y, 21),
        );
        let found = scan(&[stacks], &Stop::new(), &mut |_, _| {});
        assert!(!found.stacked_lights);
        assert_eq!(
            (found.lights.len(), found.other, found.stacks_set_aside),
            (1, 5, 5)
        );
    }

    #[test]
    fn a_mosaic_is_laid_out_around_its_central_panel() {
        let at = |ra: f64, dec: f64| Some((ra, dec));
        // Three by three: the middle panel, wherever it is on the list.
        let mut grid = Vec::new();
        for dec in [40.0, 41.0, 42.0] {
            for ra in [10.0, 11.3, 12.6] {
                grid.push(at(ra, dec));
            }
        }
        assert_eq!(central_panel(&grid), Some(4));
        grid.swap(4, 8);
        assert_eq!(central_panel(&grid), Some(8));
        // A row that crosses zero hours of right ascension.
        assert_eq!(
            central_panel(&[at(359.0, 5.0), at(1.0, 5.0), at(0.0, 5.0)]),
            Some(2)
        );
        // Two by two: every panel is as near, so the first stays.
        assert_eq!(
            central_panel(&[
                at(10.0, 40.0),
                at(11.0, 40.0),
                at(10.0, 41.0),
                at(11.0, 41.0)
            ]),
            Some(0)
        );
        // Two by three: the first of the two middle panels.
        assert_eq!(
            central_panel(&[
                at(10.0, 0.0),
                at(11.0, 0.0),
                at(12.0, 0.0),
                at(10.0, 1.0),
                at(11.0, 1.0),
                at(12.0, 1.0),
            ]),
            Some(1)
        );
        // Two panels have no middle one, and a panel whose lights do not
        // record where the telescope pointed leaves the choice open.
        assert_eq!(central_panel(&[at(10.0, 40.0), at(11.0, 40.0)]), None);
        assert_eq!(central_panel(&[at(10.0, 40.0), None, at(12.0, 40.0)]), None);
        assert_eq!(central_panel(&[]), None);
    }

    #[test]
    fn selection_limits_sum_up_and_open_when_they_are_no_levels() {
        let list = StackingChoices::choice_list();
        let section = list.section(SELECTION_LIMITS).unwrap();
        let lenient = StackingChoices {
            selection: FrameSelection::levels()[1].1,
            ..StackingChoices::default()
        };
        let value = crate::choices::json(&lenient);
        assert_eq!(
            list.summary(SELECTION_LIMITS, &value, false),
            "Fewest stars: 30% · Star signal: 30% · Elongation: 4σ · Star size: 4σ"
        );
        assert!(!list.opens_by_itself(section, &value));
        let mixed = StackingChoices {
            selection: Some(FrameSelection {
                elongation_sigma: 2.0,
                ..lenient.selection.unwrap()
            }),
            ..lenient
        };
        assert!(list.opens_by_itself(section, &crate::choices::json(&mixed)));
        // The method's presets set its part of the choices.
        let draft = list.presets.iter().find(|p| p.label == "Draft").unwrap();
        let next: StackingChoices =
            serde_json::from_value(list.apply_preset(draft, &value)).unwrap();
        assert_eq!(next.selection, lenient.selection);
        assert_eq!(
            list.preset_of(&crate::choices::json(&next))
                .map(|preset| preset.label.as_str()),
            Some("Draft")
        );
    }

    #[test]
    fn a_workspace_drizzles_and_leaves_out_a_clouded_light() {
        // Matching reads the process-wide calibration settings, which other
        // tests change for a moment.
        let _settings = crate::test_support::POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let folder = tempfile::tempdir().unwrap();
        let lights = folder.path().join("lights");
        std::fs::create_dir_all(&lights).unwrap();
        // Five lights dithered by fractions of a pixel, and one with cloud
        // over all but the left sixth of the field.
        for index in 0..5 {
            light(
                &lights.join(format!("ha-{index}.fits")),
                "M42",
                index,
                (index as f64 * 1.3, index as f64 * 0.7),
                50 + index as u64,
            );
        }
        let clear_edge: Vec<_> = stars().into_iter().filter(|&(x, _, _)| x < 100.0).collect();
        let clouded = lights.join("ha-clouded.fits");
        light_of(&clouded, "M42", 9, (0.5, 0.5), 59, &[], &clear_edge);
        calibration(&folder.path().join("calibration"));

        let workspace = Workspace::at(folder.path().join("picture.stacking"));
        let request = Request {
            inputs: vec![lights.clone(), folder.path().join("calibration")],
            stacking: StackingChoices {
                method: StackMethod {
                    drizzle: Some(crate::stacking::StackDrizzle {
                        scale: 2,
                        drop_shrink: None,
                    }),
                    ..StackMethod::default()
                },
                selection: Some(FrameSelection::default()),
                ..StackingChoices::default()
            },
            ..Request::default()
        };
        // A request saved with its choices reads back the same.
        workspace.save_request(&request).unwrap();
        assert_eq!(workspace.request().as_ref(), Some(&request));

        let run = |request: &Request| {
            workspace
                .run(request, RunOptions::default(), &Stop::new(), &mut |_| {})
                .unwrap()
        };
        let drizzled = run(&request);
        let stack = &drizzled.channels[0];
        assert_eq!((stack.frames, stack.accepted), (6, 5), "{stack:#?}");
        assert_eq!(stack.rejected.len(), 1, "{stack:#?}");
        assert_eq!(stack.rejected[0].path.file_name(), clouded.file_name());
        assert!(
            stack.rejected[0]
                .reason
                .starts_with("Left out by frame selection: "),
            "{:?}",
            stack.rejected[0]
        );
        let size = |path: &Path| {
            let header = seiza_image_io::read_header(path).unwrap();
            let card = |name: &str| {
                header
                    .cards
                    .iter()
                    .find(|(card, _)| card == name)
                    .and_then(|(_, value)| value.as_i64())
            };
            (card("NAXIS1"), card("NAXIS2"))
        };
        assert_eq!(
            size(&stack.path),
            (Some(2 * SIZE.0 as i64), Some(2 * SIZE.1 as i64))
        );
        assert_eq!(
            crate::image_io::camera_of(&stack.path).as_deref(),
            Some("Camera")
        );

        // The same choices again: the stack is up to date and still lists
        // the light left out.
        let again = run(&request);
        assert!(!again.channels[0].built);
        assert_eq!(again.channels[0].rejected, stack.rejected);

        // Without the drizzle and the selection, the stack is built again
        // on the reference frame's grid. The clouded light is read, and the
        // stack's own normalization limits reject it.
        let plain = run(&Request {
            stacking: StackingChoices::default(),
            ..request.clone()
        });
        let stack = &plain.channels[0];
        assert!(stack.built);
        assert_eq!(stack.accepted, 5, "{stack:#?}");
        assert!(
            stack.rejected[0].reason.contains("normalization"),
            "{:?}",
            stack.rejected
        );
        assert_eq!(
            size(&stack.path),
            (Some(SIZE.0 as i64), Some(SIZE.1 as i64))
        );
    }

    #[test]
    fn a_filter_s_lights_from_two_telescopes_are_stacked_apart_and_fused() {
        let _settings = crate::test_support::POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let folder = tempfile::tempdir().unwrap();
        let lights = folder.path().join("lights");
        std::fs::create_dir_all(&lights).unwrap();
        for index in 0..3 {
            light_with(
                &lights.join(format!("short-{index}.fits")),
                "M42",
                index,
                (index as f64 * 1.5, index as f64),
                10 + index as u64,
                &["FOCALLEN=                  530"],
            );
        }
        for index in 0..2 {
            light_with(
                &lights.join(format!("long-{index}.fits")),
                "M42",
                20 + index,
                (index as f64, index as f64 * 2.0),
                30 + index as u64,
                &["FOCALLEN=                 2000"],
            );
        }
        let stop = Stop::new();
        let found = scan(std::slice::from_ref(&lights), &stop, &mut |_, _| {});
        let targets = found.targets();
        assert_eq!(
            targets[0].channels[0].telescopes,
            [
                "Scope with Camera, 530 mm, 600 × 440 pixels",
                "Scope with Camera, 2000 mm, 600 × 440 pixels"
            ]
        );

        // No star catalog is in this folder, so the stacks cannot be
        // plate solved: each telescope's stack is built, and the filter
        // fails with what to do about it.
        let empty = folder.path().join("catalogs");
        std::fs::create_dir_all(&empty).unwrap();
        let workspace = Workspace::at(folder.path().join("picture.stacking"));
        let request = Request {
            inputs: vec![lights.clone()],
            calibration: CalibrationMode::Off,
            ..Request::default()
        };
        let options = RunOptions {
            catalogs: Some(empty),
            ..RunOptions::default()
        };
        let mut said = Vec::new();
        let failed = workspace
            .run(&request, options.clone(), &stop, &mut |report| {
                said.push(report)
            })
            .unwrap_err();
        assert!(
            failed.contains("could not be plate solved, which placing it with the others needs")
                && failed.contains("the star catalog")
                && failed.contains("choose Stack together under Lights from several telescopes"),
            "{failed}"
        );
        let short = "M42_Ha.Scope_Camera_600x440_bin1_f530";
        let long = "M42_Ha.Scope_Camera_600x440_bin1_f2000";
        for part in [short, long] {
            assert!(workspace.parts().join(format!("{part}.fits")).is_file());
            assert!(workspace.record(part).is_some());
        }
        assert!(!workspace.stacks().join("M42_Ha.fits").exists());
        // No stack is on a canvas, so the next run lays it out.
        assert!(workspace.kept_canvas("M42", &request).is_none());
        // Each telescope's progress says whose it is.
        assert!(
            said.iter().any(|report| matches!(
                report,
                Progress::Filter { doing, .. }
                    if doing.starts_with("Scope with Camera, 2000 mm, 600 × 440 pixels: ")
            )),
            "{said:?}"
        );

        // Stacked together, the lights make one stack as before, and the
        // telescopes' own stacks are removed.
        let together = Request {
            stacking: StackingChoices {
                telescopes: Telescopes::Together,
                ..StackingChoices::default()
            },
            ..request.clone()
        };
        let outcome = workspace
            .run(&together, options, &stop, &mut |_| {})
            .unwrap();
        assert_eq!(
            (outcome.channels[0].frames, outcome.channels[0].accepted),
            (5, 5)
        );
        assert!(outcome.channels[0].fused.is_none());
        assert!(workspace.stacks().join("M42_Ha.fits").is_file());
        for part in [short, long] {
            assert!(!workspace.parts().join(format!("{part}.fits")).exists());
            assert!(workspace.record(part).is_none());
        }
    }

    /// Lights of one telescope of a mosaic of five panels in a row, as
    /// their headers describe them. Neighboring panels overlap.
    fn panel_light(telescope: &str, panel: i32, at: usize) -> FrameMeta {
        FrameMeta {
            path: PathBuf::from(format!("{telescope}-{panel}-{at}")),
            object: Some(format!("Field Panel {panel}")),
            filter: Some("Ha".to_string()),
            telescope: Some(telescope.to_string()),
            camera: Some("Camera".to_string()),
            ra_deg: Some(80.0 + f64::from(panel)),
            dec_deg: Some(0.0),
            // 1.5 degrees across and 1.2 high.
            width: Some(1500),
            height: Some(1200),
            image_scale_arcsec: Some(3.6),
            ..FrameMeta::default()
        }
    }

    #[test]
    fn a_mosaic_s_lights_are_stacked_by_telescope_and_by_panels_that_touch() {
        let folder = tempfile::tempdir().unwrap();
        let workspace = Workspace::at(folder.path());
        std::fs::create_dir_all(workspace.work()).unwrap();
        let request = Request {
            panels: (1..=5)
                .map(|panel| format!("Field Panel {panel}"))
                .collect(),
            ..Request::default()
        };
        // The refractor has every panel but the fourth, and the reflector
        // the second, the third and the fifth.
        let mut lights: Vec<FrameMeta> = [1, 2, 3, 5]
            .into_iter()
            .flat_map(|panel| (0..3).map(move |at| panel_light("Refractor", panel, at)))
            .collect();
        lights.extend([2, 3, 5].map(|panel| panel_light("Reflector", panel, 0)));
        let refs: Vec<&FrameMeta> = lights.iter().collect();
        let telescopes = workspace
            .picture_telescopes(&request, &refs, None, &Stop::new(), &mut |doing| {
                panic!("no light needs a plate solve: {doing}")
            })
            .unwrap();
        let pieces = telescopes.pieces(&request, &refs);
        let described: Vec<(&str, usize, Vec<&str>)> = pieces
            .iter()
            .map(|piece| {
                (
                    piece.label.as_str(),
                    piece.lights.len(),
                    piece
                        .panels
                        .iter()
                        .map(|panel| panel.trim_start_matches("Field Panel "))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            described,
            [
                (
                    "Refractor, Field Panel 1 and 2 more panels",
                    9,
                    vec!["1", "2", "3"]
                ),
                ("Refractor, Field Panel 5", 3, vec!["5"]),
                (
                    "Reflector, Field Panel 2 and Field Panel 3",
                    2,
                    vec!["2", "3"]
                ),
                ("Reflector, Field Panel 5", 1, vec!["5"]),
            ]
        );
        let files: HashSet<&str> = pieces
            .iter()
            .map(|piece| piece.file_part.as_str())
            .collect();
        assert_eq!(files.len(), 4, "{files:?}");
        // Panels that all touch are one stack, called by the telescope.
        let touching: Vec<&FrameMeta> = refs
            .iter()
            .copied()
            .filter(|light| target_name(light) != "Field Panel 5")
            .collect();
        let pieces = telescopes.pieces(&request, &touching);
        assert_eq!(
            pieces
                .iter()
                .map(|piece| piece.label.as_str())
                .collect::<Vec<_>>(),
            ["Refractor", "Reflector"]
        );
        assert!(!pieces[0].file_part.contains("Panel"));
    }

    /// A mosaic is wider than a frame but has the frames' pixels, and the
    /// panel with the most frames does not pull its middle over.
    #[test]
    fn a_mosaic_s_scale_is_that_of_its_frames() {
        let folder = tempfile::tempdir().unwrap();
        let lights: Vec<FrameMeta> = (0..9)
            .map(|at| panel_light("Refractor", 1, at))
            .chain([panel_light("Refractor", 3, 0)])
            .collect();
        let refs: Vec<&FrameMeta> = lights.iter().collect();
        let stack = folder.path().join("stack.fits");
        let image = seiza_stacking::LinearImage::new(40, 10, 1, vec![1.0; 400]).unwrap();
        let hint = |cards: &[seiza_fits::WriteHeaderCard]| {
            seiza_stacking::write_linear_image_fits_f32(&stack, &image, &[], cards).unwrap();
            mosaic_hint(&refs, &stack, |light| target_name(light).to_lowercase())
        };
        let plain = hint(&[]);
        assert_eq!(plain.scale_arcsec_per_pixel, Some(3.6));
        assert!((plain.center.unwrap().0 - 82.0).abs() < 1e-6);
        let drizzled = hint(&[seiza_fits::WriteHeaderCard::new(
            integrate::DRIZZLE_SCALE_CARD,
            seiza_fits::HeaderValue::Integer(2),
        )]);
        assert_eq!(drizzled.scale_arcsec_per_pixel, Some(1.8));
    }

    /// Two filters, each from a telescope of its own, on a computer without
    /// the star catalog: the stacks cannot be placed on one canvas, and the
    /// picture still gets them on their own pixels.
    #[test]
    fn a_filter_s_one_stack_stays_on_its_own_pixels_when_it_cannot_be_placed() {
        let _settings = crate::test_support::POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let folder = tempfile::tempdir().unwrap();
        let lights = folder.path().join("lights");
        std::fs::create_dir_all(&lights).unwrap();
        for index in 0..2 {
            for (name, focal, first) in [("ha", 530, 0), ("o3", 2000, 20)] {
                let path = lights.join(format!("{name}-{index}.fits"));
                light_with(
                    &path,
                    "M42",
                    first + index,
                    (index as f64 * 1.5, index as f64),
                    10 + first as u64 + index as u64,
                    &[&format!("FOCALLEN= {focal:>20}")],
                );
                if name == "o3" {
                    make_oiii(&path);
                }
            }
        }
        let empty = folder.path().join("catalogs");
        std::fs::create_dir_all(&empty).unwrap();
        let workspace = Workspace::at(folder.path().join("picture.stacking"));
        let request = Request {
            inputs: vec![lights],
            calibration: CalibrationMode::Off,
            ..Request::default()
        };
        let options = RunOptions {
            catalogs: Some(empty),
            ..RunOptions::default()
        };
        let mut said = Vec::new();
        let outcome = workspace
            .run(&request, options.clone(), &Stop::new(), &mut |report| {
                said.push(report)
            })
            .unwrap();
        assert!(outcome.failed.is_empty(), "{outcome:?}");
        assert_eq!(outcome.channels.len(), 2);
        for channel in &outcome.channels {
            assert_eq!(channel.path.parent(), Some(workspace.stacks().as_path()));
            assert!(channel.fused.is_none() && channel.path.is_file());
            assert!(
                channel
                    .notes
                    .iter()
                    .any(|note| note.contains("lined up with the other filters on stars alone")),
                "{channel:?}"
            );
        }
        // Each filter ends once, after every filter is stacked.
        let ended = said
            .iter()
            .filter(|report| matches!(report, Progress::Ended { .. }))
            .count();
        assert_eq!(ended, 2);
        assert!(workspace.kept_canvas("M42", &request).is_none());

        // The stacks are kept for the next run.
        let again = workspace
            .run(&request, options, &Stop::new(), &mut |_| {})
            .unwrap();
        assert!(!again.changed(), "{again:?}");
    }

    #[test]
    fn a_picture_keeps_its_canvas_for_its_target_and_choice() {
        let folder = tempfile::tempdir().unwrap();
        let workspace = Workspace::at(folder.path());
        let part = StackPart {
            lights: Default::default(),
            path: "a.fits".into(),
            label: "Refractor".to_string(),
            hint: Default::default(),
            solution: Some(psf_studio_core::calibration::StackSolution {
                wcs: seiza::Wcs::from_center_scale_rotation(
                    (10.0, 20.0),
                    (50.0, 40.0),
                    1.5,
                    12.0,
                    false,
                ),
                width: 101,
                height: 81,
            }),
        };
        let canvas = SharedCanvas::lay_out(&[&part], Cover::OneFrame, None, None).unwrap();
        let request = |cover, panels: &[&str]| Request {
            panels: panels.iter().map(|panel| panel.to_string()).collect(),
            stacking: StackingChoices {
                cover,
                ..StackingChoices::default()
            },
            ..Request::default()
        };
        let one_frame = request(Cover::OneFrame, &[]);
        workspace.keep_canvas("M42", &one_frame, &canvas).unwrap();
        assert_eq!(workspace.kept_canvas("M42", &one_frame), Some(canvas));
        let all_sky = request(Cover::AllSky, &[]);
        assert_eq!(workspace.kept_canvas("M42", &all_sky), None);
        assert_eq!(workspace.kept_canvas("M31", &one_frame), None);
        // A mosaic's canvas covers all of its panels, whatever the choice
        // for one target is, and is laid out again for other panels.
        let mosaic = request(Cover::OneFrame, &["M42 East", "M42 West"]);
        assert_eq!(mosaic.cover(), Cover::AllSky);
        let part = part.solution.unwrap();
        let canvas = SharedCanvas::of_stack(&part, mosaic.cover(), "a stack");
        workspace.keep_canvas("M42", &mosaic, &canvas).unwrap();
        let listed_otherwise = request(Cover::OneFrame, &["m42 west", "M42 East"]);
        assert_eq!(
            workspace.kept_canvas("M42", &listed_otherwise),
            Some(canvas)
        );
        let more = request(Cover::OneFrame, &["M42 East", "M42 West", "M42 South"]);
        assert_eq!(workspace.kept_canvas("M42", &more), None);
        assert_eq!(workspace.kept_canvas("M42", &all_sky), None);
        // Stacking every frame again keeps it, so the crop stays in place.
        workspace.forget_builds();
        assert!(workspace.kept_canvas("M42", &mosaic).is_some());
    }

    #[test]
    fn a_fused_stack_s_record_is_not_read_as_one_telescope_s() {
        let folder = tempfile::tempdir().unwrap();
        let workspace = Workspace::at(folder.path());
        std::fs::create_dir_all(workspace.work()).unwrap();
        let record = FusedRecord {
            fused_with: "1+1".to_string(),
            parts: vec![FusedFrom {
                name: "M42_Ha.Refractor".to_string(),
                fingerprint: "abc".to_string(),
            }],
            fused: crate::fuse::Fused {
                grid: 0,
                canvas: None,
                stars: 40,
                parts: Vec::new(),
                notes: Vec::new(),
            },
        };
        psf_studio_core::tools::write_json_atomic(&workspace.record_path("M42_Ha"), &record)
            .unwrap();
        assert!(workspace.record("M42_Ha").is_none());
        assert_eq!(
            workspace.fused_record("M42_Ha").unwrap().parts,
            record.parts
        );
    }

    #[test]
    fn corrected_lights_use_the_right_flats_and_keep_the_original_headers() {
        let folder = tempfile::tempdir().unwrap();
        let lights = folder.path().join("warm");
        std::fs::create_dir_all(&lights).unwrap();
        let other = folder.path().join("other.fits");
        light(&other, "M42", 9, (0., 0.), 9);
        make_oiii(&other);
        for n in 0..3 {
            let file = lights.join(format!("{n}.fits"));
            light(&file, "M42", n, (n as f64, 0.), n as u64);
            make_oiii(&file);
        }
        let source = lights.join("0.fits");
        let original = std::fs::read(&source).unwrap();
        let cal = folder.path().join("calibration");
        calibration(&cal);
        let request = Request {
            inputs: vec![lights.clone(), other, cal],
            corrections: vec![FilterCorrection {
                input: lights,
                from: "O3".into(),
                to: "Ha".into(),
            }],
            leave_out: vec!["O3".into()],
            ..Default::default()
        };
        let stop = Stop::new();
        let mut preview = scan(&request.inputs, &stop, &mut |_, _| {});
        assert_eq!(preview.correctable(0)["O3"], 3);
        preview
            .correct_filters(&request.inputs, &request.corrections, None, &stop)
            .unwrap();
        let mut targets = preview.targets();
        preview.match_calibration(&mut targets).unwrap();
        assert_eq!(targets[0].channels.len(), 2);
        assert_eq!(targets[0].channels[0].frames, 3);
        let workspace = Workspace::at(folder.path().join("workspace"));
        let run = || {
            workspace
                .run(&request, RunOptions::default(), &stop, &mut |_| {})
                .unwrap()
        };
        let first = run();
        assert_eq!(first.channels.len(), 1);
        let ha = &first.channels[0];
        assert_eq!(ha.accepted, 3);
        assert!(ha.calibration.flat_master.is_some());
        assert_eq!(
            crate::frame_headers::read_frame_meta(&ha.path)
                .filter
                .as_deref(),
            Some("Ha")
        );
        assert!(!run().channels[0].built);
        assert_eq!(std::fs::read(source).unwrap(), original);
    }

    #[test]
    fn a_workspace_stacks_each_filter_and_a_later_run_adds_only_what_is_new() {
        // Matching reads the process-wide calibration settings, which other
        // tests change for a moment.
        let _settings = crate::test_support::POLICY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let folder = tempfile::tempdir().unwrap();
        let lights = folder.path().join("lights");
        std::fs::create_dir_all(&lights).unwrap();
        for index in 0..4 {
            light(
                &lights.join(format!("ha-{index}.fits")),
                "M42",
                index,
                (index as f64 * 1.5, index as f64),
                10 + index as u64,
            );
        }
        for index in 0..3 {
            let path = lights.join(format!("o3-{index}.fits"));
            light(
                &path,
                "M42",
                10 + index,
                (index as f64, index as f64 * 2.0),
                20 + index as u64,
            );
            make_oiii(&path);
        }
        calibration(&folder.path().join("calibration"));

        let workspace = Workspace::at(folder.path().join("picture.stacking"));
        let request = Request {
            inputs: vec![lights.clone(), folder.path().join("calibration")],
            ..Request::default()
        };
        let mut said = Vec::new();
        let run = |said: &mut Vec<Progress>| {
            workspace.run(
                &request,
                RunOptions::default(),
                &Stop::new(),
                &mut |report| said.push(report),
            )
        };
        let first = run(&mut said).unwrap();
        assert_eq!(first.target, "M42");
        assert!(first.failed.is_empty(), "{:?}", first.failed);
        assert_eq!(
            first
                .channels
                .iter()
                .map(|channel| (
                    channel.filter.as_deref(),
                    channel.frames,
                    channel.accepted,
                    channel.built
                ))
                .collect::<Vec<_>>(),
            [(Some("Ha"), 4, 4, true), (Some("O3"), 3, 3, true)],
            "{first:#?}"
        );
        let ha = &first.channels[0];
        assert_eq!(ha.path, workspace.stacks().join("M42_Ha.fits"));
        assert_eq!(ha.exposure_seconds, 1200.0);
        // The darks, the bias frames and the flats were matched and built
        // into masters. The flats are Ha, so the O3 lights have none.
        assert!(ha.calibration.dark_master.is_some(), "{:?}", ha.calibration);
        assert!(ha.calibration.flat_master.is_some(), "{:?}", ha.calibration);
        let o3 = &first.channels[1];
        assert!(o3.calibration.dark_master.is_some(), "{:?}", o3.calibration);
        assert!(o3.calibration.flat_master.is_none(), "{:?}", o3.calibration);
        // PSF Studio reads each stack's channel from the file.
        for (channel, role) in first.channels.iter().zip([
            psf_studio_core::color::StackColorRole::Ha,
            psf_studio_core::color::StackColorRole::Oiii,
        ]) {
            assert_eq!(
                psf_studio_core::prepare::channel_of_file(&channel.path).unwrap(),
                role
            );
            let stack = crate::image_io::open_linear_frame(&channel.path).unwrap();
            assert_eq!(
                (stack.image.width, stack.image.height),
                SIZE,
                "{}",
                channel.path.display()
            );
            // The stack names the camera that took its lights.
            assert_eq!(
                crate::image_io::camera_of(&channel.path).as_deref(),
                Some("Camera")
            );
        }
        // The run reports the filters it stacks before it stacks them,
        // the work on each, and how each ended.
        let planned = said.iter().position(|report| {
            matches!(report, Progress::Filters(filters)
                if filters.iter().map(|filter| (filter.filter.as_str(), filter.frames)).collect::<Vec<_>>()
                    == [("Ha", 4), ("O3", 3)])
        });
        let worked = said
            .iter()
            .position(|report| matches!(report, Progress::Filter { filter, .. } if filter == "Ha"));
        let ended = |filter: &str, result: FilterResult| {
            said.iter().position(|report| {
                *report
                    == Progress::Ended {
                        filter: filter.to_string(),
                        result: result.clone(),
                    }
            })
        };
        let ha_ended = ended(
            "Ha",
            FilterResult::Built {
                accepted: 4,
                frames: 4,
            },
        );
        assert!(
            planned.is_some() && planned < worked && worked < ha_ended,
            "{said:?}"
        );
        assert!(
            said.iter()
                .filter_map(Progress::sentence)
                .any(|line| line.starts_with("Ha: stacking frame ")),
            "{said:?}"
        );
        assert_eq!(workspace.request().as_ref(), Some(&request));

        // The run records what it stacked and the files it read, so a
        // later look at the folders can tell whether they changed.
        assert_eq!(first.request, request);
        assert!(first.finished_at > 0);
        assert_eq!(first.inputs.files, 16);
        assert_eq!(inputs_seen(&request.inputs, &Stop::new()), first.inputs);

        // Nothing changed: nothing is built.
        let written = |path: &Path| std::fs::metadata(path).unwrap().modified().unwrap();
        let before = (written(&ha.path), written(&o3.path));
        said.clear();
        let second = run(&mut said).unwrap();
        assert!(!second.changed(), "{second:#?}");
        assert!(
            said.contains(&Progress::Ended {
                filter: "O3".to_string(),
                result: FilterResult::UpToDate {
                    accepted: 3,
                    frames: 3
                },
            }),
            "{said:?}"
        );
        assert_eq!(second.channels[0].accepted, 4);
        assert_eq!(before, (written(&ha.path), written(&o3.path)));

        // Asked to stack everything again, a run builds every stack.
        let fresh = RunOptions {
            fresh: true,
            ..RunOptions::default()
        };
        let again = workspace
            .run(&request, fresh, &Stop::new(), &mut |_| {})
            .unwrap();
        assert!(
            again.channels.iter().all(|channel| channel.built),
            "{again:#?}"
        );
        assert_eq!(again.channels[0].accepted, 4);
        let before = (written(&ha.path), written(&o3.path));

        // A new Ha light: the folders are seen to have changed, the Ha
        // stack takes the light in, from its checkpoint, and the O3 stack
        // is left as it is.
        light(&lights.join("ha-4.fits"), "M42", 30, (2.0, 3.0), 40);
        let now = inputs_seen(&request.inputs, &Stop::new());
        assert_ne!(now, first.inputs);
        assert_eq!(now.files, 17);
        let third = run(&mut said).unwrap();
        assert_eq!(
            third
                .channels
                .iter()
                .map(|channel| (channel.accepted, channel.built))
                .collect::<Vec<_>>(),
            [(5, true), (3, false)],
            "{third:#?}"
        );
        // A stack continued from its checkpoint still names the camera.
        assert_eq!(
            crate::image_io::camera_of(&ha.path).as_deref(),
            Some("Camera")
        );
        assert!(
            !third.channels[0]
                .notes
                .iter()
                .any(|note| note.contains("stacked again")),
            "{:?}",
            third.channels[0].notes
        );
        assert_eq!(before.1, written(&o3.path));

        // A filter the request leaves out has no stack, and a request that
        // leaves every filter out stacks nothing.
        let without_o3 = Request {
            leave_out: vec!["o3".into()],
            ..request.clone()
        };
        let left = workspace
            .run(
                &without_o3,
                RunOptions::default(),
                &Stop::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(left.channels.len(), 1, "{left:#?}");
        assert!(!o3.path.exists());
        // The run built nothing and removed a stack, so a picture made
        // from the stacks is prepared again.
        assert!(!left.channels[0].built);
        assert_eq!(left.removed, ["M42_O3.fits"]);
        assert!(left.changed());
        let without_any = Request {
            leave_out: vec!["Ha".into(), "O3".into()],
            ..request.clone()
        };
        let refused = workspace
            .run(
                &without_any,
                RunOptions::default(),
                &Stop::new(),
                &mut |_| {},
            )
            .unwrap_err();
        assert!(refused.contains("left out"), "{refused}");

        // A folder that is not on this computer stops the run before it
        // changes a stack, and the request a person saves is the one the
        // workspace has.
        let elsewhere = Request {
            inputs: vec![lights.clone(), folder.path().join("another computer")],
            ..request.clone()
        };
        let missing = workspace
            .run(&elsewhere, RunOptions::default(), &Stop::new(), &mut |_| {})
            .unwrap_err();
        assert!(missing.contains("not on this computer"), "{missing}");
        assert_eq!(
            inputs_seen(&elsewhere.inputs, &Stop::new()).missing,
            elsewhere.inputs[1..]
        );
        assert!(ha.path.exists());
        workspace.save_request(&request).unwrap();
        assert_eq!(workspace.request().as_ref(), Some(&request));

        // The O3 lights are gone: so is their stack.
        for index in 0..3 {
            std::fs::remove_file(lights.join(format!("o3-{index}.fits"))).unwrap();
        }
        let fourth = run(&mut said).unwrap();
        assert_eq!(fourth.channels.len(), 1);
        assert!(!o3.path.exists());
        assert!(!fourth.changed());
    }
}
