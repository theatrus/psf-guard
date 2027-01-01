//! Preparing a PSF Studio picture: channel stacks registered onto one grid,
//! the document's Linear steps run on them, the layered stretches resolved
//! over the whole image, and the result written as a tile store with a
//! record beside it.
//!
//! PSF Guard prepares a picture with [`prepare_store`] from a server's
//! stacks or from files, and PSF Studio does when it opens stack files
//! itself. The caller chooses what runs the processing tools, if anything,
//! and whether colors are calibrated.

use crate::channels::{
    line_channel, BackgroundReference, ChannelContinuum, LinearProgram, LinearStep, LinearTools,
    RegisteredChannels,
};
use crate::color::{
    interleave, role_name, stretch_for_display, unscreen, EmissionProcessing, StackColorRole,
    StackStretchRequest,
};
use crate::osc::OscSplit;
use crate::studio::numbered;
use crate::studio::InputName;
use crate::studio::{
    calibration_settings, color_setup_from_document, flow_operations as op, input_program,
    is_tool_step, made_input, stars_channel, stars_follow_star_stretch, stretched_channel,
    Document, Made, StageKind, StepKind, StoreOptions, TileStore,
};
use anyhow::{bail, Context, Result};
use seiza_stacking::LinearImage;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// One channel stack to prepare a picture from.
#[derive(Clone, Debug)]
pub struct PrepareStack {
    pub role: StackColorRole,
    /// The stack's file, FITS or XISF.
    pub path: PathBuf,
    /// Where the stack comes from and its revision: the tools' results are
    /// kept by them, and a new revision runs the tools again.
    pub source: String,
    pub revision: String,
    /// What the store is keyed by for this stack: it changes when the
    /// stack is rebuilt.
    pub key: String,
    /// The map of where the stack clipped, as its stacker recorded it:
    /// what continuum subtraction keeps out of its fit. It is read only
    /// when the document subtracts the continuum.
    pub clipping: Option<PathBuf>,
    /// Whether the file holds the stars of the channel's stack alone, made
    /// outside PSF Studio, rather than the stack: the stars are then that
    /// channel's stars from the start ([`crate::channels::StarsFile`]).
    pub stars: bool,
}

/// The stacks that are channels, in their order, and the stars given in
/// files of their own ([`PrepareStack::stars`]).
fn split_stars(stacks: &[PrepareStack]) -> (Vec<PrepareStack>, Vec<PrepareStack>) {
    stacks.iter().cloned().partition(|stack| !stack.stars)
}

/// What color calibration did, as the record beside a store keeps it.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Calibration {
    /// The document has no red, green and blue, or its Color calibration
    /// step is off.
    NotAsked,
    Skipped {
        why: String,
    },
    Done {
        /// Whether the sky of red and blue is to be levelled to green's.
        #[serde(skip)]
        neutral_sky: bool,
        /// The multipliers applied to every state of red, green and blue.
        gains: [f32; 3],
        /// The Gaia stars behind the weaker of the two color fits.
        stars: usize,
        /// Measured stars whose fetched Gaia XP spectra predicted their
        /// colors, rather than black bodies.
        #[serde(default, skip_serializing_if = "is_zero")]
        with_spectra: usize,
        /// The Gaia release whose catalog the stars were measured against.
        /// Left out for DR3, as a record from before DR4 catalogs reads.
        #[serde(default, skip_serializing_if = "GaiaRelease::is_dr3")]
        gaia_release: GaiaRelease,
        /// The narrowband lines' calibration, when a person asked for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<LineCalibration>,
        /// Why the narrowband lines were not calibrated, when a person
        /// asked for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines_skipped: Option<String>,
        /// The space red, green and blue are carried into after the gains,
        /// when the calibration went through the filters' and sensor's
        /// curves.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<IntoSpace>,
        /// Why red, green and blue stay in the camera's colors: no filter
        /// set or sensor was chosen, so the calibration had no matrix, or
        /// it found one that could not be applied.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        camera_channels: Option<String>,
    },
    /// The narrowband lines alone were calibrated: the picture has no red,
    /// green and blue, or they could not be.
    Lines(LineCalibration),
}

/// The Gaia data release a catalog holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum GaiaRelease {
    #[default]
    Dr3,
    Dr4,
}

impl GaiaRelease {
    /// The release as a person reads it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Dr3 => "Gaia DR3",
            Self::Dr4 => "Gaia DR4",
        }
    }

    /// Whether this is DR3, the release every calibration used before a
    /// report recorded its release: a report leaves it out.
    pub fn is_dr3(&self) -> bool {
        *self == Self::Dr3
    }
}

/// The space a calibration carries red, green and blue into from the
/// camera's channels, and the matrix that does it, by rows: Seiza fits it
/// from the filters' and sensor's curves to the standard observer.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct IntoSpace {
    pub space: seiza_compose::space::WorkingSpace,
    pub matrix: [[f32; 3]; 3],
}

/// The narrowband lines' calibration: the multiplier of each line's
/// channel, H-alpha's 1, that renders lines of equal flux equal.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct LineCalibration {
    pub gains: Vec<(StackColorRole, f32)>,
    /// The Gaia stars behind the weaker of the two fits.
    pub stars: usize,
    /// Why the picture's red, green and blue were not calibrated with them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgb_skipped: Option<String>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// Applies the gains of a calibration measured on another set of stacks to
/// `prepared`, and returns the same calibration, so the set's sky is
/// levelled as that set's was.
fn apply_calibration(prepared: &mut RegisteredChannels, calibration: &Calibration) -> Calibration {
    const RGB: [StackColorRole; 3] = [
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
    ];
    let lines = match calibration {
        Calibration::NotAsked | Calibration::Skipped { .. } => return calibration.clone(),
        Calibration::Done { gains, lines, .. } => {
            for (role, gain) in RGB.into_iter().zip(gains) {
                prepared.scale_channel(role, *gain);
            }
            lines.as_ref()
        }
        Calibration::Lines(lines) => Some(lines),
    };
    for (role, gain) in lines
        .map(|lines| lines.gains.as_slice())
        .unwrap_or_default()
    {
        prepared.scale_channel(*role, *gain);
    }
    calibration.clone()
}

/// What the report says of a narrowband calibration.
fn line_words(lines: &LineCalibration) -> String {
    let gains: Vec<String> = lines
        .gains
        .iter()
        .map(|(role, gain)| format!("{} x{gain:.3}", role.label()))
        .collect();
    format!(
        "  Narrowband lines calibrated against Gaia from {} stars: {}",
        lines.stars,
        gains.join(", ")
    )
}

/// A picture to prepare.
pub struct Prepare<'a, R: LinearTools> {
    pub stacks: &'a [PrepareStack],
    pub document: &'a Document,
    /// What runs the document's processing tools and deconvolutions. With
    /// none, or with [`NoTools`], those steps do not run, and the record
    /// beside the store leaves them out, so PSF Studio shows them as still
    /// to run.
    pub tools: Option<&'a R>,
    /// Where the fitted backgrounds are written.
    pub folder: &'a Path,
    /// The tile store to write. Its record goes beside it, as
    /// `<store>.prepared.json`.
    pub output: &'a Path,
    /// Calibrates red, green and blue, as registered: PSF Guard measures
    /// them against Gaia. A caller that cannot returns
    /// [`Calibration::NotAsked`] or [`Calibration::Skipped`].
    pub calibrate: &'a dyn Fn(&mut RegisteredChannels) -> Calibration,
    /// The plate solution of the picture's grid, the first stack's pixels,
    /// when the picture has one
    /// ([`crate::calibration::grid_solution`]). A tool that reads the sky
    /// is given it: Seiza's star removal model lists the stars to take out
    /// from the star catalog with it. Without one, such a tool works from
    /// the pixels alone.
    pub sky: Option<seiza::Wcs>,
    /// Called with each line about what was done, for a person to read.
    pub report: &'a dyn Fn(&str),
    /// Called with the channel, the tool running on it, and how far the
    /// tool's chain has got, from 0 to 1.
    pub progress: &'a dyn Fn(&str, &str, f32),
    /// Whether a person stopped the run. It is checked between steps and
    /// before the store is written; a stopped run ends with an error and
    /// writes no store.
    pub stopped: &'a dyn Fn() -> bool,
}

/// Registers the stacks, runs the document's Linear steps on them, fits the
/// backgrounds and writes the store and its record. Returns the picture's
/// size: the first stack's grid, with one channel per plane of the store.
pub fn prepare_store<R: LinearTools>(
    prepare: Prepare<'_, R>,
) -> Result<crate::image_steps::ImageShape>
where
    R::Tool: DeserializeOwned,
{
    let Prepare {
        stacks,
        document,
        tools,
        folder,
        output,
        calibrate,
        sky,
        report,
        progress,
        stopped,
    } = prepare;
    // Stars in files of their own join the first set's stacks of their
    // channels.
    let (stacks, stars) = split_stars(stacks);
    let stacks = stacks.as_slice();
    if stacks.is_empty() {
        bail!("there are no channel stacks to prepare");
    }
    // A picture with several stacks of a channel is prepared a set at a
    // time: see `stack_sets`.
    let sets = stack_sets(stacks);
    let run = SetRun {
        tools,
        folder,
        sky: sky.as_ref(),
        report,
        progress,
        stopped,
    };
    let started = Instant::now();
    let first = &sets[0];
    let SetPrepared {
        mut prepared,
        comparison,
        calibration,
        mut display,
        mut skipped,
        continuum,
        input_stretches,
    } = prepare_set(
        StackSetInputs {
            stacks: &first.stacks,
            stars: &stars,
            grid: None,
            comet_twins: &[],
            short: &short_stacks(document, stacks, first),
        },
        &document.for_stack_set(1, &first.own),
        calibrate,
        &run,
    )?;
    // The sets whose red, green and blue color calibration balanced, by
    // number: the first when its calibration is done, and each further set
    // whose own is, or that took the first set's gains.
    let mut calibrated_sets: Vec<u32> = Vec::new();
    if matches!(calibration, Calibration::Done { .. }) {
        calibrated_sets.push(first.number);
    }
    // Where the set made on a comet put the comet, channel by channel.
    let mut placed_comets: Vec<crate::channels::PlacedComet> = Vec::new();
    for set in &sets[1..] {
        if stopped() {
            bail!("stopped");
        }
        report(&format!(
            "Stacks numbered {}: {}",
            set.number,
            set.own.join(", ")
        ));
        // A set whose first stack is the first set's is on its grid as
        // it is. The set made on a comet is placed by the first set's
        // stacks, its twins, so it always takes the grid.
        let comet = document.comet_set == Some(set.number);
        let grid = (comet || !std::ptr::eq(set.stacks[0], first.stacks[0]))
            .then(|| first.stacks[0].path.as_path());
        let twins: Vec<Option<&Path>> = if comet {
            set.stacks
                .iter()
                .map(|stack| {
                    first
                        .stacks
                        .iter()
                        .find(|twin| twin.role == stack.role && !std::ptr::eq(**twin, *stack))
                        .map(|twin| twin.path.as_path())
                })
                .collect()
        } else {
            Vec::new()
        };
        // The stars of a set made on a comet are trails, which color
        // calibration cannot measure. Its stacks were taken through the
        // first set's filters, so it takes the first set's gains, and its
        // sky is levelled as the first set's is.
        let first_gains =
            |prepared: &mut RegisteredChannels| apply_calibration(prepared, &calibration);
        let more = prepare_set(
            StackSetInputs {
                stacks: &set.stacks,
                stars: &[],
                grid,
                comet_twins: &twins,
                short: &short_stacks(document, stacks, set),
            },
            &document.for_stack_set(set.number, &set.own),
            if comet { &first_gains } else { calibrate },
            // Every set is placed on the first set's grid.
            &run,
        )?;
        if matches!(more.calibration, Calibration::Done { .. }) {
            calibrated_sets.push(set.number);
        }
        // The set's own channels join the picture under their numbered
        // names; the first set's channels it was prepared with are the
        // first set's already.
        if comet {
            placed_comets = more
                .prepared
                .placements
                .iter()
                .filter_map(|placement| placement.comet.clone())
                .collect();
        }
        let renamed = |plane: &str| set.numbered_plane(plane);
        display.extend(more.display.iter().filter_map(|plane| renamed(plane)));
        skipped.extend(more.skipped);
        prepared.absorb(more.prepared, &set.own_roles(), &renamed)?;
    }
    // The largest rectangle every input covers: what the picture keeps
    // unless a person crops it otherwise. Registration leaves empty edges
    // where the inputs do not overlap.
    let (crop, trimmed_crop) = measured_crops(&prepared);
    let comet = placed_comets.first().map(|first| {
        let shape = crate::studio::RegionReader::shape(&prepared);
        crate::stacked_comet::CometMarks::new(
            first.nucleus,
            placed_comets
                .iter()
                .map(|placed| placed.path.clone())
                .collect(),
            shape.width,
            shape.height,
        )
    });
    let star_stretch: Option<f64> = None;
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    write_atomically(
        &folder.join("backgrounds.json"),
        serde_json::to_string(&prepared.backgrounds)?,
    )?;
    report(&format!(
        "Prepared in {:.1} s",
        started.elapsed().as_secs_f64()
    ));
    let registered = prepared;

    // The steps that ran for each channel, in order, with their settings:
    // the record PSF Studio compares with the document to tell which steps
    // are still to run. It is the program of the document with the steps
    // that did not run turned off, so it reads as that document's would.
    let ran = {
        let mut ran = document.clone();
        for id in &skipped {
            ran.set_step_enabled(*id, false);
        }
        ran
    };
    let programs = input_programs(&ran);
    let touch_ups = document.saturated_star_touch_ups();
    // The store's key changes when any channel's stack is rebuilt, with the
    // Linear steps that ran and their settings, with continuum
    // subtraction (its settings, and which stacks had a clipping map), with
    // what color calibration did, and with the stretches baked into the
    // store's stretched planes.
    let key = key_before_calibration(
        stacks,
        &stars,
        document.comet_set,
        &programs,
        continuum.as_ref().map(|continuum| {
            (
                &continuum.config,
                continuum.clipping.keys().copied().collect::<Vec<_>>(),
                &touch_ups,
            )
        }),
    )?;
    let key = {
        let sky = match &calibration {
            // Levelled again after the matrix: a store prepared before
            // that has a tinted sky.
            Calibration::Done {
                neutral_sky: true,
                into: Some(_),
                ..
            } => "neutral-sky-after-matrix",
            Calibration::Done {
                neutral_sky: true, ..
            } => "neutral-sky",
            _ => "own-sky",
        };
        format!(
            "{key}{}|calibration:{}|{}|stretches:{}",
            calibration_asked(document)?,
            short_digest(&serde_json::to_string(&calibration)?),
            sky,
            baked_stretches(&input_stretches)?
        )
    };
    if stopped() {
        bail!("stopped");
    }
    // A record carries its store's key, so a record left beside a new store
    // by a run that failed after the store was written is not read. A
    // record written before records carried a key cannot be told apart,
    // so it goes first. A record with a key stays: when writing the store
    // fails, the old store stays, and so does its record.
    let record = prepared_record_path(output);
    let keyed = std::fs::read_to_string(&record)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|old| old.get("store_key").is_some());
    if !keyed {
        match std::fs::remove_file(&record) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("removing {}", record.display()));
            }
        }
    }
    let started = Instant::now();
    let store = TileStore::create(
        output,
        &registered,
        &StoreOptions {
            channels: registered.names.clone(),
            ..StoreOptions::new(&format!("channels:{key}"))
        },
    )?;
    let shape = crate::studio::RegionReader::shape(&registered);
    report(&format!(
        "Wrote {}: {} x {} pixels, {} channel(s), {} levels, in {:.1} s",
        output.display(),
        shape.width,
        shape.height,
        shape.channels,
        store.levels(),
        started.elapsed().as_secs_f64()
    ));

    // Beside the store, so whatever opens it knows whether red, green and
    // blue are balanced and may share one stretch, and which planes are
    // already stretched for display. It carries the store's key, so a
    // reader can tell it is of this store ([`read_prepared_record`]).
    let prepared_record = serde_json::json!({
        "store_key": store.key(),
        "calibration": calibration,
        "rgb_comparison": comparison,
        // The sets whose red, green and blue are balanced, so each set's
        // three may share one stretch range.
        "calibrated_sets": calibrated_sets,
        "display": display,
        "star_stretch": star_stretch,
        "crop": crop,
        // The smallest rectangle that holds every pixel all inputs cover:
        // the crop **Trimmed** ([`read_trimmed_crop`]).
        "trimmed_crop": trimmed_crop,
        // Where a comet picture's comet lies, for the masks that keep
        // its star layer off the comet ([`comet_marks`]).
        "comet": comet,
        // Each channel's states, in the order the steps ran, and the steps
        // the store was prepared with, so a canvas can draw any step and
        // tell when the document has moved on.
        "states": registered
            .states
            .iter()
            .map(|(channel, states)| {
                let states: Vec<serde_json::Value> = states
                    .iter()
                    .map(|state| {
                        serde_json::json!({
                            "step": state.step.to_string(),
                            "plane": state.plane,
                            "correction": state.correction,
                        })
                    })
                    .collect();
                (channel.clone(), serde_json::Value::Array(states))
            })
            .collect::<serde_json::Map<_, _>>(),
        "program": programs,
        // The stars measured as saturated in each stack continuum
        // subtraction read without a clipping map, by input, so PSF Studio
        // can show them as a mask ([`read_saturated_stars`]).
        "saturated_stars": registered.saturated,
        // How each sum of lines was made: each line's weight and what was
        // measured of it, by the sum's name, for a person to read
        // ([`read_line_sums`]).
        "line_sums": registered
            .sums
            .iter()
            .cloned()
            .collect::<BTreeMap<String, String>>(),
        // How each stack's saturated parts were filled, by input
        // ([`read_short_exposures`]).
        "short_exposures": registered
            .short_exposures
            .iter()
            .cloned()
            .collect::<BTreeMap<String, String>>(),
        // The share of each stack that is empty edge, from 0 to 1, by
        // input, for the stacks that have any ([`read_empty_edges`]).
        "empty_edges": registered
            .empty_edges
            .iter()
            .map(|(name, found)| (name.clone(), found.share()))
            .collect::<BTreeMap<String, f64>>(),
    });
    let mut prepared_record = prepared_record;
    if continuum.is_none() {
        prepared_record["channel_keys"] = serde_json::Value::Object(channel_keys(
            stacks,
            &stars,
            &programs,
            &calibration,
            &input_stretches,
        )?);
    }
    write_atomically(&record, serde_json::to_string(&prepared_record)?)?;
    Ok(shape)
}

/// One set of a picture's stacks: one stack for each channel.
///
/// A picture takes every stack it is given. Where it has several of one
/// channel, the first is that channel's stack in the first set and the
/// others are numbered from 2 in the order given, as their inputs are
/// named ([`crate::studio::numbered`]). Set `number` has each channel's
/// stack of that number, and the first stack of a channel that has none,
/// so a step that reads another channel has one to read.
struct StackSet<'a> {
    number: u32,
    /// One stack per channel, in the order the channels were first given.
    stacks: Vec<&'a PrepareStack>,
    /// The names of the channels whose stack in this set is the set's own,
    /// as the stacks go by while the set is prepared: their roles' names.
    own: Vec<&'static str>,
}

impl StackSet<'_> {
    fn own_roles(&self) -> Vec<StackColorRole> {
        self.stacks
            .iter()
            .map(|stack| stack.role)
            .filter(|role| self.own.contains(&role.input_name()))
            .collect()
    }

    /// The name in the picture of a plane this set was prepared with, or
    /// `None` for a plane of a channel that is not the set's own.
    fn numbered_plane(&self, plane: &str) -> Option<String> {
        let stack = plane.stack();
        self.own
            .contains(&stack)
            .then(|| format!("{}{}", numbered(stack, self.number), &plane[stack.len()..]))
    }
}

/// The sets a picture's stacks make: see [`StackSet`].
fn stack_sets(stacks: &[PrepareStack]) -> Vec<StackSet<'_>> {
    let mut by_role: Vec<(StackColorRole, Vec<&PrepareStack>)> = Vec::new();
    for stack in stacks {
        match by_role.iter_mut().find(|(role, _)| *role == stack.role) {
            Some((_, of_role)) => of_role.push(stack),
            None => by_role.push((stack.role, vec![stack])),
        }
    }
    let most = by_role
        .iter()
        .map(|(_, of_role)| of_role.len())
        .max()
        .unwrap_or(0);
    (0..most)
        .map(|at| StackSet {
            number: at as u32 + 1,
            stacks: by_role
                .iter()
                .map(|(_, of_role)| *of_role.get(at).unwrap_or(&of_role[0]))
                .collect(),
            own: by_role
                .iter()
                .filter(|(_, of_role)| of_role.len() > at)
                .map(|(role, _)| role.input_name())
                .collect(),
        })
        .collect()
}

/// The stacks of shorter exposures that fill the saturated parts of the
/// stacks of `set` ([`crate::studio::short_exposures`]), by channel, each
/// with its input's name.
fn short_stacks<'a>(
    document: &Document,
    stacks: &'a [PrepareStack],
    set: &StackSet<'_>,
) -> BTreeMap<StackColorRole, (String, &'a PrepareStack)> {
    let names = stack_input_names(stacks);
    set.stacks
        .iter()
        .filter_map(|stack| {
            let at = stacks
                .iter()
                .position(|other| std::ptr::eq(other, *stack))?;
            let from = crate::studio::short_exposures(document, &names[at])?;
            let short = names.iter().position(|name| *name == from)?;
            Some((stack.role, (from, &stacks[short])))
        })
        .collect()
}

/// The name of each stack's input in the picture, in the stacks' order:
/// its role's name, numbered from the second stack of a channel on.
pub fn stack_input_names(stacks: &[PrepareStack]) -> Vec<String> {
    let mut seen: Vec<StackColorRole> = Vec::new();
    stacks
        .iter()
        .map(|stack| {
            seen.push(stack.role);
            let number = seen.iter().filter(|role| **role == stack.role).count();
            numbered(stack.role.input_name(), number as u32)
        })
        .collect()
}

/// What tells each of a channel's several stacks from the others, by the
/// stack's input, as a picture's sources folder records it, such as
/// "300 s" for `ha.2` and "60 s" for `ha` ([`Document::set_stack_notes`]).
/// `None` when the folder has no list of stacks, so a picture opened
/// without its folder keeps the notes it has.
///
/// A stack's note is the exposure length of its frames, where PSF Guard
/// recorded one: it does for a project that stacks each exposure length
/// apart. A channel's stacks get their notes only when the notes tell them
/// apart: the folder records a length for each of the stacks, and no two
/// lengths are the same. Stack files opened from this computer, stacks PSF
/// Studio made from light frames, and master lights made outside PSF Guard
/// record no length, and are told apart by their numbers as before.
///
/// The stacks of the set made on a comet, `comet_set`, are named for the
/// comet. They get no note and do not count among their channel's stacks
/// here, so a picture with one stack of red and one more on the comet
/// keeps "R" and "R comet".
pub fn stack_notes(folder: &Path, comet_set: Option<u32>) -> Option<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(folder.join(SOURCES_FILE)).ok()?;
    let records: Vec<serde_json::Value> = serde_json::from_str(&text).ok()?;
    Some(stack_notes_of(&records, comet_set))
}

/// The input each stack of a sources folder's list is in its picture, in
/// the list's order, as [`stack_input_names`] names the picture's stacks.
/// `None` for a record that is no channel's stack: the stars of a stack in
/// a file of their own, and a record with no role.
fn listed_input_names(records: &[serde_json::Value]) -> Vec<Option<String>> {
    let mut counted: BTreeMap<StackColorRole, u32> = BTreeMap::new();
    records
        .iter()
        .map(|record| {
            let role = serde_json::from_value::<StackColorRole>(record["role"].clone()).ok()?;
            if record["stars"] == true {
                return None;
            }
            let number = counted.entry(role).or_insert(0);
            *number += 1;
            Some(numbered(role.input_name(), *number))
        })
        .collect()
}

/// [`stack_notes`] of a sources folder's list of stacks.
fn stack_notes_of(
    records: &[serde_json::Value],
    comet_set: Option<u32>,
) -> BTreeMap<String, String> {
    // Each channel's stacks in the list's order, which is the picture's:
    // the input each is, and its note.
    let mut channels: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    for (record, input) in records.iter().zip(listed_input_names(records)) {
        let Some(input) = input else {
            continue;
        };
        let (role, number) = input.role_and_number();
        if comet_set == Some(number) {
            continue;
        }
        let length = record["exposure_group"]["label"]
            .as_str()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_string);
        channels
            .entry(role.to_string())
            .or_default()
            .push((input, length));
    }
    let mut notes = BTreeMap::new();
    for stacks in channels.into_values() {
        let lengths: BTreeSet<&str> = stacks
            .iter()
            .filter_map(|(_, length)| length.as_deref())
            .collect();
        if stacks.len() < 2 || lengths.len() != stacks.len() {
            continue;
        }
        notes.extend(
            stacks
                .iter()
                .filter_map(|(input, note)| Some((input.clone(), note.clone()?))),
        );
    }
    notes
}

/// One set of a picture's stacks, prepared: its channels on the picture's
/// grid, with what the store's key and record take from the set.
struct SetPrepared {
    comparison: Option<Vec<[u8; 6]>>,
    prepared: RegisteredChannels,
    calibration: Calibration,
    /// The planes stretched for display.
    display: Vec<String>,
    /// The steps that did not run.
    skipped: BTreeSet<uuid::Uuid>,
    continuum: Option<ChannelContinuum>,
    input_stretches: InputStretches,
}

/// One set of a picture's stacks to prepare.
struct StackSetInputs<'a> {
    /// One stack per channel.
    stacks: &'a [&'a PrepareStack],
    /// Stars in files of their own, which join the set's stacks of their
    /// channels.
    stars: &'a [PrepareStack],
    /// The stack whose grid the set is placed on, the first set's; `None`
    /// for the first set.
    grid: Option<&'a Path>,
    /// For a set made on a comet, each stack's twin in the first set.
    comet_twins: &'a [Option<&'a Path>],
    short: &'a BTreeMap<StackColorRole, (String, &'a PrepareStack)>,
}

/// What every set of a picture is prepared with: see [`Prepare`].
struct SetRun<'a, R> {
    tools: Option<&'a R>,
    folder: &'a Path,
    sky: Option<&'a seiza::Wcs>,
    report: &'a dyn Fn(&str),
    progress: &'a dyn Fn(&str, &str, f32),
    stopped: &'a dyn Fn() -> bool,
}

// Written out: a derived copy would ask the same of `R`.
impl<R> Clone for SetRun<'_, R> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<R> Copy for SetRun<'_, R> {}

/// Registers one set of a picture's stacks, one stack per channel, runs
/// `document`'s Linear steps on them and calibrates them. `document` is
/// the picture's as the set reads it ([`Document::for_stack_set`]). With
/// a `grid`, the set is placed on that stack's grid, the first set's.
fn prepare_set<R: LinearTools>(
    set: StackSetInputs<'_>,
    document: &Document,
    calibrate: &dyn Fn(&mut RegisteredChannels) -> Calibration,
    run: &SetRun<'_, R>,
) -> Result<SetPrepared>
where
    R::Tool: DeserializeOwned,
{
    let StackSetInputs {
        stacks,
        stars,
        grid,
        comet_twins,
        short,
    } = set;
    let SetRun {
        tools,
        folder,
        sky,
        report,
        progress,
        stopped,
    } = *run;
    let roles: Vec<StackColorRole> = stacks.iter().map(|stack| stack.role).collect();
    // Tools that run nothing count as none: their steps are left to run
    // later.
    let tools = tools.filter(|tools| tools.runs_tools());
    let (emission, input_stretches) = continuum_and_stretches(document)?;

    // The Linear steps that change the channels, in the document's order.
    // Without tools, the tool and deconvolution steps are left to run later.
    let (mut steps, skipped) = linear_steps::<R::Tool>(document, &roles, tools.is_some())?;
    place_references(&mut steps, folder, report)?;
    let inputs: Vec<_> = stacks
        .iter()
        .map(|stack| (stack.role, stack.path.as_path()))
        .collect();
    // A map counts by the test `planned_key` makes, so the store's key is
    // the one a cache planned for it.
    let mut clipping = BTreeMap::new();
    if emission.is_some() {
        for stack in stacks {
            let Some(path) = stack.clipping.as_deref() else {
                continue;
            };
            match clipping_map_usable(path) {
                Ok(false) => {}
                Ok(true) => match read_clipping_map(path) {
                    Ok(Some(map)) => {
                        clipping.insert(stack.role, map);
                    }
                    Ok(None) => bail!(
                        "the clipping map {} was removed while the picture was prepared",
                        path.display()
                    ),
                    Err(error) => bail!("the clipping map could not be used: {error}"),
                },
                Err(error) => report(&format!("  Ignoring a clipping map: {error}")),
            }
        }
    }
    // A stack without a clipping map, whose saturation level no person
    // gave, saturates where its file says.
    let emission = emission.map(|config| {
        let (config, declared) = with_declared_saturation(&config, stacks);
        for (role, level, from) in declared {
            report(&format!(
                "  {} saturates at {level} ({from}): the continuum fit leaves out stars near it",
                role.label()
            ));
        }
        config
    });
    let continuum = emission.clone().map(|config| ChannelContinuum {
        config,
        clipping,
        touch_ups: document.saturated_star_touch_ups(),
    });
    let program = LinearProgram {
        tools,
        sources: stacks
            .iter()
            .map(|stack| {
                // A tool's result on a stack filled from another is not
                // the stack's own.
                let revision = match short.get(&stack.role) {
                    Some((_, short)) => {
                        format!(
                            "{}:filled:{}:{}",
                            stack.revision, short.source, short.revision
                        )
                    }
                    None => stack.revision.clone(),
                };
                (stack.role, (stack.source.clone(), revision))
            })
            .collect(),
        steps,
        sums: line_sums(document, &roles),
        keep_empty_edges: stacks
            .iter()
            .filter(|stack| {
                role_name(stack.role)
                    .is_ok_and(|name| crate::studio::keeps_empty_edges(document, &name))
            })
            .map(|stack| stack.role)
            .collect(),
        short_exposures: short
            .iter()
            .map(|(role, (from, stack))| (*role, (from.clone(), stack.path.clone())))
            .collect(),
        progress,
        stopped,
        masks: step_masks(document),
        sky: sky.cloned(),
    };
    let stars: Vec<crate::channels::StarsFile> = stars
        .iter()
        .map(|stars| crate::channels::StarsFile {
            role: stars.role,
            path: &stars.path,
            revision: format!("stars-file:{}:{}", stars.source, stars.revision),
        })
        .collect();
    let mut prepared = RegisteredChannels::prepare_on(
        &inputs,
        &stars,
        grid,
        comet_twins,
        Some(&program),
        continuum.as_ref(),
        &seiza_stacking::GpuOptions::cpu(),
    )?;
    if stopped() {
        bail!("stopped");
    }
    let before = prepared.comparison_samples();
    let calibration = calibrate(&mut prepared);
    match &calibration {
        Calibration::NotAsked => {}
        Calibration::Skipped { why } => report(&format!("  Colors not calibrated: {why}")),
        Calibration::Done {
            gains,
            stars,
            with_spectra,
            gaia_release,
            lines,
            lines_skipped,
            into,
            camera_channels,
            ..
        } => {
            report(&format!(
                "  Colors calibrated against {} from {stars} stars: red x{:.3}, blue x{:.3}{}",
                gaia_release.label(),
                gains[0],
                gains[2],
                if *with_spectra > 0 {
                    format!("; {with_spectra} stars predicted from their Gaia spectra")
                } else {
                    String::new()
                }
            ));
            if let Some(into) = into {
                report(&format!(
                    "  Red, green and blue converted from the camera's colors to {}",
                    crate::color::space_name(into.space.into())
                ));
            }
            if let Some(why) = camera_channels {
                report(&format!(
                    "  Red, green and blue kept in the camera's colors: {why}"
                ));
            }
            if let Some(lines) = lines {
                report(&line_words(lines));
            }
            if let Some(why) = lines_skipped {
                report(&format!("  Narrowband lines not calibrated: {why}"));
            }
        }
        Calibration::Lines(lines) => {
            report(&line_words(lines));
            if let Some(why) = &lines.rgb_skipped {
                report(&format!("  Red, green and blue not calibrated: {why}"));
            }
        }
    }
    // The stars stay linear: PSF Studio stretches them on the canvas, so
    // the star stretch's amount redraws without preparing again.
    let mut display: Vec<String> = Vec::new();
    if let Calibration::Done {
        neutral_sky: true, ..
    } = calibration
    {
        prepared.level_sky(
            StackColorRole::Green,
            &[StackColorRole::Red, StackColorRole::Blue],
        );
    }
    // Into the picture's primaries once the sky is level, so the sky's
    // color does not pass through the matrix.
    if let Calibration::Done {
        into: Some(into),
        neutral_sky,
        ..
    } = &calibration
    {
        match prepared.carry_rgb_into(into.matrix, into.space) {
            // The matrix keeps the sky's mean neutral but not its median,
            // which the sky is levelled by: a sky with faint stars and
            // nebula in it is skewed, and each channel mixes the others'
            // skew and noise differently. Levelled again, the sky is gray.
            Ok(()) if *neutral_sky => prepared.level_sky(
                StackColorRole::Green,
                &[StackColorRole::Red, StackColorRole::Blue],
            ),
            Ok(()) => {}
            Err(why) => report(&format!(
                "  Red, green and blue kept in the camera's colors: {why}"
            )),
        }
    }
    let calibrated = matches!(calibration, Calibration::Done { .. });
    let comparison = before.filter(|_| calibrated).and_then(|a| {
        let b = prepared.comparison_samples()?;
        let mut values: Vec<f32> = a
            .iter()
            .flatten()
            .copied()
            .filter(|x| x.is_finite() && *x > 0.)
            .collect();
        let at = values.len() * 999 / 1000;
        if values.is_empty() {
            return None;
        }
        let white = *values.select_nth_unstable_by(at, f32::total_cmp).1;
        let encode =
            |v: f32| ((v / white * 200.).asinh() * 255. / 200f32.asinh()).clamp(0., 255.) as u8;
        Some(
            a.into_iter()
                .zip(b)
                .map(|(a, b)| [a[0], a[1], a[2], b[0], b[1], b[2]].map(encode))
                .collect(),
        )
    });
    // The stars of red, green and blue under a Star stretch stay linear:
    // PSF Studio stretches them by its amount as it draws.
    let linear_stars: Vec<String> = document
        .channels()
        .iter()
        .filter(|channel| stars_follow_star_stretch(document, channel))
        .map(|channel| stars_channel(channel))
        .collect();
    for name in stretch_whole_images(
        &mut prepared,
        &input_stretches,
        calibrated,
        &display,
        &linear_stars,
        report,
    ) {
        report(&format!("  {name}: stretched for display"));
        display.push(name);
    }
    for (role, tool) in &prepared.tools {
        report(&format!("  {role:?} tools: {tool}"));
    }
    for (channel, stars) in &prepared.saturated {
        report(&format!(
            "  {}: {} saturated star(s) measured; the continuum fit leaves them out",
            crate::studio::channel_label(channel),
            stars.len()
        ));
    }
    for (role, words) in &prepared.continuum {
        report(&format!("  {} continuum: {words}", role.label()));
    }
    for (name, found) in &prepared.empty_edges {
        // A stack that had no sample there already is read as before.
        if found.zeros > 0 {
            report(&format!(
                "  {}: {} of the stack is empty edge, pixels at 0 where no frame reached; \
                 left out",
                document.input_label(name),
                share_words(found.share())
            ));
        }
    }
    for (name, words) in &prepared.short_exposures {
        report(&format!("  {}: {words}", document.input_label(name)));
    }
    for (name, words) in &prepared.sums {
        report(&format!("  {}: {words}", document.input_label(name)));
    }
    for (at, placement) in prepared.placements.iter().enumerate() {
        match &placement.registration {
            None if at > 0 => report(&format!(
                "  {:?} is on the same canvas as the reference",
                placement.role
            )),
            None => report(&format!("  {:?} is the reference", placement.role)),
            Some(registration) => report(&format!(
                "  {:?} registered: {:.3} px RMS, {:.1} px drift, {} stars",
                placement.role,
                registration.rms_error_pixels,
                registration.drift_pixels,
                registration.matched_stars
            )),
        }
        if let Some(comet) = &placement.comet {
            report(&format!(
                "  {:?} comet placed by the stack made on the stars; nucleus at ({:.1}, {:.1}){}",
                placement.role,
                comet.nucleus.0,
                comet.nucleus.1,
                if comet.measured {
                    ", found in the stack's pixels"
                } else {
                    ""
                }
            ));
        }
    }
    for (role, fit) in &prepared.backgrounds {
        let model = match &fit.model {
            seiza_background::FittedModel::Polynomial { degree, .. } => {
                format!("polynomial of degree {degree}")
            }
            seiza_background::FittedModel::RadialBasis { .. } => "radial basis".to_string(),
            seiza_background::FittedModel::Grid { columns, rows, .. } => {
                format!("multiscale, {columns} by {rows} nodes")
            }
            _ => "another model".to_string(),
        };
        let against = match fit.diagnostics.reference_scale.as_deref() {
            None => String::new(),
            Some(scales) if scales.iter().any(|scale| *scale != 0.0) => format!(
                ", against the reference image at {:.4} of its brightness",
                scales[0]
            ),
            Some(_) => ", from the image alone: the reference image shows no structure the two \
                        share"
                .to_string(),
        };
        report(&format!("  {role:?} background: {model}{against}"));
    }
    Ok(SetPrepared {
        prepared,
        comparison,
        calibration,
        display,
        skipped,
        continuum,
        input_stretches,
    })
}

/// Each input's stretches, in order.
type InputStretches = BTreeMap<StackColorRole, Vec<StackStretchRequest>>;

/// Whether preparing `document` reads the stacks' clipping maps: only its
/// continuum subtraction does. A document whose setup cannot be read is
/// taken to need them.
pub fn subtracts_continuum(document: &Document) -> bool {
    continuum_and_stretches(document).map_or(true, |(emission, _)| emission.is_some())
}

/// The document's continuum subtraction, when it has one, and each input's
/// stretches, as its color setup gives them.
fn continuum_and_stretches(
    document: &Document,
) -> Result<(Option<EmissionProcessing>, InputStretches)> {
    let settings = color_setup_from_document(document)?;
    let emission: Option<EmissionProcessing> = match settings.get("emission") {
        Some(value) if !value.is_null() => Some(
            serde_json::from_value(value.clone())
                .context("the document's continuum subtraction")?,
        ),
        _ => None,
    };
    let input_stretches: InputStretches = match settings.get("input_stretches") {
        Some(value) if !value.is_null() => {
            serde_json::from_value(value.clone()).context("the document's input stretches")?
        }
        _ => BTreeMap::new(),
    };
    Ok((emission, input_stretches))
}

/// Each channel's steps as `ran` runs them, in order, with their settings:
/// the document with the steps that did not run turned off.
fn input_programs(ran: &Document) -> serde_json::Map<String, serde_json::Value> {
    ran.channels()
        .into_iter()
        .map(|channel| {
            let program = input_program(ran, &channel);
            (channel, serde_json::Value::Array(program))
        })
        .collect()
}

/// The masks of the document's Linear tool and deconvolution steps that
/// have a painted one, by step, for preparing a store
/// ([`crate::channels::StepMask`]). A mask with nothing painted is left
/// out, as no mask.
pub fn step_masks(document: &Document) -> BTreeMap<uuid::Uuid, crate::channels::StepMask> {
    document
        .stage(StageKind::Linear)
        .steps
        .iter()
        .filter(|step| is_tool_step(step) || step.kind.name() == op::DECONVOLUTION)
        .filter_map(|step| match &step.mask {
            Some(crate::studio::MaskRecord::Painted(mask)) if !mask.is_empty() => Some((
                step.id,
                crate::channels::StepMask {
                    parts: mask.parts(),
                    key: short_digest(&serde_json::to_string(mask).unwrap_or_default()),
                },
            )),
            _ => None,
        })
        .collect()
}

/// What continuum subtraction puts in a store's key: its settings, the
/// stacks with a clipping map, and what a person painted over the stars
/// measured as saturated in the others, by input.
type ContinuumKey<'a> = (
    &'a EmissionProcessing,
    Vec<StackColorRole>,
    &'a BTreeMap<String, Vec<crate::studio::Stroke>>,
);

/// The part of a store's key that is known before color calibration runs:
/// each stack's key, the Linear steps that run with their settings, and
/// continuum subtraction with the stacks that have a clipping map and what
/// a person painted over the stars measured as saturated in the others.
fn key_before_calibration(
    stacks: &[PrepareStack],
    stars: &[PrepareStack],
    comet_set: Option<u32>,
    programs: &serde_json::Map<String, serde_json::Value>,
    continuum: Option<ContinuumKey<'_>>,
) -> Result<String> {
    let mut key = stacks
        .iter()
        .map(|stack| stack.key.as_str())
        .collect::<Vec<_>>()
        .join("|");
    // Stars in files of their own. A picture without any keeps the key it
    // had.
    for stars in stars {
        key.push_str(&format!("|stars:{}", stars.key));
    }
    // The set made on a comet is placed by its twins, not registered on
    // its stars. A picture without one keeps the key it had.
    if let Some(set) = comet_set {
        key.push_str(&format!("|comet-set:{set}"));
    }
    let key = format!(
        "{key}|steps:{}",
        short_digest(&serde_json::to_string(programs)?)
    );
    Ok(match continuum {
        // A stack without a clipping map has its saturated stars
        // measured, and what a person painted over them counts.
        Some((config, clipping, touch_ups)) => format!(
            "{key}|continuum:{}:{}|{}:{}",
            serde_json::to_string(config).unwrap_or_default(),
            clipping
                .iter()
                .map(|role| role.label())
                .collect::<Vec<_>>()
                .join(","),
            crate::saturated_stars::MEASUREMENT,
            short_digest(&serde_json::to_string(touch_ups)?)
        ),
        None => key,
    })
}

/// The digest of the stretches a store keeps stretched planes for: the
/// ones that must see the whole image.
fn baked_stretches(input_stretches: &InputStretches) -> Result<String> {
    let baked: BTreeMap<&StackColorRole, &Vec<StackStretchRequest>> = input_stretches
        .iter()
        .filter(|(_, stages)| stages.iter().any(needs_whole_image))
        .collect();
    // Stretched planes kept before a layered stretch rolled off to white at
    // the brightest sample have their star cores at white, so they are
    // made again. A store that keeps none has the key it had.
    let range = if baked.is_empty() {
        String::new()
    } else {
        format!("|stretch:{}", seiza_stretch::OUTPUT_VERSION)
    };
    Ok(short_digest(&format!(
        "{}{range}",
        serde_json::to_string(&baked)?
    )))
}

/// The steps of `program`, a channel's program as [`input_program`] gives
/// it, up to and with the step `through`; all of them without one.
fn program_through(program: &[serde_json::Value], through: Option<&str>) -> Vec<serde_json::Value> {
    match through {
        None => program.to_vec(),
        Some(step) => {
            let at = program
                .iter()
                .position(|entry| entry["step"].as_str() == Some(step))
                .map_or(program.len(), |at| at + 1);
            program[..at].to_vec()
        }
    }
}

/// What each channel's planes in a store depend on, as a key per channel:
/// for a channel and for the stars a star removal takes out of it.
///
/// A channel's key holds its stack's key and the steps that changed it,
/// with every other channel those steps also read, as far as they read
/// it: a color group's tool reads the group's channels, and a background
/// extraction fitted over several channels reads each of them. The stars'
/// key stops at the star removal that took them out, so a step after it,
/// such as a background extraction, leaves it as it was. Both hold what
/// color calibration did and the stretches baked into the store, and red's
/// and blue's hold green's channel when calibration levels their sky with
/// green's.
///
/// A tool PSF Studio runs on a layer of one channel keeps its result by
/// that channel's key, so a change to another channel, or to a step after
/// the stars were taken out, does not run it again. A store with continuum
/// subtraction has none: a line's planes are made from other channels, and
/// its tools go by the store's whole key.
fn channel_keys(
    stacks: &[PrepareStack],
    stars: &[PrepareStack],
    programs: &serde_json::Map<String, serde_json::Value>,
    calibration: &Calibration,
    input_stretches: &InputStretches,
) -> Result<serde_json::Map<String, serde_json::Value>> {
    let stack_keys: BTreeMap<String, &str> = stack_input_names(stacks)
        .into_iter()
        .zip(stacks.iter().map(|stack| stack.key.as_str()))
        .collect();
    // A numbered stack is prepared with the first stacks of the channels
    // its set has none of, so its planes depend on all of those.
    let first_set = short_digest(&serde_json::to_string(&(
        stack_keys
            .iter()
            .filter(|(name, _)| name.role_and_number().1 == 1)
            .collect::<Vec<_>>(),
        programs,
    ))?);
    let program = |channel: &str| -> Vec<serde_json::Value> {
        programs
            .get(channel)
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let calibrated = short_digest(&serde_json::to_string(calibration)?);
    let stretched = baked_stretches(input_stretches)?;
    let neutral_sky = matches!(
        calibration,
        Calibration::Done {
            neutral_sky: true,
            ..
        }
    );
    // Every channel, and how far into its program, that `channel` up to
    // `through` reads: the steps it shares with another channel read that
    // channel as it was when they ran.
    let reads =
        |channel: &str, through: Option<&str>| -> BTreeMap<String, Vec<serde_json::Value>> {
            let mut read: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
            let mut waiting = vec![(channel.to_string(), through.map(str::to_string))];
            while let Some((channel, through)) = waiting.pop() {
                let steps = program_through(&program(&channel), through.as_deref());
                if read
                    .get(&channel)
                    .is_some_and(|known| known.len() >= steps.len())
                {
                    continue;
                }
                for entry in &steps {
                    let Some(step) = entry["step"].as_str() else {
                        continue;
                    };
                    for other in programs.keys() {
                        if *other != channel
                            && program(other)
                                .iter()
                                .any(|theirs| theirs["step"].as_str() == Some(step))
                        {
                            waiting.push((other.clone(), Some(step.to_string())));
                        }
                    }
                }
                read.insert(channel, steps);
            }
            read
        };
    let key_of = |read: BTreeMap<String, Vec<serde_json::Value>>| -> Result<serde_json::Value> {
        let read: BTreeMap<String, serde_json::Value> = read
            .into_iter()
            .map(|(channel, steps)| {
                let stack = stack_keys.get(&channel).copied().unwrap_or_default();
                // The stack that fills its saturated parts.
                let short: Vec<&str> = steps
                    .iter()
                    .filter_map(|entry| entry[crate::studio::SHORT_EXPOSURES_KEY].as_str())
                    .filter_map(|from| stack_keys.get(from).copied())
                    .collect();
                let mut key = serde_json::json!({ "stack": stack, "steps": steps });
                if !short.is_empty() {
                    key["short_exposures"] = serde_json::json!(short);
                }
                (channel, key)
            })
            .collect();
        Ok(serde_json::Value::String(short_digest(
            &serde_json::to_string(&serde_json::json!({
                "reads": read,
                "calibration": calibrated,
                "stretches": stretched,
            }))?,
        )))
    };
    // The file of each channel's stars given in a file of their own, by
    // the channel's name.
    let stars_files: BTreeMap<String, &str> = stars
        .iter()
        .filter_map(|stars| Some((role_name(stars.role).ok()?, stars.key.as_str())))
        .collect();
    // What the stars taken out of `channel` are made from: the channel up
    // to the star removal that took them out, or the file they were given
    // in, and the Star stretch when they stay linear for it. `None` when
    // nothing gives them.
    let taken_from = |channel: &str| -> Option<BTreeMap<String, Vec<serde_json::Value>>> {
        let own = program(channel);
        let removal = own
            .iter()
            .rev()
            .find(|entry| entry["operation"] == op::STAR_REMOVAL)
            .and_then(|entry| entry["step"].as_str());
        let mut read = match removal {
            Some(removal) => reads(channel, Some(removal)),
            None => {
                let file = stars_files.get(channel)?;
                BTreeMap::from([(
                    "the stars file".to_string(),
                    vec![serde_json::Value::String((*file).to_string())],
                )])
            }
        };
        let stretched = if removal.is_some() {
            read.get_mut(channel)
        } else {
            read.get_mut("the stars file")
        };
        if let Some(steps) = stretched {
            steps.extend(
                own.iter()
                    .filter(|entry| entry["operation"] == op::STAR_STRETCH)
                    .cloned(),
            );
        }
        Some(read)
    };
    let mut keys = serde_json::Map::new();
    for channel in programs.keys().filter(|channel| !channel.is_taken_out()) {
        let mut read = reads(channel, None);
        // A sum of lines is made from each of its lines as their steps
        // leave them.
        let every: Vec<String> = programs.keys().cloned().collect();
        for line in crate::studio::sum_inputs(channel, &every).unwrap_or_default() {
            read.extend(reads(&line, None));
        }
        // Red and blue are levelled to the sky of green in their own set.
        let (role, number) = channel.role_and_number();
        if neutral_sky && (role == "red" || role == "blue") {
            read.extend(reads(&numbered("green", number), None));
        }
        let numbered_stack = channel.role_and_number().1 > 1;
        let with_first_set = |read: &mut BTreeMap<String, Vec<serde_json::Value>>| {
            if numbered_stack {
                read.insert(
                    "the first set".to_string(),
                    vec![serde_json::Value::String(first_set.clone())],
                );
            }
        };
        with_first_set(&mut read);
        keys.insert(channel.clone(), key_of(read)?);
        let Some(mut read) = taken_from(channel) else {
            continue;
        };
        with_first_set(&mut read);
        // Each part the star removal keeps apart from the stars is made by
        // that removal alone, from what the stars were taken from.
        let removal = program(channel)
            .iter()
            .rev()
            .find(|entry| entry["operation"] == op::STAR_REMOVAL)
            .map(|entry| entry["settings"].clone());
        for made in removal
            .as_ref()
            .map(crate::studio::separated_parts)
            .unwrap_or_default()
        {
            let mut part = read.clone();
            part.insert(
                "the part".to_string(),
                vec![serde_json::Value::String(made.word().to_string())],
            );
            keys.insert(made_input(channel, made), key_of(part)?);
        }
        // The stars are an input like any other: their own steps, and the
        // stars those steps read with them, each with what it was taken
        // from.
        let stars = stars_channel(channel);
        for (other, steps) in reads(&stars, None) {
            if steps.is_empty() {
                continue;
            }
            if let Some(of) = other.stars_of().filter(|of| *of != channel)
                && let Some(theirs) = taken_from(of)
            {
                for (from, steps) in theirs {
                    read.entry(from).or_insert(steps);
                }
            }
            read.insert(other, steps);
        }
        keys.insert(stars, key_of(read)?);
    }
    Ok(keys)
}

/// The key of each channel's planes in the store at `store`, as
/// [`prepare_store`] recorded them beside it, when the record is of the
/// store whose key is `store_key`. `None` for a store prepared before the
/// keys were recorded, or with continuum subtraction.
pub fn recorded_channel_keys(
    store: &Path,
    store_key: &str,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    type Read = (
        PathBuf,
        Option<std::time::SystemTime>,
        u64,
        bool,
        Option<serde_json::Value>,
    );
    // The record last read, by its file's time and size. PSF Studio asks
    // for a store's keys each time it draws its window, and the record of
    // a large picture is long. A record written again within the file
    // system's time resolution, with the same size, keeps its time and
    // size, so a record read soon after it was written is read again until
    // it is older than that.
    static LAST: std::sync::Mutex<Option<Read>> = std::sync::Mutex::new(None);
    const SETTLED: std::time::Duration = std::time::Duration::from_secs(2);
    let path = prepared_record_path(store);
    let stamp = std::fs::metadata(&path)
        .ok()
        .map(|file| (file.modified().ok(), file.len()))?;
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let read = matches!(
        &*last,
        Some((known, time, len, settled, _))
            if *settled && *known == path && (*time, *len) == stamp
    );
    if !read {
        let settled = stamp.0.is_some_and(|written| {
            std::time::SystemTime::now()
                .duration_since(written)
                .is_ok_and(|age| age > SETTLED)
        });
        let record = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            // Only what this reads is kept.
            .map(|record| {
                serde_json::json!({
                    "store_key": record["store_key"],
                    "channel_keys": record["channel_keys"],
                })
            });
        *last = Some((path, stamp.0, stamp.1, settled, record));
    }
    let record = last.as_ref()?.4.as_ref()?;
    if record["store_key"].as_str() != Some(store_key) {
        return None;
    }
    record["channel_keys"].as_object().cloned()
}

/// What a store prepared from `stacks` for `document` depends on, known
/// before anything runs: the parts of the store's key that do not wait for
/// color calibration. Two preparations with the same planned key, the same
/// catalogs and the same plate solve write stores with the same key, so a
/// cache names a store by this before it prepares it.
///
/// `tools` says whether tool steps and deconvolutions run, as
/// [`prepare_store`] decides from its `tools`. A stack counts as having a
/// clipping map when [`clipping_map_usable`] says its map's file can be
/// used, which is the test [`prepare_store`] makes.
pub fn planned_key(stacks: &[PrepareStack], document: &Document, tools: bool) -> Result<String> {
    // As `prepare_store` works them out: the steps that do not run, from
    // every set of the stacks, and continuum subtraction and the baked
    // stretches from the first set.
    let (stacks, stars) = split_stars(stacks);
    let stacks = stacks.as_slice();
    let sets = stack_sets(stacks);
    let Some(first) = sets.first() else {
        bail!("there are no channel stacks to prepare");
    };
    let (emission, input_stretches) =
        continuum_and_stretches(&document.for_stack_set(1, &first.own))?;
    let emission = emission.map(|config| with_declared_saturation(&config, &first.stacks).0);
    let mut ran = document.clone();
    for set in &sets {
        let roles: Vec<StackColorRole> = set.stacks.iter().map(|stack| stack.role).collect();
        let (_, skipped) = linear_steps::<serde_json::Value>(
            &document.for_stack_set(set.number, &set.own),
            &roles,
            tools,
        )?;
        for id in &skipped {
            ran.set_step_enabled(*id, false);
        }
    }
    let clipping: Vec<StackColorRole> = first
        .stacks
        .iter()
        .filter(|stack| {
            emission.is_some()
                && stack
                    .clipping
                    .as_deref()
                    .is_some_and(|path| clipping_map_usable(path) == Ok(true))
        })
        .map(|stack| stack.role)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let touch_ups = document.saturated_star_touch_ups();
    let key = key_before_calibration(
        stacks,
        &stars,
        document.comet_set,
        &input_programs(&ran),
        emission
            .as_ref()
            .map(|config| (config, clipping, &touch_ups)),
    )?;
    Ok(format!(
        "{key}{}|stretches:{}",
        calibration_asked(document)?,
        baked_stretches(&input_stretches)?
    ))
}

/// The part of a store's key for what color calibration is asked to do,
/// when it is not the default: a store prepared with other filters, sensor
/// or switches is another store. The default adds nothing, so the keys of
/// stores prepared before this was in them stay as they were.
fn calibration_asked(document: &Document) -> Result<String> {
    Ok(match calibration_settings(document) {
        serde_json::Value::Null => String::new(),
        asked => format!(
            "|calibration-asked:{}",
            short_digest(&serde_json::to_string(&asked)?)
        ),
    })
}

/// Where the comet of a comet picture lies on its grid, from the record of
/// its store ([`read_prepared_record`]); `None` for any other picture.
pub fn comet_marks(record: &serde_json::Value) -> Option<crate::stacked_comet::CometMarks> {
    serde_json::from_value(record.get("comet")?.clone()).ok()
}

/// Where the record of a store [`prepare_store`] wrote is kept:
/// `<store>.prepared.json`.
pub fn prepared_record_path(store: &Path) -> PathBuf {
    store.with_extension("prepared.json")
}

/// The record beside the store at `store`, when it is that store's: what
/// color calibration did, the planes stretched for display, the automatic
/// crop and the steps the store was prepared with. `None` when there is no
/// record, it cannot be read, or it was written for another store, as when
/// a run replaced the store and stopped before it wrote the record.
///
/// A record written before records carried their store's key cannot be
/// checked, and is read as it is.
pub fn read_prepared_record(store: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(prepared_record_path(store)).ok()?;
    let record: serde_json::Value = serde_json::from_str(&text).ok()?;
    if !record_is_of_store(&record, store) {
        return None;
    }
    Some(record)
}

/// The stars the run that prepared the store at `store` measured as
/// saturated, by input, as the strokes of each input's mask of saturated
/// stars ([`crate::studio::Document::show_saturated_stars`]). Empty when
/// the run measured none.
pub fn read_saturated_stars(store: &Path) -> BTreeMap<String, Vec<crate::studio::Stroke>> {
    read_prepared_record(store)
        .and_then(|record| record.get("saturated_stars").cloned())
        .and_then(|stars| {
            serde_json::from_value::<BTreeMap<String, Vec<crate::saturated_stars::SaturatedStar>>>(
                stars,
            )
            .ok()
        })
        .unwrap_or_default()
        .into_iter()
        .map(|(input, stars)| (input, stars.iter().map(|star| star.stroke()).collect()))
        .collect()
}

/// How the run that prepared the store at `store` made each sum of lines,
/// by the sum's name: each line's weight and its measured signal over
/// noise, in words. Empty when the store has no sum, or was prepared
/// before the record kept them.
pub fn read_line_sums(store: &Path) -> BTreeMap<String, String> {
    read_prepared_record(store)
        .and_then(|record| record.get("line_sums").cloned())
        .and_then(|sums| serde_json::from_value(sums).ok())
        .unwrap_or_default()
}

/// How preparing a store filled each stack's saturated parts from shorter
/// exposures, or why it did not, in words by the input's name
/// ([`crate::short_exposures`]).
pub fn read_short_exposures(store: &Path) -> BTreeMap<String, String> {
    read_prepared_record(store)
        .and_then(|record| record.get("short_exposures").cloned())
        .and_then(|found| serde_json::from_value(found).ok())
        .unwrap_or_default()
}

/// The share of each stack that is empty edge, from 0 to 1, by input, as
/// the run that prepared the store at `store` found them
/// ([`crate::empty_edges`]): the stacks that have any. `None` when the
/// store was prepared before empty edges were looked for.
pub fn read_empty_edges(store: &Path) -> Option<BTreeMap<String, f64>> {
    read_prepared_record(store)
        .and_then(|record| record.get("empty_edges").cloned())
        .and_then(|edges| serde_json::from_value(edges).ok())
}

/// Whether the store at `store` was prepared before empty edges were left
/// out, from stacks whose edges are filled with 0: its record does not
/// keep what was found ([`read_empty_edges`]), and one of its stacks has
/// an empty edge of zeros ([`crate::empty_edges::find`]). Such a store
/// read the zeros as dark sky, so it is worth preparing again. The stacks
/// are read from the store at a quarter of their size, which is quick.
pub fn zero_edges_were_read_as_sky(store: &Path) -> bool {
    if read_empty_edges(store).is_some() {
        return false;
    }
    let Ok(opened) = TileStore::open(store) else {
        return false;
    };
    let Ok(level) = opened.level(2.min(opened.levels().saturating_sub(1))) else {
        return false;
    };
    let shape = crate::studio::RegionReader::shape(&level);
    let whole = crate::image_steps::Region {
        x: 0,
        y: 0,
        width: shape.width,
        height: shape.height,
    };
    let names = opened.channel_names().to_vec();
    names
        .iter()
        .enumerate()
        .filter(|(_, name)| name.is_stack())
        .any(|(at, _)| {
            level
                .read_planes(whole, &[at])
                .ok()
                .and_then(|mut plane| {
                    // A pixel without a sample was never read as sky, so
                    // only zeros count here.
                    for sample in &mut plane {
                        if !sample.is_finite() {
                            *sample = 1.0;
                        }
                    }
                    LinearImage::new(shape.width, shape.height, 1, plane).ok()
                })
                .is_some_and(|image| crate::empty_edges::find(&image).is_some())
        })
}

/// Whether `record`, as read from beside the store at `store`, is that
/// store's record: its key is the store's, or it has none, as records had
/// before they carried one.
pub fn record_is_of_store(record: &serde_json::Value, store: &Path) -> bool {
    match record.get("store_key") {
        None => true,
        Some(key) => TileStore::open(store)
            .ok()
            .is_some_and(|opened| key.as_str() == Some(opened.key())),
    }
}

/// A share from 0 to 1 as a percentage in words: to one decimal under a
/// tenth, whole above, and "under 0.1%" for a share that would round to
/// none.
pub fn share_words(share: f64) -> String {
    let percent = share * 100.0;
    if percent < 0.1 {
        "under 0.1%".to_string()
    } else if percent < 10.0 {
        format!("{percent:.1}%")
    } else {
        format!("{percent:.0}%")
    }
}

/// The first 16 bytes of the SHA-256 of `text`, in hex.
pub(crate) fn short_digest(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether a stretch must see the whole image to be resolved, as the
/// layered stretches do: a channel with one is stretched when the store is
/// prepared.
fn needs_whole_image(stage: &StackStretchRequest) -> bool {
    matches!(
        stage.model,
        seiza_stretch::StretchModel::Layered(_) | seiza_stretch::StretchModel::LayeredHdr(_)
    )
}

/// Whether the file at `path` can be used as a stack's clipping map, told
/// from its header and its size without reading its samples: `Ok(false)`
/// when there is no file, and an error that explains why a file there
/// cannot be used. A map is one plane, and its file holds every sample the
/// header declares.
///
/// [`planned_key`] and [`prepare_store`] both decide with this whether a
/// stack has a map, so a store's key is the one planned for it.
pub fn clipping_map_usable(path: &Path) -> std::result::Result<bool, String> {
    if !path.is_file() {
        return Ok(false);
    }
    let unreadable =
        |error: &dyn std::fmt::Display| format!("{} could not be read: {error}", path.display());
    let header = seiza_fits::read_header(path).map_err(|error| unreadable(&error))?;
    let number = |key: &str| {
        header
            .iter()
            .find(|(name, _)| name == key)
            .and_then(|(_, value)| value.as_i64())
    };
    let planes = match number("NAXIS") {
        Some(2) => 1,
        Some(3) => number("NAXIS3").unwrap_or(0),
        _ => 0,
    };
    if planes != 1 {
        return Err(format!("{} has {planes} channels, not one", path.display()));
    }
    let samples =
        number("NAXIS1").unwrap_or(0).max(0) as u64 * number("NAXIS2").unwrap_or(0).max(0) as u64;
    let bytes = samples * (number("BITPIX").unwrap_or(0).unsigned_abs() / 8);
    let length = std::fs::metadata(path)
        .map_err(|error| unreadable(&error))?
        .len();
    // The header is at least one FITS block before the samples.
    const FITS_BLOCK: u64 = 2880;
    if samples == 0 || length < FITS_BLOCK + bytes {
        return Err(format!(
            "{} is cut short: it is {length} bytes, and its header declares {bytes} bytes of samples",
            path.display()
        ));
    }
    Ok(true)
}

/// Where the samples of the stack file at `path` saturate, as the file
/// says, on the scale PSF Studio reads them on, with what the level came
/// from: the file's SATURATE or SATLEVEL header, or else the top of the
/// range its samples are declared to span, read by Seiza's
/// [`seiza_stacking::saturation_level`] for an integer file and by
/// [`crate::image_io::declared_full_scale`] for a file that declares its
/// range, such as a WBPP master's 0 to 1. `None` for a float file that
/// declares neither, as many stackers write: a person gives its level.
pub fn stack_saturation_level(path: &Path) -> Option<(f64, &'static str)> {
    use seiza_stacking::SaturationSource;
    let header = seiza_image_io::read_header(path).ok()?;
    match seiza_stacking::saturation_level(&header.cards) {
        Some(level) => Some((
            f64::from(level.level),
            match level.source {
                SaturationSource::Saturate | SaturationSource::Satlevel => {
                    "the file's saturation header"
                }
                SaturationSource::Encoding => "the file's full scale",
            },
        )),
        None => {
            crate::image_io::declared_full_scale(path).map(|level| (level, "the file's full scale"))
        }
    }
}

/// `config` with a saturation level for each of `stacks` that has no usable
/// clipping map and whose level no person gave: the level its file declares
/// ([`stack_saturation_level`]). Continuum subtraction fits only inputs it
/// knows the saturation of. With each level added and what it came from.
///
/// [`prepare_store`] and [`planned_key`] both fill the levels with this,
/// so a store's key is the one planned for it.
fn with_declared_saturation(
    config: &EmissionProcessing,
    stacks: &[&PrepareStack],
) -> (EmissionProcessing, Vec<(StackColorRole, f64, &'static str)>) {
    let mut config = config.clone();
    let mut declared = Vec::new();
    for stack in stacks {
        let mapped = stack
            .clipping
            .as_deref()
            .is_some_and(|path| clipping_map_usable(path) == Ok(true));
        if mapped || config.saturation.contains_key(&stack.role) {
            continue;
        }
        if let Some((level, from)) = stack_saturation_level(&stack.path) {
            config.saturation.insert(stack.role, level);
            declared.push((stack.role, level, from));
        }
    }
    (config, declared)
}

/// A stack's clipping map: `Ok(None)` when there is none at `path`, and an
/// error that explains why one there cannot be used.
pub fn read_clipping_map(path: &Path) -> std::result::Result<Option<LinearImage>, String> {
    if !path.exists() {
        return Ok(None);
    }
    // Read as written: the map holds fractions, not samples a stack scales.
    match seiza_stacking::FitsFrame::open(path) {
        Ok(frame) if frame.image.channels == 1 => Ok(Some(frame.image)),
        Ok(frame) => Err(format!(
            "{} has {} channels, not one",
            path.display(),
            frame.image.channels
        )),
        Err(error) => Err(format!("{} could not be read: {error}", path.display())),
    }
}

/// The file in a sources folder that lists the picture's stacks, which
/// [`stacks_of_sources`] reads to prepare the picture again.
pub const SOURCES_FILE: &str = "sources.json";
/// The file in a sources folder that says where each stack file is, by its
/// identity, for stacks read in place rather than downloaded.
pub const PATHS_FILE: &str = "paths.json";

/// The name of a channel stack in a picture's sources folder. One stack
/// job can hold several channels, one per group.
pub fn stack_file_name(job_id: &str, group_index: u64) -> String {
    format!("{job_id}-{group_index}.fits")
}

/// The name of a channel stack that is an XISF file in a picture's sources
/// folder. Seiza chooses the container by the file's extension, so a copy
/// of an XISF stack keeps it.
pub fn xisf_stack_file_name(job_id: &str, group_index: u64) -> String {
    format!("{job_id}-{group_index}.xisf")
}

/// Whether `path` has the extension of an XISF file.
pub fn is_xisf_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("xisf") || extension.eq_ignore_ascii_case("xish")
        })
}

/// The name of a stack's clipping map in a picture's sources folder.
pub fn clipped_file_name(job_id: &str, group_index: u64) -> String {
    format!("{job_id}-{group_index}-clipped.fits")
}

/// Where a stack's coverage and rejection maps are kept: beside the stack
/// file at `stack`, under its name. `group-2.fits` keeps them in
/// `group-2-maps.json`. PSF Guard and PSF Studio's stacker write them with
/// the stack, and a picture's sources folder holds a downloaded stack's the
/// same way.
pub fn stack_maps_path_beside(stack: &Path) -> PathBuf {
    let stem = stack.file_stem().unwrap_or_default().to_string_lossy();
    stack.with_file_name(format!("{stem}-maps.json"))
}

/// One stack a sources folder lists, as [`prepare_store`] takes it: where
/// its file is, and what its tools' results and the store are keyed by.
/// The file is the one [`PATHS_FILE`] gives for the stack, for a stack
/// read in place, or the one downloaded to the folder.
pub fn listed_stack(
    folder: &Path,
    role: StackColorRole,
    job_id: &str,
    group_index: u64,
    revision: &str,
) -> PrepareStack {
    let path = std::fs::read_to_string(folder.join(PATHS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<BTreeMap<String, PathBuf>>(&text).ok())
        .and_then(|paths| paths.get(job_id).cloned())
        .unwrap_or_else(|| {
            let path = folder.join(stack_file_name(job_id, group_index));
            // A folder downloaded before the group was in the name.
            let before = folder.join(format!("{job_id}.fits"));
            // A stack copied from an XISF file, as a workspace holds it.
            let xisf = folder.join(xisf_stack_file_name(job_id, group_index));
            if path.exists() {
                path
            } else if xisf.exists() {
                xisf
            } else if before.exists() {
                before
            } else {
                path
            }
        });
    PrepareStack::of_job(
        role,
        path,
        job_id,
        group_index,
        revision,
        Some(folder.join(clipped_file_name(job_id, group_index))),
    )
}

impl PrepareStack {
    /// A channel stack PSF Guard built, as group `group_index` of the
    /// stack job `job_id` at `revision`, read from `path`. Its tools'
    /// results and the store are keyed by the job, the group and the
    /// revision, so a store PSF Guard's server prepares from the stack in
    /// place and one PSF Studio prepares from a download of it have the
    /// same key.
    pub fn of_job(
        role: StackColorRole,
        path: PathBuf,
        job_id: &str,
        group_index: u64,
        revision: &str,
        clipping: Option<PathBuf>,
    ) -> Self {
        Self {
            role,
            path,
            source: format!("mono:{job_id}:{group_index}"),
            revision: revision.to_string(),
            key: format!("{job_id}:{group_index}:{revision}"),
            clipping,
            stars: false,
        }
    }
}

/// The stacks a picture's sources folder lists in [`SOURCES_FILE`], in its
/// order, the reference first: what a picture is prepared from again when
/// its tools run.
pub fn stacks_of_sources(folder: &Path) -> Result<Vec<PrepareStack>> {
    let listing = folder.join(SOURCES_FILE);
    let text = std::fs::read_to_string(&listing)
        .with_context(|| format!("reading {}", listing.display()))?;
    let records: Vec<serde_json::Value> =
        serde_json::from_str(&text).with_context(|| format!("reading {}", listing.display()))?;
    records
        .iter()
        .map(|record| {
            let text = |key: &str| {
                record[key]
                    .as_str()
                    .with_context(|| format!("{} lists a stack with no {key}", listing.display()))
            };
            let role: StackColorRole = serde_json::from_value(record["role"].clone())
                .with_context(|| {
                    format!("{} lists a stack of {}", listing.display(), record["role"])
                })?;
            let group = record["group_index"].as_u64().unwrap_or(0);
            Ok(PrepareStack {
                stars: record["stars"].as_bool().unwrap_or(false),
                ..listed_stack(
                    folder,
                    role,
                    text("job_id")?,
                    group,
                    text("artifact_revision")?,
                )
            })
        })
        .collect()
}

/// Writes the list of a picture's stack files into its sources folder, as
/// [`stacks_of_sources`] and `psf-guard studio-prepare` read it, so Run
/// tools can prepare the picture again: each file's channel, identity and
/// revision, and where it is. The first file's grid, `first_size` wide and
/// high, is the picture's.
pub fn write_file_sources(
    folder: &Path,
    stacks: &[StackFile],
    first_size: (usize, usize),
) -> Result<()> {
    // Every path is checked before anything is written.
    let paths: BTreeMap<&str, &str> = stacks
        .iter()
        .map(|stack| Ok((stack.identity.as_str(), unicode_path(&stack.path)?)))
        .collect::<Result<_>>()?;
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let listed = stacks
        .iter()
        .enumerate()
        .map(|(at, stack)| {
            let orientation = (at == 0).then(|| {
                serde_json::json!({
                    "convention": "source_frame",
                    "version": seiza_stacking::SKY_ORIENTATION_VERSION,
                    "source": "file",
                    "output_width": first_size.0,
                    "output_height": first_size.1,
                    "source_to_output": seiza_stacking::AffineTransform::IDENTITY,
                })
            });
            let mut record = serde_json::json!({
                "role": stack.role,
                "filter_name": role_name(stack.role)?,
                "label": stack.label,
                "exposure_group": null,
                "job_id": stack.identity,
                "group_index": 0,
                "artifact_revision": stack.revision,
                "accepted_frames": 0,
                "total_exposure_seconds": null,
                "reference_image_id": null,
                "sky_orientation": orientation,
                "registration_transform": null,
            });
            // Only a channel split from a one-shot-color stack says so, so
            // the list of a picture from mono files reads as it did.
            if let Some(origin) = &stack.osc {
                record["osc"] = serde_json::to_value(origin)?;
            }
            // Only stars in a file of their own say so.
            if stack.stars {
                record["stars"] = serde_json::Value::Bool(true);
            }
            // Only a stack made on a comet says so.
            if stack.comet {
                record["comet"] = serde_json::Value::Bool(true);
            }
            // Only a stack fused from several files lists them.
            if let Some(fused) = &stack.fused {
                record["fused_from"] = serde_json::to_value(fused)?;
            }
            Ok(record)
        })
        .collect::<Result<Vec<_>>>()?;
    write_atomically(
        &folder.join(PATHS_FILE),
        serde_json::to_string_pretty(&paths)?,
    )?;
    write_atomically(
        &folder.join(SOURCES_FILE),
        serde_json::to_string_pretty(&listed)?,
    )
}

/// One stack file a person has, as a picture's source.
#[derive(Clone, Debug)]
pub struct StackFile {
    pub role: StackColorRole,
    /// The file, as a whole path.
    pub path: PathBuf,
    /// The file's identity: the tools' results are kept under it, and a
    /// changed file gets a new one.
    pub identity: String,
    /// The file's size and time, which change when it is written again.
    pub revision: String,
    /// The file's name, for a person to read.
    pub label: String,
    /// The one-shot-color stack this channel was split from, when the
    /// picture's file is one: `path` is then the channel's own file, made
    /// from it.
    pub osc: Option<OscOrigin>,
    /// Whether the file holds the stars of its channel's stack alone
    /// ([`PrepareStack::stars`]).
    pub stars: bool,
    /// Whether the file is its channel's stack made on a comet: the
    /// picture's second set of stacks, placed by the channel's stack made
    /// on the stars ([`Document::follow_comet`]).
    pub comet: bool,
    /// The stack files this channel's stack was fused from, when a person
    /// has more than one stack of the channel: `path` is then the fused
    /// stack, a file in the picture's sources folder.
    pub fused: Option<FusedOrigin>,
}

/// The stack files a person marked as other than a channel's stack, beyond
/// what the files' names and headers say: stars removed in another program
/// ([`StackFile::stars`]) and stacks made on a comet ([`StackFile::comet`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileMarks {
    pub stars: Vec<PathBuf>,
    pub comets: Vec<PathBuf>,
}

/// The one-shot-color stack file a channel stack was split from, as a
/// picture's sources folder records it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OscOrigin {
    /// The one-shot-color stack's file, as a whole path.
    pub file: PathBuf,
    /// The stack's FILTER header, when it has one.
    #[serde(default)]
    pub filter: Option<String>,
    /// How the stack was split.
    pub split: OscSplit,
}

/// The stack files one channel's stack was fused from, as a picture's
/// sources folder records it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FusedOrigin {
    /// The channel's stacks, in the order a person listed their files.
    pub parts: Vec<FusedPart>,
    /// Which of `parts` gives the fused stack its levels. Unless the
    /// picture covers all the sky its stacks show, the stack is on that
    /// part's pixels or on those of a stack of another channel.
    pub grid: usize,
}

/// One of the stacks a channel's stack was fused from.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FusedPart {
    /// The stack file a person has, as a whole path: for a channel split
    /// from a one-shot-color stack, that stack's file.
    pub file: PathBuf,
    /// The one-shot-color stack the channel was split from, when the file
    /// is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub osc: Option<OscOrigin>,
}

impl FusedPart {
    /// The part `stack` is.
    pub fn of(stack: &StackFile) -> Self {
        Self {
            file: stack
                .osc
                .as_ref()
                .map_or_else(|| stack.path.clone(), |origin| origin.file.clone()),
            osc: stack.osc.clone(),
        }
    }
}

/// The stack `parts`, a channel's stacks, are fused into, or the file one
/// stack is placed in on the picture's canvas: a file in `folder`, the
/// picture's sources folder, with `grid` the part that gives its levels.
///
/// The file is named by its identity, which is made of `made_with`, how
/// and on what canvas it is made, and the parts' identities in their order.
/// So a file that is there already is these stacks fused this way, and is
/// kept; a changed stack file, another list, another canvas or a newer way
/// of fusing give another file. Nothing is written here.
pub fn fused_stack_file(
    parts: &[StackFile],
    grid: usize,
    made_with: &str,
    folder: &Path,
) -> Result<StackFile> {
    use sha2::{Digest, Sha256};
    let Some(first) = parts.first() else {
        bail!("no stacks were given to fuse");
    };
    let mut hasher = Sha256::new();
    hasher.update(format!("fused|{made_with}").as_bytes());
    for part in parts {
        hasher.update(format!("|{}", part.identity).as_bytes());
    }
    let identity: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let names: Vec<&str> = parts.iter().map(|part| part.label.as_str()).collect();
    Ok(StackFile {
        role: first.role,
        path: folder.join(stack_file_name(&identity, 0)),
        revision: identity.clone(),
        identity,
        label: match names.as_slice() {
            [one] => (*one).to_string(),
            several => format!("Fused: {}", several.join(", ")),
        },
        osc: None,
        stars: false,
        comet: false,
        fused: Some(FusedOrigin {
            parts: parts.iter().map(FusedPart::of).collect(),
            grid,
        }),
    })
}

impl StackFile {
    /// Reads where `path` is and when it was last written.
    ///
    /// A picture's sources folder lists each file's path as text
    /// ([`write_file_sources`]), so a path that is not valid Unicode is
    /// refused here, before any store is written for it.
    pub fn new(role: StackColorRole, path: &Path) -> Result<Self> {
        let path =
            std::fs::canonicalize(path).with_context(|| format!("finding {}", path.display()))?;
        unicode_path(&path)?;
        if !crate::image_io::is_image_path(&path) {
            bail!("{} is not a FITS or XISF file", path.display());
        }
        let stamp =
            std::fs::metadata(&path).with_context(|| format!("reading {}", path.display()))?;
        let modified = stamp
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_nanos());
        let identity = file_identity(&path, stamp.len(), modified);
        let label = path.file_name().map_or_else(
            || role_name(role).unwrap_or_default(),
            |file| file.to_string_lossy().into_owned(),
        );
        Ok(Self {
            role,
            identity,
            revision: format!("{}-{modified}", stamp.len()),
            label,
            path,
            osc: None,
            stars: false,
            comet: false,
            fused: None,
        })
    }

    /// The file as a stack to prepare, read in place.
    pub fn stack(&self) -> PrepareStack {
        PrepareStack {
            role: self.role,
            path: self.path.clone(),
            source: format!("mono:{}:0", self.identity),
            revision: self.revision.clone(),
            key: format!("{}:0:{}", self.identity, self.revision),
            clipping: None,
            stars: self.stars,
        }
    }
}

/// `path` as text, or an error that explains why a path that is not valid
/// Unicode cannot be a picture's source.
fn unicode_path(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| {
        anyhow::anyhow!(
            "{} cannot be a picture's source: the sources folder lists files by path as \
             Unicode text, and this path is not valid Unicode. Rename the file or its folder.",
            path.display()
        )
    })
}

/// A file's identity: the SHA-256 of its whole path, as the system spells
/// it, its size and its modification time, in nanoseconds.
fn file_identity(path: &Path, size: u64, modified: u128) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(path.as_os_str().as_encoded_bytes());
    hasher.update(format!("|{size}|{modified}").as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A stack file's channel: its FILTER header, classified as PSF Guard
/// classifies a filter's name, or failing that the parts of the file's
/// name.
pub fn channel_of_file(path: &Path) -> Result<StackColorRole> {
    let header =
        seiza_image_io::read_header(path).with_context(|| format!("reading {}", path.display()))?;
    let from_header = crate::image_io::header_text(&header.cards, "FILTER")
        .and_then(|filter| crate::color::classify_filter(filter.trim()));
    let from_name = || {
        let name = path.file_stem()?.to_string_lossy().into_owned();
        // The last part that is a filter's name: a target's name comes
        // first in most file names.
        name.split(|character: char| !character.is_alphanumeric())
            .rev()
            .find_map(crate::color::classify_filter)
    };
    from_header.or_else(from_name).ok_or_else(|| {
        anyhow::anyhow!(
            "neither the FILTER header nor the file name of {} identifies a filter",
            path.display()
        )
    })
}

/// Whether a stack file's name says it holds the stars of a stack alone:
/// one of the parts of its name is `stars`, in any case, as in
/// `M42_Ha_stars.fits`. A starless stack named `M42_Ha_starless.fits` is
/// a stack.
pub fn is_stars_file_name(path: &Path) -> bool {
    name_has_part(path, "stars")
}

/// Whether a stack file's name says the stack is starless: one of the
/// parts of its name is `starless`, in any case, as in
/// `M42_Ha_starless.fits`.
pub fn is_starless_file_name(path: &Path) -> bool {
    name_has_part(path, "starless")
}

/// Whether one of the parts of the name of the file at `path`, split where
/// it is not a letter or a digit, is `part` in any case.
fn name_has_part(path: &Path, part: &str) -> bool {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .is_some_and(|stem| {
            stem.split(|character: char| !character.is_alphanumeric())
                .any(|other| other.eq_ignore_ascii_case(part))
        })
}

/// How a one-shot-color stack file is split unless a person says: by its
/// FILTER header, or failing that by the file's name
/// ([`OscMode::for_filter`](crate::osc::OscMode::for_filter)). Returns the
/// FILTER header with it.
pub fn default_split_of_file(path: &Path) -> Result<(OscSplit, Option<String>)> {
    let header =
        seiza_image_io::read_header(path).with_context(|| format!("reading {}", path.display()))?;
    let filter = crate::image_io::header_text(&header.cards, "FILTER")
        .map(|filter| filter.trim().to_string())
        .filter(|filter| !filter.is_empty());
    let named = filter.clone().unwrap_or_else(|| {
        path.file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    Ok((OscSplit::for_filter(&named), filter))
}

/// The channel stacks of the one-shot-color stack file at `path`, split as
/// `split` says: one stack file per channel in `folder`, the picture's
/// sources folder.
///
/// Each channel's file is named by its identity, which is made of the
/// stack file's identity, the split's key and the channel. So a file that
/// is there already is this stack split this way, and is kept; a changed
/// stack file, another mode or other responses give other files.
pub fn osc_stack_files(path: &Path, split: &OscSplit, folder: &Path) -> Result<Vec<StackFile>> {
    use sha2::{Digest, Sha256};
    // The stack's own identity and revision, as a mono stack file has them.
    let stack = StackFile::new(StackColorRole::Luminance, path)?;
    let (_, filter) = default_split_of_file(&stack.path)?;
    let key = split.key();
    let files: Vec<StackFile> = split
        .mode
        .roles()
        .iter()
        .map(|&role| {
            let name = role_name(role)?;
            let mut hasher = Sha256::new();
            hasher.update(format!("osc|{}|{key}|{name}", stack.identity).as_bytes());
            let identity: String = hasher
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            Ok(StackFile {
                role,
                path: folder.join(stack_file_name(&identity, 0)),
                identity,
                revision: stack.revision.clone(),
                label: format!("{} · {}", stack.label, role.label()),
                osc: Some(OscOrigin {
                    file: stack.path.clone(),
                    filter: filter.clone(),
                    split: split.clone(),
                }),
                stars: false,
                comet: false,
                fused: None,
            })
        })
        .collect::<Result<_>>()?;
    if files.iter().all(|file| file.path.is_file()) {
        return Ok(files);
    }
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let frame = crate::osc::open_stack(&stack.path)?;
    let (channels, _) = crate::osc::split_stack(&frame.image, split)?;
    for (file, channel) in files.iter().zip(&channels) {
        debug_assert_eq!(file.role, channel.role);
        crate::osc::write_channel(&file.path, channel, &frame.headers, split)?;
    }
    Ok(files)
}

/// The one-shot-color stack files a picture's sources folder lists, each
/// once, in the list's order. Empty for a picture from mono stacks or from
/// a server.
pub fn osc_origins(folder: &Path) -> Vec<OscOrigin> {
    let records: Vec<serde_json::Value> = std::fs::read_to_string(folder.join(SOURCES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut origins: Vec<OscOrigin> = Vec::new();
    for record in &records {
        let split = serde_json::from_value::<OscOrigin>(record["osc"].clone()).ok();
        let fused = fused_origin(record)
            .into_iter()
            .flat_map(|fused| fused.parts)
            .filter_map(|part| part.osc);
        for origin in split.into_iter().chain(fused) {
            if !origins.iter().any(|kept| kept.file == origin.file) {
                origins.push(origin);
            }
        }
    }
    origins
}

/// The stack files the stack of `record`, one of a sources folder's list,
/// was fused from, when it was.
fn fused_origin(record: &serde_json::Value) -> Option<FusedOrigin> {
    serde_json::from_value(record["fused_from"].clone()).ok()
}

/// The stacks of the picture whose sources are in `folder` that were fused
/// from several stack files: each one's channel and the fused stack's file.
pub fn picture_fused_stacks(folder: &Path) -> Vec<(StackColorRole, PathBuf)> {
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok();
    let records: Vec<serde_json::Value> = read(SOURCES_FILE)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let paths: BTreeMap<String, PathBuf> = read(PATHS_FILE)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    records
        .iter()
        .filter(|record| fused_origin(record).is_some())
        .filter_map(|record| {
            let role = serde_json::from_value(record["role"].clone()).ok()?;
            Some((role, paths.get(record["job_id"].as_str()?)?.clone()))
        })
        .collect()
}

/// For each channel of the picture whose sources are in `folder`, the stack
/// file a person has whose pixels the channel's stack is on: the file
/// itself, the one-shot-color stack it was split from, or for a stack fused
/// from several files the one the fused stack has the pixels of. Stars and
/// stacks made on a comet are not listed. Empty for a picture from a
/// server.
pub fn picture_grid_files(folder: &Path) -> BTreeMap<StackColorRole, PathBuf> {
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok();
    let records: Vec<serde_json::Value> = read(SOURCES_FILE)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let paths: BTreeMap<String, PathBuf> = read(PATHS_FILE)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    records
        .iter()
        .filter(|record| record["stars"] != true && record["comet"] != true)
        .filter_map(|record| {
            let role = serde_json::from_value(record["role"].clone()).ok()?;
            let file = match fused_origin(record) {
                Some(fused) => fused.parts.get(fused.grid)?.file.clone(),
                None => match serde_json::from_value::<OscOrigin>(record["osc"].clone()) {
                    Ok(origin) => origin.file,
                    Err(_) => paths.get(record["job_id"].as_str()?)?.clone(),
                },
            };
            Some((role, file))
        })
        .collect()
}

/// What a picture's sources folder records about one input's stack.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct StackFacts {
    /// The input the stack is, such as `ha` or `red`, or `ha.2` for a
    /// further stack of a channel.
    pub channel: String,
    /// The stack's name, for a person to read, when the folder has one.
    pub label: Option<String>,
    /// The filter's name, as the stack's maker recorded it.
    pub filter: Option<String>,
    /// How many frames went into the stack, when that is known.
    pub frames: Option<u64>,
    /// The stack's total exposure in seconds, when that is known.
    pub exposure_seconds: Option<f64>,
    /// The stack's file on this computer, when it is read in place.
    pub file: Option<PathBuf>,
    /// The one-shot-color stack the channel was split from, with how.
    pub osc: Option<OscOrigin>,
    /// Whether the stack has a clipping map, which records where it
    /// saturated pixel by pixel.
    pub clipping_map: bool,
    /// Where the stack saturates as its file says, with what that came
    /// from ([`stack_saturation_level`]), when it does.
    pub saturation: Option<(f64, &'static str)>,
    /// The stack's coverage and rejection maps, when they were kept with
    /// it ([`stack_maps_path_beside`]). For a channel split from a
    /// one-shot-color stack, that stack's maps.
    pub maps: Option<PathBuf>,
}

/// What a picture's sources folder records about each input's stack, in
/// the folder's order. Empty when the folder has no list.
pub fn stack_facts(folder: &Path) -> Vec<StackFacts> {
    let records: Vec<serde_json::Value> = std::fs::read_to_string(folder.join(SOURCES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let paths: BTreeMap<String, PathBuf> = std::fs::read_to_string(folder.join(PATHS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    records
        .iter()
        .zip(listed_input_names(&records))
        .filter_map(|(record, input)| {
            let text = |key: &str| record[key].as_str().map(str::to_string);
            // The stack's own file and its clipping map, read in place or
            // downloaded.
            let listed = serde_json::from_value::<StackColorRole>(record["role"].clone())
                .ok()
                .zip(record["job_id"].as_str())
                .map(|(role, job)| {
                    listed_stack(
                        folder,
                        role,
                        job,
                        record["group_index"].as_u64().unwrap_or(0),
                        record["artifact_revision"].as_str().unwrap_or_default(),
                    )
                });
            let clipping_map = listed.as_ref().is_some_and(|stack| {
                stack
                    .clipping
                    .as_deref()
                    .is_some_and(|path| clipping_map_usable(path) == Ok(true))
            });
            let osc: Option<OscOrigin> = serde_json::from_value(record["osc"].clone()).ok();
            // A split channel's file is made from the one-shot-color
            // stack, which is the one the maps were kept with.
            let maps = osc
                .as_ref()
                .map(|origin| origin.file.as_path())
                .or(listed.as_ref().map(|stack| stack.path.as_path()))
                .map(stack_maps_path_beside)
                .filter(|path| path.is_file());
            Some(StackFacts {
                clipping_map,
                maps,
                saturation: listed
                    .as_ref()
                    .and_then(|stack| stack_saturation_level(&stack.path)),
                channel: input?,
                label: text("label"),
                filter: text("filter_name"),
                // A list written for stack files records no frames as 0.
                frames: record["accepted_frames"]
                    .as_u64()
                    .filter(|frames| *frames > 0),
                exposure_seconds: record["total_exposure_seconds"]
                    .as_f64()
                    .filter(|seconds| *seconds > 0.0),
                file: record["job_id"]
                    .as_str()
                    .and_then(|job| paths.get(job).cloned()),
                osc,
            })
        })
        .collect()
}

/// The stack files a picture was opened from, each once, in its sources
/// folder's order: a one-shot-color stack's own file for the channels split
/// from it, and each mono stack's file. `None` when the folder lists a
/// stack that is not a file of this computer's, as a server's is.
pub fn picture_files(folder: &Path) -> Option<Vec<PathBuf>> {
    let records: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(folder.join(SOURCES_FILE)).ok()?).ok()?;
    let paths: BTreeMap<String, PathBuf> =
        serde_json::from_str(&std::fs::read_to_string(folder.join(PATHS_FILE)).ok()?).ok()?;
    let mut files: Vec<PathBuf> = Vec::new();
    for record in &records {
        // A stack fused from several files is listed by those files.
        let of_record = match fused_origin(record) {
            Some(fused) => fused.parts.into_iter().map(|part| part.file).collect(),
            None => vec![
                match serde_json::from_value::<OscOrigin>(record["osc"].clone()) {
                    Ok(origin) => origin.file,
                    Err(_) => paths.get(record["job_id"].as_str()?)?.clone(),
                },
            ],
        };
        for file in of_record {
            if !files.contains(&file) {
                files.push(file);
            }
        }
    }
    (!files.is_empty()).then_some(files)
}

/// The channel of each stack file a picture was opened from, as its
/// sources folder lists it: what the file's FILTER header or name gave, or
/// what a person chose for it. A one-shot-color stack has several channels
/// and is not listed. Empty for a picture from a server.
pub fn picture_roles(folder: &Path) -> BTreeMap<PathBuf, StackColorRole> {
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok();
    let records: Vec<serde_json::Value> = read(SOURCES_FILE)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let paths: BTreeMap<String, PathBuf> = read(PATHS_FILE)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    records
        .iter()
        .filter(|record| record["osc"].is_null())
        .flat_map(|record| {
            let Ok(role) = serde_json::from_value::<StackColorRole>(record["role"].clone()) else {
                return Vec::new();
            };
            // Each file a stack was fused from is that channel's, except
            // a one-shot-color stack, which has several.
            let files: Vec<PathBuf> = match fused_origin(record) {
                Some(fused) => fused
                    .parts
                    .into_iter()
                    .filter(|part| part.osc.is_none())
                    .map(|part| part.file)
                    .collect(),
                None => record["job_id"]
                    .as_str()
                    .and_then(|job| paths.get(job).cloned())
                    .into_iter()
                    .collect(),
            };
            files.into_iter().map(|file| (file, role)).collect()
        })
        .collect()
}

/// The files a picture's sources folder marks ([`FileMarks`]), each once:
/// the files of [`picture_files`] that hold stars rather than stacks, and
/// those that are stacks made on a comet. Empty for a picture with none,
/// and for a picture from a server.
pub fn picture_marks(folder: &Path) -> FileMarks {
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok();
    let records: Vec<serde_json::Value> = read(SOURCES_FILE)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let paths: BTreeMap<String, PathBuf> = read(PATHS_FILE)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let marked = |key: &str| {
        let mut files: Vec<PathBuf> = Vec::new();
        for record in records.iter().filter(|record| record[key] == true) {
            let file = match serde_json::from_value::<OscOrigin>(record["osc"].clone()) {
                Ok(origin) => Some(origin.file),
                Err(_) => record["job_id"]
                    .as_str()
                    .and_then(|job| paths.get(job).cloned()),
            };
            if let Some(file) = file
                && !files.contains(&file)
            {
                files.push(file);
            }
        }
        files
    };
    FileMarks {
        stars: marked("stars"),
        comets: marked("comet"),
    }
}

/// Whether the stack file at `path` was made on a comet by PSF Guard or
/// Seiza: its headers record where the comet lies
/// ([`crate::stacked_comet::STACKED_COMET_CARDS`]). A file that cannot be
/// read is not.
pub fn is_comet_stack_file(path: &Path) -> bool {
    seiza_image_io::read_header(path)
        .is_ok_and(|header| crate::stacked_comet::StackedComet::from_cards(&header.cards).is_some())
}

/// What a picture from stack files is called: what the first file shows,
/// from its OBJECT header, or the file's name. A file stored under its
/// hash names nothing a person chose, and gives "Untitled picture".
pub fn picture_title(headers: &[(String, seiza_fits::HeaderValue)], first: &Path) -> String {
    crate::image_io::header_text(headers, "OBJECT")
        .map(|object| object.trim().to_string())
        .filter(|object| !object.is_empty())
        .unwrap_or_else(|| {
            first
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .filter(|stem| !crate::studio::is_generated_name(stem))
                .unwrap_or_else(|| crate::studio::UNTITLED_PICTURE.to_string())
        })
}

/// The names documents had when they were named after the setup they
/// started from.
const SETUP_NAMES: [&str; 2] = ["PSF Guard default color", "Default"];

/// A picture's document: the one saved at `saved`, when there is one, else
/// a new one for `roles` ([`new_document`]). A saved document named after
/// the setup it started from, as they were before, takes the picture's
/// title, and is saved with it.
///
/// `comet_set` is the number of the set of the picture's stacks made on a
/// comet, when it has one ([`Document::follow_comet`]). A new picture then
/// starts from the comet recipe; a saved one keeps its layers, and a person
/// can choose the recipe.
pub fn picture_document(
    title: &str,
    roles: &[StackColorRole],
    comet_set: Option<u32>,
    saved: Option<&Path>,
) -> Result<Document> {
    let Some(path) = saved else {
        let mut document = new_document(title, roles)?;
        if let Some(set) = comet_set {
            document.follow_comet(set, true);
        }
        return Ok(document);
    };
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut document = Document::from_json(&text)?;
    let mut changed = false;
    if SETUP_NAMES.contains(&document.name.as_str()) && title != document.name {
        document.name = title.to_string();
        changed = true;
    }
    // A further stack of a channel the picture did not have when the
    // document was saved becomes an input of it.
    changed |= add_numbered_inputs(&mut document, roles);
    if let Some(set) = comet_set {
        changed |= document.follow_comet(set, false);
    }
    if changed {
        write_atomically(path, document.to_json())?;
    }
    Ok(document)
}

/// No processing tools: a preparation that leaves the tool and
/// deconvolution steps for later, as PSF Studio opens a picture whose
/// tools this computer cannot run. The picture's record leaves them out.
pub struct NoTools;

impl LinearTools for NoTools {
    type Tool = serde_json::Value;

    fn runs_tools(&self) -> bool {
        false
    }

    fn extend_chain(
        &self,
        _chain: &[serde_json::Value],
        _tool: &serde_json::Value,
    ) -> Option<Vec<serde_json::Value>> {
        None
    }

    fn name(&self, tool: &serde_json::Value) -> String {
        tool["provider"].as_str().unwrap_or("a tool").to_string()
    }

    fn run_chain(
        &self,
        _run: &crate::channels::ChainRun<'_, serde_json::Value>,
        _progress: &dyn Fn(&str, f32),
    ) -> Result<crate::channels::ChainResult> {
        bail!("this preparation runs no processing tools")
    }

    fn deconvolve(
        &self,
        _config: seiza_deconvolution::DeconvolutionConfig,
        _source: &str,
        _revision: &str,
        _frame: &seiza_stacking::FitsFrame,
    ) -> Result<(LinearImage, String)> {
        bail!("this preparation runs no deconvolution")
    }
}

/// A new picture's document: PSF Guard's default color setup for these
/// channels, with the Layered, HDR stretch Studio starts from.
///
/// `roles` are the picture's stacks' roles, in the stacks' order. Where a
/// role comes more than once, the picture has several stacks of that
/// channel: the default setup is made for the first of each, and every
/// further one is an input with the first's own steps and no layer
/// ([`Document::add_numbered_input`]).
pub fn new_document(title: &str, roles: &[StackColorRole]) -> Result<Document> {
    let settings: serde_json::Value = serde_json::from_str(crate::DEFAULT_COLOR_SETTINGS)?;
    let mut first_of_each: Vec<StackColorRole> = Vec::new();
    for role in roles {
        if !first_of_each.contains(role) {
            first_of_each.push(*role);
        }
    }
    let names = first_of_each
        .iter()
        .map(|role| role_name(*role))
        .collect::<Result<Vec<_>, _>>()?;
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut document = crate::studio::document_from_color_setup(title, &settings, &names)?;
    // Broadband color with narrowband lines starts as the narrowband nebula
    // with the stars of red, green and blue: see `starting_recipe`.
    let inputs = document.channels();
    if let Some(recipe) = crate::studio::starting_recipe(&inputs) {
        document.use_recipe(recipe, &inputs);
    }
    document.use_starting_stretch();
    add_numbered_inputs(&mut document, roles);
    Ok(document)
}

/// Gives `document` an input for each further stack of a channel among
/// `roles`, the picture's stacks' roles in order, that it has none for.
/// Returns whether it added one.
fn add_numbered_inputs(document: &mut Document, roles: &[StackColorRole]) -> bool {
    let mut added = false;
    for (at, role) in roles.iter().enumerate() {
        let number = roles[..=at].iter().filter(|other| *other == role).count() as u32;
        if number > 1 {
            added |= document.add_numbered_input(&numbered(role.input_name(), number));
        }
    }
    added
}

/// Places the reference image of each background extraction that has one
/// on the picture's grid, from the picture's sources folder: see
/// [`crate::background_reference`].
pub(crate) fn place_references<T>(
    steps: &mut [LinearStep<T>],
    sources: &Path,
    report: &dyn Fn(&str),
) -> Result<()> {
    for step in steps {
        let LinearStep::Background {
            reference: Some(reference),
            ..
        } = step
        else {
            continue;
        };
        #[cfg(feature = "calibration")]
        {
            let placed = crate::background_reference::place(
                sources,
                &reference.file,
                reference.solution.as_ref(),
            )
            .map_err(anyhow::Error::msg)?;
            report(&format!(
                "  Reference image {}: covers {:.0} % of the picture",
                reference.file.name,
                100.0 * placed.covered
            ));
            reference.placed = Some(std::sync::Arc::new(placed));
        }
        #[cfg(not(feature = "calibration"))]
        {
            let _ = (sources, report);
            bail!(
                "this build reads no plate solutions, so the reference image {} cannot be placed",
                reference.file.name
            );
        }
    }
    Ok(())
}

/// The sums the document's Weighted sum steps that are on ask for, as
/// preparing a store makes them once the other Linear steps have run: one
/// for each input a step names, with the stacks of that input's set among
/// `roles` ([`crate::studio::sum_inputs`]). A step whose set lacks the
/// stack the sum is named for, or a second stack, makes none.
pub fn line_sums(document: &Document, roles: &[StackColorRole]) -> Vec<crate::channels::LineSum> {
    let channels: Vec<String> = roles
        .iter()
        .filter_map(|role| role_name(*role).ok())
        .collect();
    let role_of = |band: &str| {
        roles
            .iter()
            .find(|role| role_name(**role).ok().as_deref() == Some(band))
            .copied()
    };
    let mut sums: Vec<crate::channels::LineSum> = Vec::new();
    for step in &document.stage(StageKind::Linear).steps {
        let StepKind::Operation { settings, .. } = &step.kind else {
            continue;
        };
        if !step.enabled || step.kind.name() != op::LINE_SUM {
            continue;
        }
        let Some(name) = step.band.as_deref() else {
            continue;
        };
        // An input takes one sum: the first step for it.
        if sums.iter().any(|sum| sum.name == name) {
            continue;
        }
        let Some(lines) = crate::studio::sum_inputs(name, &channels) else {
            continue;
        };
        let Some(level) = name.made_from().and_then(role_of) else {
            continue;
        };
        let weights = crate::line_sum::is_manual(settings).then(|| {
            lines
                .iter()
                .map(|line| crate::line_sum::manual_weight(settings, line.role()))
                .collect()
        });
        sums.push(crate::channels::LineSum {
            name: name.to_string(),
            lines: lines.iter().filter_map(|line| role_of(line)).collect(),
            level,
            weights,
        });
    }
    sums
}

/// The document's Linear steps that change the stacks' samples, in its
/// order, as preparing a store runs them: each tool step, deconvolution and
/// background extraction that is on. A color group's tool runs on the
/// group's stacks, when the document has two of them or more; a color
/// group's deconvolution runs on each of the group's stacks.
///
/// With `tools` false, tool steps and deconvolutions are left out, and
/// their ids are returned as the steps not run.
pub fn linear_steps<T: DeserializeOwned>(
    document: &Document,
    roles: &[StackColorRole],
    tools: bool,
) -> Result<(Vec<LinearStep<T>>, BTreeSet<uuid::Uuid>)> {
    let role_of = |band: &str| {
        roles
            .iter()
            .find(|role| role_name(**role).ok().as_deref() == Some(band))
            .copied()
    };
    // A band's stacks: the input's, or each of a color group's that the
    // document has.
    let members_of = |band: &str| -> Vec<StackColorRole> {
        match crate::studio::input_group_members(band) {
            Some(members) => members
                .iter()
                .filter_map(|member| role_of(member))
                .collect(),
            None => role_of(band).into_iter().collect(),
        }
    };
    let mut steps = Vec::new();
    let mut skipped = BTreeSet::new();
    for step in &document.stage(StageKind::Linear).steps {
        let StepKind::Operation { settings, .. } = &step.kind else {
            continue;
        };
        if !step.enabled {
            continue;
        }
        let name = step.kind.name();
        let what = || match &step.band {
            Some(band) => format!("{name} ({band})"),
            None => name.to_string(),
        };
        if name == op::LINEAR_FIT {
            // Each of the group's stacks the document has, fitted to the
            // group's reference.
            let channels: Vec<String> = roles
                .iter()
                .filter_map(|role| role_name(*role).ok())
                .collect();
            let fitted = step.band.as_deref().and_then(|band| {
                let reference = crate::studio::fit_reference(band, settings, &channels)?;
                Some((members_of(band), role_of(&reference)?))
            });
            if let Some((roles, reference)) = fitted {
                steps.push(LinearStep::LinearFit {
                    step: step.id,
                    roles,
                    reference,
                });
            }
            continue;
        }
        if name == op::BACKGROUND {
            // A color group's background extraction is of each of the
            // group's stacks.
            let roles: Vec<StackColorRole> = match &step.band {
                None => roles.to_vec(),
                Some(band) => members_of(band),
            };
            if roles.is_empty() {
                continue;
            }
            let extraction = serde_json::from_value(settings.clone())
                .with_context(|| format!("the settings of {}", what()))?;
            // A tool that extracts the background is left to run later
            // with the other tools, and the step with it.
            let tool = match crate::background_method::tool(settings) {
                Some(_) if !tools => {
                    skipped.insert(step.id);
                    continue;
                }
                Some(tool) => Some(
                    serde_json::from_value(tool.clone())
                        .with_context(|| format!("the tool of {}", what()))?,
                ),
                None => None,
            };
            let reference = crate::background_method::reference(settings).map(|file| {
                Box::new(BackgroundReference {
                    file,
                    solution: crate::background_method::reference_solution(settings).cloned(),
                    placed: None,
                })
            });
            steps.push(LinearStep::Background {
                step: step.id,
                roles,
                extraction,
                tool,
                reference,
            });
        } else if name == op::DECONVOLUTION {
            // A color group's deconvolution deconvolves each of its stacks
            // on its own, with the same settings; one for every input, each
            // stack and the stars taken out of each.
            let targets: Vec<(StackColorRole, bool)> = match step.band.as_deref() {
                None => roles
                    .iter()
                    .flat_map(|role| [(*role, false), (*role, true)])
                    .collect(),
                Some(band) => match band.stars_of() {
                    Some(of) => members_of(of)
                        .into_iter()
                        .map(|role| (role, true))
                        .collect(),
                    None => members_of(band)
                        .into_iter()
                        .map(|role| (role, false))
                        .collect(),
                },
            };
            if targets.is_empty() {
                continue;
            }
            if !tools {
                skipped.insert(step.id);
                continue;
            }
            // Seiza reads every setting or refuses the step. A setting the
            // step leaves out takes the value its slider shows.
            let config: seiza_deconvolution::DeconvolutionConfig =
                serde_json::from_value(crate::studio::filled_settings(name, settings))
                    .with_context(|| format!("the settings of {}", what()))?;
            for (role, stars) in targets {
                steps.push(LinearStep::Deconvolution {
                    step: step.id,
                    role,
                    config,
                    stars,
                });
            }
        } else if is_tool_step(step) {
            // One input or a color group's combined, its stars or a
            // group's stars, or every input: each stack and the stars
            // taken out of each, one at a time.
            let runs: Vec<(Vec<StackColorRole>, String, bool)> = match step.band.as_deref() {
                None => roles
                    .iter()
                    .filter_map(|role| Some((*role, role_name(*role).ok()?)))
                    .flat_map(|(role, name)| {
                        [
                            (vec![role], name.clone(), false),
                            (vec![role], crate::studio::stars_channel(&name), true),
                        ]
                    })
                    .collect(),
                Some(band) => match band.stars_of() {
                    Some(of) => vec![(members_of(of), band.to_string(), true)],
                    None => vec![(members_of(band), band.to_string(), false)],
                },
            };
            let runs: Vec<_> = runs
                .into_iter()
                .filter(|(roles, _, _)| !roles.is_empty())
                .collect();
            if runs.is_empty() {
                continue;
            }
            if !tools {
                skipped.insert(step.id);
                continue;
            }
            for (roles, label, stars) in runs {
                steps.push(LinearStep::Tool {
                    step: step.id,
                    roles,
                    label,
                    tool: serde_json::from_value(settings.clone())
                        .with_context(|| format!("the settings of {}", what()))?,
                    shifted: crate::studio::shifted_pass(settings),
                    stars,
                });
            }
        }
    }
    Ok((steps, skipped))
}

/// Stretches each channel whose stretches include the layered stretch over
/// the whole image, and adds the result as the channel's stretched plane.
/// Returns the planes added or replaced, which are stretched for display.
///
/// The channel is stretched in its last linear state: after the last
/// Linear step that changed it, a background correction there at the
/// strength it ran at, or as stacked. The record keeps that strength, so a
/// change to it shows the store needs preparing again. Calibrated red, green and blue with the same stretches are
/// stretched together, as one color image, so they keep their balance.
///
/// The stars of such a channel follow it: the channel with its stars put
/// back is stretched with the very stretch the starless channel got, and
/// the stars are unscreened from that, so they screen back onto the
/// starless channel as they were. Stars already stretched for display, and
/// the stars in `linear_stars`, which the Star stretch stretches as PSF
/// Studio draws, are left as they are. A line with its continuum
/// subtracted is stretched as its channel's stretch chain resolves for it.
fn stretch_whole_images(
    prepared: &mut RegisteredChannels,
    stretches: &BTreeMap<StackColorRole, Vec<StackStretchRequest>>,
    calibrated: bool,
    already_display: &[String],
    linear_stars: &[String],
    report: &dyn Fn(&str),
) -> Vec<String> {
    let linear = |prepared: &RegisteredChannels, name: &str| prepared.last_state(name);
    // One image of one channel, or three interleaved, and back.
    let combine = |images: &[LinearImage]| -> Result<LinearImage, String> {
        match images {
            [one] => Ok(one.clone()),
            [red, green, blue] => interleave(red, green, blue),
            _ => Err("a group is one channel or three".to_string()),
        }
    };
    let split = |image: &LinearImage| -> Vec<Vec<f32>> {
        (0..image.channels)
            .map(|channel| {
                image
                    .data
                    .iter()
                    .skip(channel)
                    .step_by(image.channels)
                    .copied()
                    .collect()
            })
            .collect()
    };
    let layered: Vec<(StackColorRole, String)> = stretches
        .iter()
        .filter(|(_, stages)| stages.iter().any(needs_whole_image))
        .filter_map(|(role, _)| Some((*role, role_name(*role).ok()?)))
        .collect();
    let rgb = [
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
    ];
    let same = |a: StackColorRole, b: StackColorRole| {
        serde_json::to_value(&stretches[&a]).ok() == serde_json::to_value(&stretches[&b]).ok()
    };
    let together = calibrated
        && rgb
            .iter()
            .all(|role| layered.iter().any(|(other, _)| other == role))
        && same(rgb[0], rgb[1])
        && same(rgb[1], rgb[2]);
    let mut groups: Vec<Vec<(StackColorRole, String)>> = Vec::new();
    if together {
        groups.push(
            layered
                .iter()
                .filter(|(role, _)| rgb.contains(role))
                .cloned()
                .collect(),
        );
    }
    groups.extend(
        layered
            .iter()
            .filter(|(role, _)| !(together && rgb.contains(role)))
            .map(|entry| vec![entry.clone()]),
    );

    let mut added = Vec::new();
    for group in groups {
        let stages = &stretches[&group[0].0];
        let label = group
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let Some(images) = group
            .iter()
            .map(|(_, name)| linear(prepared, name))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let stretched = combine(&images).and_then(|image| stretch_for_display(&image, stages));
        let (stretched, stretch) = match stretched {
            Ok(stretched) => stretched,
            Err(error) => {
                report(&format!("  {label} was not stretched: {error}"));
                continue;
            }
        };
        let starless = split(&stretched);
        for ((_, name), samples) in group.iter().zip(&starless) {
            let plane = stretched_channel(name);
            if prepared.add_plane(&plane, samples.clone()) {
                added.push(plane);
            }
        }

        // The stars, with the starless image's own stretch, and then each
        // part a star removal kept apart from them, the same way: the
        // starless image with the part added back is stretched, and the
        // part is what Screen needs to make that of the starless image.
        for made in std::iter::once(Made::Stars).chain(Made::PARTS) {
            let wanted = group.iter().all(|(_, name)| {
                let taken = made_input(name, made);
                prepared.names.contains(&taken)
                    && !already_display.contains(&taken)
                    && !linear_stars.contains(&taken)
            });
            if !wanted {
                continue;
            }
            let with_part: Option<Vec<LinearImage>> = group
                .iter()
                .zip(&images)
                .map(|((_, name), image)| {
                    let mut image = image.clone();
                    let part = prepared.plane(&made_input(name, made))?;
                    for (sample, taken) in image.data.iter_mut().zip(&part.data) {
                        *sample += *taken;
                    }
                    Some(image)
                })
                .collect();
            let original = with_part
                .ok_or_else(|| format!("a {} plane is missing", made.word()))
                .and_then(|images| combine(&images))
                .and_then(|image| stretch.apply(&image));
            match original {
                Ok(original) => {
                    for (((_, name), original), base) in
                        group.iter().zip(split(&original)).zip(&starless)
                    {
                        let part = original
                            .iter()
                            .zip(base)
                            .map(|(original, base)| unscreen(*original, *base))
                            .collect();
                        let plane = made_input(name, made);
                        if prepared.replace_plane(&plane, part) {
                            added.push(plane);
                        }
                    }
                }
                Err(error) => report(&format!(
                    "  The {} of {label} were not stretched: {error}",
                    made.word()
                )),
            }
        }

        // A line with its continuum subtracted, stretched as its channel's
        // chain resolves for it.
        for (_, name) in &group {
            let line = line_channel(name);
            let Some(image) = prepared.plane(&line) else {
                continue;
            };
            match stretch_for_display(&image, stages) {
                Ok((stretched, _)) => {
                    let plane = stretched_channel(&line);
                    if prepared.add_plane(&plane, stretched.data) {
                        added.push(plane);
                    }
                }
                Err(error) => report(&format!("  {line} was not stretched: {error}")),
            }
        }
    }
    added
}

/// The two rectangles a picture's crop can follow, each as x, y, width
/// and height, with Seiza's crops. A pixel is covered when every input, as
/// stacked, has a sample there.
///
/// - The automatic crop: the largest rectangle in which every pixel is
///   covered. PSF Guard's color previews keep it with the crop
///   "Inscribed".
/// - The trimmed crop: the smallest rectangle that holds every covered
///   pixel, Seiza's "Bounds".
///
/// Each is `None` when no pixel is covered.
fn measured_crops(prepared: &RegisteredChannels) -> (Option<[usize; 4]>, Option<[usize; 4]>) {
    let inputs: Vec<(String, LinearImage)> = prepared
        .names
        .iter()
        .filter(|name| name.is_stack())
        .filter_map(|name| Some((name.clone(), prepared.plane(name)?)))
        .collect();
    let samples: Vec<seiza_compose::ChannelSamples<'_>> = inputs
        .iter()
        .map(|(name, image)| seiza_compose::ChannelSamples::new(name, image))
        .collect();
    let rectangle =
        |region: seiza_compose::ReferenceRegion| [region.x, region.y, region.width, region.height];
    let automatic = seiza_compose::crop_report(&samples, seiza_compose::ColorCrop::Inscribed)
        .ok()
        .map(|report| rectangle(report.region));
    let images: Vec<&LinearImage> = inputs.iter().map(|(_, image)| image).collect();
    let trimmed = seiza_compose::covered_region(&images, seiza_compose::ColorCrop::Bounds)
        .ok()
        .map(rectangle);
    (automatic, trimmed)
}

/// The trimmed crop the run that prepared the store at `store` recorded,
/// as x, y, width and height: the smallest rectangle that holds every
/// pixel all the stacks cover. `None` when the store was prepared before
/// the crop was measured, or no pixel is covered.
pub fn read_trimmed_crop(store: &Path) -> Option<[u32; 4]> {
    let record = read_prepared_record(store)?;
    serde_json::from_value(record.get("trimmed_crop")?.clone()).ok()
}

/// The trimmed crop of the store at `store`, measured from its stacks at
/// full size and written into the store's record, for a store prepared
/// before the crop was measured ([`read_trimmed_crop`]). A record that
/// has the crop is left as it is.
///
/// The stacks are read a band of rows at a time, so a large mosaic needs
/// little memory. `None` when the store or its record cannot be read, or
/// no pixel is covered by every stack.
pub fn measure_trimmed_crop(store: &Path) -> Option<[u32; 4]> {
    if let Some(recorded) = read_trimmed_crop(store) {
        return Some(recorded);
    }
    let mut record = read_prepared_record(store)?;
    let opened = TileStore::open(store).ok()?;
    let level = opened.level(0).ok()?;
    let shape = crate::studio::RegionReader::shape(&level);
    let stacks: Vec<usize> = opened
        .channel_names()
        .iter()
        .enumerate()
        .filter(|(_, name)| name.is_stack())
        .map(|(at, _)| at)
        .collect();
    if stacks.is_empty() {
        return None;
    }
    // Left, top, right and bottom of the covered pixels found so far.
    let mut found: Option<[usize; 4]> = None;
    const ROWS: usize = 512;
    for top in (0..shape.height).step_by(ROWS) {
        let rows = ROWS.min(shape.height - top);
        let band = crate::image_steps::Region {
            x: 0,
            y: top,
            width: shape.width,
            height: rows,
        };
        let images = stacks
            .iter()
            .map(|stack| {
                let samples = level.read_planes(band, &[*stack]).ok()?;
                LinearImage::new(shape.width, rows, 1, samples).ok()
            })
            .collect::<Option<Vec<LinearImage>>>()?;
        let images: Vec<&LinearImage> = images.iter().collect();
        // No covered pixel in these rows is not a failure.
        let Ok(region) = seiza_compose::covered_region(&images, seiza_compose::ColorCrop::Bounds)
        else {
            continue;
        };
        let here = [
            region.x,
            top + region.y,
            region.x + region.width,
            top + region.y + region.height,
        ];
        found = Some(match found {
            Some(so_far) => [
                so_far[0].min(here[0]),
                so_far[1].min(here[1]),
                so_far[2].max(here[2]),
                so_far[3].max(here[3]),
            ],
            None => here,
        });
    }
    let [left, top, right, bottom] = found?;
    let trimmed = [left, top, right - left, bottom - top].map(|value| value as u32);
    record["trimmed_crop"] = serde_json::json!(trimmed);
    write_atomically(
        &prepared_record_path(store),
        serde_json::to_string(&record).ok()?,
    )
    .ok()?;
    Some(trimmed)
}

/// Writes a file through a temporary file beside it, renamed over it, so a
/// crash or a kill never leaves half a file. Each write has a temporary
/// file of its own, so two writes of one file at once do not mix, and the
/// contents are on disk before the rename. A failed write removes its
/// temporary file and leaves `path` as it was.
pub fn write_atomically(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    use std::io::Write;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.writing", uuid::Uuid::new_v4().simple()));
    let temporary = PathBuf::from(temporary);
    let written = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(contents.as_ref())?;
        file.sync_all()
    })()
    .with_context(|| format!("writing {}", temporary.display()))
    .and_then(|()| {
        std::fs::rename(&temporary, path).with_context(|| format!("writing {}", path.display()))
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    if written.is_ok() {
        remove_abandoned_writes(path);
    }
    written
}

/// Removes the temporary files of writes to `path` that a crash or a kill
/// left behind: `<path>.<id>.writing` files more than an hour old. A newer
/// one may belong to a write another process has under way.
fn remove_abandoned_writes(path: &Path) {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let file = file.to_string_lossy();
        let Some(id) = file
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(".writing"))
        else {
            continue;
        };
        let abandoned = id.len() == 32
            && id.chars().all(|character| character.is_ascii_hexdigit())
            && entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(3600));
        if abandoned {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use seiza_fits::{HeaderValue, WriteHeaderCard};

    #[test]
    fn a_record_written_again_with_the_same_time_and_size_is_read_again() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("picture.pgtiles");
        let record = prepared_record_path(&store);
        let written = std::time::SystemTime::now();
        let write = |key: &str, channel: &str| {
            std::fs::write(
                &record,
                serde_json::json!({ "store_key": key, "channel_keys": { "ha": channel } })
                    .to_string(),
            )
            .unwrap();
            // A file system that keeps whole seconds gives both writes
            // one time.
            std::fs::File::options()
                .write(true)
                .open(&record)
                .unwrap()
                .set_modified(written)
                .unwrap();
        };
        write("channels:1", "h1");
        let first = recorded_channel_keys(&store, "channels:1").unwrap();
        assert_eq!(first["ha"], "h1");
        write("channels:2", "h2");
        let second = recorded_channel_keys(&store, "channels:2").unwrap();
        assert_eq!(second["ha"], "h2");
    }

    #[test]
    fn a_channel_s_stacks_of_different_exposure_lengths_are_noted_by_length() {
        let stack = |role: &str, length: Option<&str>| {
            serde_json::json!({
                "role": role,
                "exposure_group": length.map(|label| serde_json::json!({
                    "key": label, "label": label,
                })),
            })
        };
        // H-alpha and OIII each have a stack of 300 s and one of 60 s
        // frames, in a different order; SII has one stack.
        let listed = [
            stack("ha", Some("300 s")),
            stack("oiii", Some("60 s")),
            stack("sii", Some("300 s")),
            stack("ha", Some("60 s")),
            stack("oiii", Some("300 s")),
        ];
        let notes = stack_notes_of(&listed, None);
        let noted: Vec<(&str, &str)> = notes
            .iter()
            .map(|(input, note)| (input.as_str(), note.as_str()))
            .collect();
        assert_eq!(
            noted,
            [
                ("ha", "300 s"),
                ("ha.2", "60 s"),
                ("oiii", "60 s"),
                ("oiii.2", "300 s"),
            ]
        );

        // Two stacks of one length, or a stack with no length recorded,
        // leave the channel's stacks to their numbers.
        let same = [stack("ha", Some("300 s")), stack("ha", Some("300 s"))];
        assert!(stack_notes_of(&same, None).is_empty());
        let unknown = [stack("ha", Some("300 s")), stack("ha", None)];
        assert!(stack_notes_of(&unknown, None).is_empty());

        // The stars of a stack, in a file of their own, are no further
        // stack of their channel.
        let mut stars = stack("ha", None);
        stars["stars"] = true.into();
        let with_stars = [stack("ha", Some("300 s")), stars, stack("ha", Some("60 s"))];
        assert_eq!(
            stack_notes_of(&with_stars, None).keys().collect::<Vec<_>>(),
            ["ha", "ha.2"]
        );

        // The comet set's stacks are named for the comet. Red has one
        // other stack, which keeps its plain name.
        let comet = [
            stack("red", Some("30 s")),
            stack("red", Some("30 s · on the comet")),
        ];
        assert!(stack_notes_of(&comet, Some(2)).is_empty());
        // H-alpha's two other stacks are noted, and its comet stack is not.
        let comet = [
            stack("ha", Some("300 s")),
            stack("ha", Some("60 s")),
            stack("ha", Some("300 s · on the comet")),
        ];
        let notes = stack_notes_of(&comet, Some(3));
        assert_eq!(
            notes.keys().map(String::as_str).collect::<Vec<_>>(),
            ["ha", "ha.2"]
        );

        // A folder with no list gives no answer, and one with a list does.
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(stack_notes(folder.path(), None), None);
        std::fs::write(
            folder.path().join(SOURCES_FILE),
            serde_json::Value::from(listed.to_vec()).to_string(),
        )
        .unwrap();
        assert_eq!(
            stack_notes(folder.path(), None).map(|notes| notes.len()),
            Some(4)
        );
    }

    #[test]
    fn a_further_stack_s_facts_are_listed_under_its_own_input() {
        let folder = tempfile::tempdir().unwrap();
        let record = |role: &str, job: &str, frames: u64| {
            serde_json::json!({
                "role": role, "job_id": job.repeat(64), "group_index": 0,
                "artifact_revision": "r", "accepted_frames": frames,
            })
        };
        // The stars of H-alpha, in a file of their own, are no stack.
        let mut stars = record("ha", "c", 0);
        stars["stars"] = true.into();
        let listed = serde_json::Value::from(vec![
            record("ha", "a", 40),
            record("oiii", "b", 30),
            stars,
            record("ha", "d", 200),
        ]);
        std::fs::write(folder.path().join(SOURCES_FILE), listed.to_string()).unwrap();
        let facts: Vec<(String, Option<u64>)> = stack_facts(folder.path())
            .into_iter()
            .map(|facts| (facts.channel, facts.frames))
            .collect();
        assert_eq!(
            facts,
            [
                ("ha".to_string(), Some(40)),
                ("oiii".to_string(), Some(30)),
                ("ha.2".to_string(), Some(200)),
            ]
        );
    }

    #[test]
    fn a_stack_s_facts_give_the_maps_kept_beside_it() {
        let folder = tempfile::tempdir().unwrap();
        let sources = folder.path().join("sources");
        let elsewhere = folder.path().join("elsewhere");
        std::fs::create_dir_all(&sources).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let (downloaded, placed, bare) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
        let color = elsewhere.join("color.fits");
        let split = serde_json::to_value(OscOrigin {
            file: color.clone(),
            filter: None,
            split: crate::osc::OscSplit::of(crate::osc::OscMode::Rgb),
        })
        .unwrap();
        let listed = serde_json::json!([
            { "role": "red", "job_id": downloaded, "group_index": 2, "artifact_revision": "r" },
            { "role": "ha", "job_id": placed, "group_index": 0, "artifact_revision": "r" },
            { "role": "green", "job_id": "split", "group_index": 0, "artifact_revision": "r",
              "osc": split },
            { "role": "blue", "job_id": bare, "group_index": 0, "artifact_revision": "r" },
        ]);
        std::fs::write(sources.join(SOURCES_FILE), listed.to_string()).unwrap();
        std::fs::write(
            sources.join(PATHS_FILE),
            serde_json::json!({ &placed: elsewhere.join("M42_Ha.fits") }).to_string(),
        )
        .unwrap();
        // A downloaded stack's maps are in the folder, a stack read in
        // place has them beside it, and a split channel's are its
        // one-shot-color stack's.
        let kept = [
            sources.join(format!("{downloaded}-2-maps.json")),
            elsewhere.join("M42_Ha-maps.json"),
            elsewhere.join("color-maps.json"),
        ];
        for maps in &kept {
            std::fs::write(maps, b"{}").unwrap();
        }
        let facts = stack_facts(&sources);
        let found: Vec<Option<PathBuf>> = facts.iter().map(|facts| facts.maps.clone()).collect();
        assert_eq!(
            found,
            [
                Some(kept[0].clone()),
                Some(kept[1].clone()),
                Some(kept[2].clone()),
                None
            ]
        );
    }

    #[test]
    fn a_sources_folder_lists_its_stacks_with_where_each_file_is() {
        let folder = tempfile::tempdir().unwrap();
        let job = "a".repeat(64);
        let placed = "b".repeat(64);
        let listed = serde_json::json!([
            { "role": "red", "job_id": job, "group_index": 2, "artifact_revision": "r7" },
            { "role": "ha", "job_id": placed, "group_index": 0, "artifact_revision": "f1" },
        ]);
        std::fs::write(folder.path().join(SOURCES_FILE), listed.to_string()).unwrap();
        // The second stack is read where a person keeps it.
        std::fs::write(
            folder.path().join(PATHS_FILE),
            serde_json::json!({ &placed: "/stacks/M42_Ha.fits" }).to_string(),
        )
        .unwrap();
        let stacks = stacks_of_sources(folder.path()).unwrap();
        assert_eq!(stacks.len(), 2);
        assert_eq!(stacks[0].role, StackColorRole::Red);
        assert_eq!(stacks[0].path, folder.path().join(format!("{job}-2.fits")));
        assert_eq!(stacks[0].source, format!("mono:{job}:2"));
        assert_eq!(stacks[0].revision, "r7");
        assert_eq!(stacks[0].key, format!("{job}:2:r7"));
        assert_eq!(
            stacks[0].clipping.as_deref(),
            Some(
                folder
                    .path()
                    .join(format!("{job}-2-clipped.fits"))
                    .as_path()
            )
        );
        assert_eq!(stacks[1].path, PathBuf::from("/stacks/M42_Ha.fits"));
        // The same list, as an input's Stack row shows it.
        let facts = stack_facts(folder.path());
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0].channel, "red");
        assert_eq!((facts[0].frames, facts[0].file.clone()), (None, None));
        assert_eq!(facts[1].channel, "ha");
        assert_eq!(
            facts[1].file.as_deref(),
            Some(Path::new("/stacks/M42_Ha.fits"))
        );
        assert!(stack_facts(&folder.path().join("none")).is_empty());
        // A file downloaded before the group was part of its name.
        std::fs::write(folder.path().join(format!("{job}.fits")), b"").unwrap();
        let older = stacks_of_sources(folder.path()).unwrap();
        assert_eq!(older[0].path, folder.path().join(format!("{job}.fits")));
        // A folder with no list, and a list with a stack that names no job.
        assert!(stacks_of_sources(&folder.path().join("none")).is_err());
        std::fs::write(
            folder.path().join(SOURCES_FILE),
            serde_json::json!([{ "role": "red" }]).to_string(),
        )
        .unwrap();
        assert!(stacks_of_sources(folder.path()).is_err());
    }

    /// A 192 x 128 Ha stack: a sky with a gradient, noise and a few stars,
    /// as PixInsight writes one, its samples within 0 to 1.
    fn write_ha(folder: &Path) -> PathBuf {
        let (width, height) = (192, 128);
        let mut state = 7_u32;
        let mut noise = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        // Stars spread over the frame, enough for registration to find.
        let stars: Vec<(f32, f32)> = (0..24)
            .map(|at| {
                let at = at as f32;
                (12.0 + (at * 37.0) % 168.0, 10.0 + (at * 23.0) % 108.0)
            })
            .collect();
        let pixels: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f32, (at / width) as f32);
                let star: f32 = stars
                    .iter()
                    .map(|(cx, cy)| {
                        let distance = (x - cx).powi(2) + (y - cy).powi(2);
                        0.6 * (-distance / 4.0).exp()
                    })
                    .sum();
                0.05 + 0.02 * x / width as f32 + 0.002 * noise() + star
            })
            .collect();
        let path = folder.join("M42_Ha.xisf");
        seiza_xisf::write_f32_image(
            &path,
            width,
            height,
            seiza_fits::F32ImageData::Mono(&pixels),
            &[
                WriteHeaderCard::new("IMAGETYP", HeaderValue::String("LIGHT".into())),
                WriteHeaderCard::new("OBJECT", HeaderValue::String("M 42".into())),
                WriteHeaderCard::new("FILTER", HeaderValue::String("Ha".into())),
            ],
        )
        .expect("the stack is written");
        path
    }

    /// Without tools, a picture from one stack file is prepared: its
    /// channel and name come from the file, the store and its record are
    /// written, and the record says the colors were not asked for.
    #[test]
    fn a_stack_file_is_prepared_without_tools() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let role = channel_of_file(&file).unwrap();
        assert_eq!(role, StackColorRole::Ha);
        let stack = StackFile::new(role, &file).unwrap();
        let header = seiza_image_io::read_header(&stack.path).unwrap();
        assert_eq!(picture_title(&header.cards, &stack.path), "M 42");
        let document = picture_document("M 42", &[role], None, None).unwrap();
        let output = folder.path().join("picture.pgtiles");
        let lines = std::sync::Mutex::new(Vec::new());
        prepare_store(Prepare {
            stacks: &[stack.stack()],
            document: &document,
            tools: None::<&NoTools>,
            folder: &output.with_extension("sources"),
            output: &output,
            calibrate: &|_| Calibration::NotAsked,
            sky: None,
            report: &|line| lines.lock().unwrap().push(line.to_string()),
            progress: &|_, _, _| {},
            stopped: &|| false,
        })
        .unwrap();
        assert!(output.is_file());
        let record: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(output.with_extension("prepared.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(record["calibration"]["status"], "not_asked");
        // The background extraction ran, and is in the record.
        assert!(
            record["program"]["ha"]
                .as_array()
                .is_some_and(|steps| steps.iter().any(|step| step["operation"] == op::BACKGROUND)),
            "{record}"
        );
        assert!(lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("background")),);
    }

    /// A file of the stars of the stack [`write_ha`] writes, of its size,
    /// with no sky; or with `starless`, that stack's sky without them.
    fn write_ha_part(folder: &Path, (width, height): (usize, usize), starless: bool) -> PathBuf {
        let pixels: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f32, (at / width) as f32);
                if starless {
                    return 0.05 + 0.02 * x / width as f32;
                }
                (0..24)
                    .map(|at| {
                        let at = at as f32;
                        let (cx, cy) = (12.0 + (at * 37.0) % 168.0, 10.0 + (at * 23.0) % 108.0);
                        0.6 * (-((x - cx).powi(2) + (y - cy).powi(2)) / 4.0).exp()
                    })
                    .sum::<f32>()
            })
            .collect();
        let part = if starless { "starless" } else { "stars" };
        let path = folder.join(format!("M42_Ha_{part}-{width}.xisf"));
        seiza_xisf::write_f32_image(
            &path,
            width,
            height,
            seiza_fits::F32ImageData::Mono(&pixels),
            &[WriteHeaderCard::new(
                "FILTER",
                HeaderValue::String("Ha".into()),
            )],
        )
        .expect("the stars are written");
        path
    }

    #[test]
    fn a_file_named_for_its_stars_is_known_by_its_name() {
        assert!(is_stars_file_name(Path::new("/stacks/M42_Ha_stars.fits")));
        assert!(is_stars_file_name(Path::new("M42 Ha STARS.xisf")));
        assert!(!is_stars_file_name(Path::new("M42_Ha_starless.fits")));
        assert!(!is_stars_file_name(Path::new("M42_Ha.fits")));
        assert!(is_starless_file_name(Path::new("M42_Ha_starless.fits")));
        assert!(!is_starless_file_name(Path::new("M42_Ha_stars.fits")));
        // The filter still comes from the name.
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("M42_Ha_stars.xisf");
        seiza_xisf::write_f32_image(&path, 4, 3, seiza_fits::F32ImageData::Mono(&[0.0; 12]), &[])
            .unwrap();
        assert_eq!(channel_of_file(&path).unwrap(), StackColorRole::Ha);
    }

    /// Stars given in a file of their own are their stack's stars: the
    /// store has them as the channel's stars, the sources folder keeps
    /// them apart from the stacks, and the store's key changes with them.
    #[test]
    fn a_stars_file_gives_its_stack_its_stars() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let stack = StackFile::new(
            StackColorRole::Ha,
            &write_ha_part(folder.path(), (192, 128), true),
        )
        .unwrap();
        let stars = StackFile {
            stars: true,
            ..StackFile::new(
                StackColorRole::Ha,
                &write_ha_part(folder.path(), (192, 128), false),
            )
            .unwrap()
        };
        let document = picture_document("M 42", &[StackColorRole::Ha], None, None).unwrap();
        let prepare = |stacks: &[PrepareStack], output: &Path| {
            prepare_store(Prepare {
                stacks,
                document: &document,
                tools: None::<&NoTools>,
                folder: &output.with_extension("sources"),
                output,
                calibrate: &|_| Calibration::NotAsked,
                sky: None,
                report: &|_| {},
                progress: &|_, _, _| {},
                stopped: &|| false,
            })
        };
        let with = folder.path().join("with.pgtiles");
        let stacks = [stack.stack(), stars.stack()];
        prepare(&stacks, &with).unwrap();
        let store = TileStore::open(&with).unwrap();
        let at = store
            .channel_names()
            .iter()
            .position(|name| name == "ha@stars")
            .unwrap_or_else(|| panic!("no stars in {:?}", store.channel_names()));
        let level = store.level(0).unwrap();
        let whole = crate::image_steps::Region {
            x: 0,
            y: 0,
            width: 192,
            height: 128,
        };
        let samples = level.read_planes(whole, &[at]).unwrap();
        // The first star, at 12, 10, and the sky between the stars, which
        // most pixels are.
        assert!(samples[10 * 192 + 12] > 0.5, "{}", samples[10 * 192 + 12]);
        let mut sorted = samples.clone();
        sorted.sort_by(f32::total_cmp);
        assert!(
            sorted[sorted.len() / 2].abs() < 0.01,
            "{}",
            sorted[sorted.len() / 2]
        );
        let record = read_prepared_record(&with).unwrap();
        assert!(record["channel_keys"]["ha@stars"].is_string(), "{record}");

        // The key is the planned one, and the stars change it.
        let planned = planned_key(&stacks, &document, false).unwrap();
        let (before, _) = planned.rsplit_once("|stretches:").unwrap();
        assert!(store
            .key()
            .strip_prefix("channels:")
            .unwrap()
            .starts_with(before));
        assert_ne!(
            planned_key(&[stack.stack()], &document, false).unwrap(),
            planned
        );

        // The sources folder lists the stars as stars.
        let sources = folder.path().join("listed");
        write_file_sources(&sources, &[stack.clone(), stars.clone()], (192, 128)).unwrap();
        let listed = stacks_of_sources(&sources).unwrap();
        assert_eq!(
            listed.iter().map(|stack| stack.stars).collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(
            picture_marks(&sources),
            FileMarks {
                stars: vec![stars.path.clone()],
                comets: Vec::new(),
            }
        );
        assert_eq!(
            picture_files(&sources),
            Some(vec![stack.path.clone(), stars.path.clone()])
        );

        // Stars of another size than their stack's are refused, as are
        // stars with no stack of their channel.
        let small = StackFile {
            stars: true,
            ..StackFile::new(
                StackColorRole::Ha,
                &write_ha_part(folder.path(), (96, 64), false),
            )
            .unwrap()
        };
        let error = prepare(
            &[stack.stack(), small.stack()],
            &folder.path().join("small.pgtiles"),
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("must be the size"),
            "{error:#}"
        );
        let oiii = StackFile::new(StackColorRole::Oiii, &file).unwrap();
        let error = prepare(
            &[oiii.stack(), stars.stack()],
            &folder.path().join("alone.pgtiles"),
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("no H-alpha stack"),
            "{error:#}"
        );
    }

    /// A starless stack has no stars to register by: with its stars in a
    /// file of their own, it is registered with them added back.
    #[test]
    fn a_starless_stack_is_registered_with_its_stars() {
        let folder = tempfile::tempdir().unwrap();
        let starless = StackFile::new(
            StackColorRole::Ha,
            &write_ha_part(folder.path(), (192, 128), true),
        )
        .unwrap();
        let stars = StackFile {
            stars: true,
            ..StackFile::new(
                StackColorRole::Ha,
                &write_ha_part(folder.path(), (192, 128), false),
            )
            .unwrap()
        };
        let oiii = StackFile::new(StackColorRole::Oiii, &write_ha(folder.path())).unwrap();
        let document = picture_document(
            "M 42",
            &[StackColorRole::Ha, StackColorRole::Oiii],
            None,
            None,
        )
        .unwrap();
        let prepare = |stacks: &[PrepareStack]| {
            let output = folder.path().join("picture.pgtiles");
            prepare_store(Prepare {
                stacks,
                document: &document,
                tools: None::<&NoTools>,
                folder: &output.with_extension("sources"),
                output: &output,
                calibrate: &|_| Calibration::NotAsked,
                sky: None,
                report: &|_| {},
                progress: &|_, _, _| {},
                stopped: &|| false,
            })
        };
        assert!(prepare(&[starless.stack(), oiii.stack()]).is_err());
        prepare(&[starless.stack(), oiii.stack(), stars.stack()]).unwrap();
    }

    /// The planned key is the store's key without what color calibration
    /// did, so a cache can name a store before it prepares it.
    #[test]
    fn the_planned_key_is_the_stores_key_without_calibration() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let stack = StackFile::new(StackColorRole::Ha, &file).unwrap();
        let document = picture_document("M 42", &[StackColorRole::Ha], None, None).unwrap();
        let output = folder.path().join("picture.pgtiles");
        prepare_store(Prepare {
            stacks: &[stack.stack()],
            document: &document,
            tools: None::<&NoTools>,
            folder: &output.with_extension("sources"),
            output: &output,
            calibrate: &|_| Calibration::NotAsked,
            sky: None,
            report: &|_| {},
            progress: &|_, _, _| {},
            stopped: &|| false,
        })
        .unwrap();
        let store = TileStore::open(&output).unwrap();
        let planned = planned_key(&[stack.stack()], &document, false).unwrap();
        let (before, stretches) = planned.rsplit_once("|stretches:").unwrap();
        let key = store.key().strip_prefix("channels:").unwrap();
        assert!(key.starts_with(&format!("{before}|calibration:")), "{key}");
        assert!(key.ends_with(&format!("|stretches:{stretches}")), "{key}");
        // A step's settings change the planned key; the name does not.
        let mut renamed = document.clone();
        renamed.name = "Another name".into();
        assert_eq!(
            planned_key(&[stack.stack()], &renamed, false).unwrap(),
            planned
        );
        let mut changed = document.clone();
        let step = changed
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::BACKGROUND)
            .unwrap()
            .id;
        changed.set_step_enabled(step, false);
        assert_ne!(
            planned_key(&[stack.stack()], &changed, false).unwrap(),
            planned
        );
        // A rebuilt stack changes it too.
        let mut rebuilt = stack.stack();
        rebuilt.key.push_str(":rebuilt");
        assert_ne!(planned_key(&[rebuilt], &document, false).unwrap(), planned);
        // So does a set made on a comet, which is placed another way.
        let mut comet = document.clone();
        comet.comet_set = Some(2);
        assert_ne!(
            planned_key(&[stack.stack()], &comet, false).unwrap(),
            planned
        );
        // Calibration through filters is another store; calibration as by
        // default adds nothing.
        let calibration = |document: &Document| {
            document
                .stage(StageKind::Linear)
                .steps
                .iter()
                .find(|step| step.kind.name() == op::COLOR_CALIBRATION)
                .map(|step| step.id)
        };
        let mut filtered = picture_document(
            "M 42",
            &[
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue,
            ],
            None,
            None,
        )
        .unwrap();
        let red = StackFile::new(StackColorRole::Red, &file).unwrap();
        let step = calibration(&filtered).expect("an RGB picture calibrates its colors");
        let default = planned_key(&[red.stack()], &filtered, false).unwrap();
        assert!(!default.contains("calibration-asked"), "{default}");
        let mut chroma_settings =
            crate::studio::filled_settings(op::COLOR_CALIBRATION, &serde_json::Value::Null);
        chroma_settings["filters"] = "chroma".into();
        filtered.set_step_settings(step, chroma_settings);
        let chroma = planned_key(&[red.stack()], &filtered, false).unwrap();
        assert!(chroma.contains("|calibration-asked:"), "{chroma}");
        filtered.set_step_enabled(step, false);
        let off = planned_key(&[red.stack()], &filtered, false).unwrap();
        assert_ne!(off, chroma);
        assert_ne!(off, default);
    }

    /// Only a picture with continuum subtraction reads the clipping maps,
    /// so only it needs them downloaded.
    #[test]
    fn only_continuum_subtraction_needs_the_clipping_maps() {
        let with = crate::studio::document_from_color_setup(
            "Lines",
            &serde_json::json!({ "emission": {} }),
            &["ha", "oiii"],
        )
        .unwrap();
        assert!(subtracts_continuum(&with));
        let without =
            crate::studio::document_from_color_setup("RGB", &serde_json::json!({}), &["red"])
                .unwrap();
        assert!(!subtracts_continuum(&without));
    }

    /// A clipping map whose file is cut short counts as no map when the
    /// key is planned, as it does when the store is prepared: both ask
    /// [`clipping_map_usable`].
    #[test]
    fn a_clipping_map_cut_short_is_not_in_the_planned_key() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let document = crate::studio::document_from_color_setup(
            "Lines",
            &serde_json::json!({ "emission": {} }),
            &["ha", "red"],
        )
        .unwrap();
        let map = folder.path().join("ha-clipped.fits");
        let planned = |clipping: Option<&Path>| {
            let mut ha = StackFile::new(StackColorRole::Ha, &file).unwrap().stack();
            ha.clipping = clipping.map(Path::to_path_buf);
            let red = StackFile::new(StackColorRole::Red, &file).unwrap().stack();
            planned_key(&[ha, red], &document, false).unwrap()
        };
        let without = planned(None);
        assert_eq!(clipping_map_usable(&map), Ok(false));
        assert_eq!(planned(Some(&map)), without);

        seiza_fits::write_f32_image(
            &map,
            64,
            64,
            seiza_fits::F32ImageData::Mono(&vec![0.25; 64 * 64]),
            &[],
        )
        .unwrap();
        assert_eq!(clipping_map_usable(&map), Ok(true));
        assert!(read_clipping_map(&map).unwrap().is_some());
        let with = planned(Some(&map));
        assert_ne!(with, without);

        // The file ends in the middle of its samples.
        let whole = std::fs::read(&map).unwrap();
        std::fs::write(&map, &whole[..whole.len() / 2]).unwrap();
        let refused = clipping_map_usable(&map).unwrap_err();
        assert!(refused.contains("cut short"), "{refused}");
        assert_eq!(planned(Some(&map)), without);
    }

    /// A stack without a clipping map saturates where its file says: its
    /// saturation header, else the top of its declared range. The level
    /// joins the continuum subtraction's settings, and the planned key,
    /// unless a person set one or the stack has a map. A float file that
    /// declares neither gives none.
    #[test]
    fn a_stack_saturates_where_its_file_says() {
        use seiza_fits::{HeaderValue, ImagePart, ImageSamples, WriteHeaderCard};
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        let samples = vec![0.25_f32; 8 * 8];
        let float_fits = |name: &str, cards: &[WriteHeaderCard]| {
            seiza_fits::write_f32_image(
                path(name),
                8,
                8,
                seiza_fits::F32ImageData::Mono(&samples),
                cards,
            )
            .unwrap();
            path(name)
        };
        let plain = float_fits("plain.fits", &[]);
        let declared = float_fits(
            "declared.fits",
            &[WriteHeaderCard::new(
                "SATURATE",
                HeaderValue::Float(50_000.0),
            )],
        );
        let sixteen = path("sixteen.fits");
        seiza_fits::write_images(
            &sixteen,
            &[ImagePart {
                name: None,
                width: 8,
                height: 8,
                samples: ImageSamples::U16 {
                    samples: &[1000; 64],
                    planes: 1,
                },
                headers: &[],
            }],
        )
        .unwrap();
        // A WBPP master: float samples declared to run from 0 to 1.
        let master = path("master.xisf");
        seiza_xisf::write_f32_image_with_options(
            &master,
            8,
            8,
            seiza_fits::F32ImageData::Mono(&samples),
            &[],
            &seiza_xisf::WriteOptions {
                bounds: Some((0.0, 1.0)),
                ..seiza_xisf::WriteOptions::default()
            },
        )
        .unwrap();
        // Seiza's writer declares the samples' own range unless told.
        let observed = path("observed.xisf");
        seiza_xisf::write_f32_image(
            &observed,
            8,
            8,
            seiza_fits::F32ImageData::Mono(&samples),
            &[],
        )
        .unwrap();

        assert_eq!(stack_saturation_level(&plain), None);
        assert_eq!(stack_saturation_level(&observed), None);
        assert_eq!(
            stack_saturation_level(&declared),
            Some((50_000.0, "the file's saturation header"))
        );
        assert_eq!(
            stack_saturation_level(&sixteen),
            Some((65535.0, "the file's full scale"))
        );
        assert_eq!(
            stack_saturation_level(&master),
            Some((65535.0, "the file's full scale"))
        );

        // Ha's level comes from its file; OIII's a person set; red has a
        // clipping map; green's file says nothing.
        let stack = |role: StackColorRole, file: &Path| StackFile::new(role, file).unwrap().stack();
        let map = path("red-clipped.fits");
        seiza_fits::write_f32_image(&map, 8, 8, seiza_fits::F32ImageData::Mono(&[0.0; 64]), &[])
            .unwrap();
        let ha = stack(StackColorRole::Ha, &master);
        let oiii = stack(StackColorRole::Oiii, &sixteen);
        let red = PrepareStack {
            clipping: Some(map),
            ..stack(StackColorRole::Red, &sixteen)
        };
        let green = stack(StackColorRole::Green, &plain);
        let mut config = EmissionProcessing::default();
        config.saturation.insert(StackColorRole::Oiii, 30_000.0);
        let (filled, added) = with_declared_saturation(&config, &[&ha, &oiii, &red, &green]);
        assert_eq!(
            added,
            [(StackColorRole::Ha, 65535.0, "the file's full scale")]
        );
        assert_eq!(
            filled.saturation,
            BTreeMap::from([
                (StackColorRole::Ha, 65535.0),
                (StackColorRole::Oiii, 30_000.0)
            ])
        );

        // The level is part of the store's key.
        let document = crate::studio::document_from_color_setup(
            "Lines",
            &serde_json::json!({ "emission": {} }),
            &["ha", "red"],
        )
        .unwrap();
        let key = |ha: &Path| {
            planned_key(
                &[
                    stack(StackColorRole::Ha, ha),
                    stack(StackColorRole::Red, &plain),
                ],
                &document,
                false,
            )
            .unwrap()
        };
        assert_ne!(key(&declared), key(&plain));
    }

    /// A 512 x 384 stack of `filter`: a field of 60 stars, scaled by
    /// `stars` and each by its color, from 1 - `tint` / 2 to 1 + `tint` / 2,
    /// over a sky, with `nebula` of glow in a disc, clipped at `clip` when
    /// given, and the SATURATE header `saturate` when given.
    fn write_line_field(
        folder: &Path,
        file: &str,
        filter: &str,
        (stars, tint): (f32, f32),
        nebula: f32,
        (clip, saturate): (Option<f32>, Option<f64>),
    ) -> PathBuf {
        let pixels = line_field((stars, tint), nebula, clip);
        write_field(folder, file, filter, &pixels, saturate)
    }

    /// The samples of the 512 x 384 stack [`write_line_field`] writes.
    fn line_field((stars, tint): (f32, f32), nebula: f32, clip: Option<f32>) -> Vec<f32> {
        let (width, height) = (512, 384);
        let mut state = 11_u32;
        let mut noise = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        // The same field in every stack: its own sequence of positions.
        let mut place = 5_u32;
        let mut uniform = move || {
            place = place.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (place >> 8) as f32 / (1 << 24) as f32
        };
        let field: Vec<(f32, f32, f32)> = (0..60)
            .map(|_| {
                let (x, y, peak) = (
                    24.0 + 464.0 * uniform(),
                    24.0 + 336.0 * uniform(),
                    0.05 + 0.4 * uniform(),
                );
                (x, y, peak * (1.0 + tint * (uniform() - 0.5)))
            })
            .collect();
        let pixels: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f32, (at / width) as f32);
                let star: f32 = field
                    .iter()
                    .map(|(cx, cy, peak)| {
                        peak * (-((x - cx).powi(2) + (y - cy).powi(2)) / 4.5).exp()
                    })
                    .sum();
                let glow = nebula * (-((x - 256.0).powi(2) + (y - 192.0).powi(2)) / 7200.0).exp();
                let value = 0.02 + 0.0005 * noise() + stars * star + glow;
                clip.map_or(value, |clip| value.min(clip))
            })
            .collect();
        pixels
    }

    /// Writes 512 x 384 samples as a stack of `filter`, with the SATURATE
    /// header `saturate` when given.
    fn write_field(
        folder: &Path,
        file: &str,
        filter: &str,
        pixels: &[f32],
        saturate: Option<f64>,
    ) -> PathBuf {
        let (width, height) = (512, 384);
        let path = folder.join(file);
        seiza_xisf::write_f32_image(
            &path,
            width,
            height,
            seiza_fits::F32ImageData::Mono(pixels),
            &std::iter::once(WriteHeaderCard::new(
                "FILTER",
                HeaderValue::String(filter.into()),
            ))
            .chain(
                saturate.map(|level| WriteHeaderCard::new("SATURATE", HeaderValue::Float(level))),
            )
            .collect::<Vec<_>>(),
        )
        .expect("the stack is written");
        path
    }

    /// A stack with zeros at its edges, as another program leaves where no
    /// frame reached, is prepared with those pixels without a sample: the
    /// automatic crop removes them, the run says how much it found, and
    /// the record keeps the share. A person can have the stack read as it
    /// is, which the store's keys follow.
    #[test]
    fn a_stack_s_empty_edges_are_left_out_unless_a_person_keeps_them() {
        let folder = tempfile::tempdir().unwrap();
        let (width, height) = (512, 384);
        let mut hydrogen = line_field((0.25, 0.0), 0.2, None);
        // A corner cut along a diagonal and a strip down the right side.
        let empty = |x: usize, y: usize| x + y < 60 || x >= 480;
        let mut cut = 0;
        for y in 0..height {
            for x in 0..width {
                if empty(x, y) {
                    hydrogen[y * width + x] = 0.0;
                    cut += 1;
                }
            }
        }
        let ha = write_field(folder.path(), "Field_Ha.xisf", "Ha", &hydrogen, None);
        let oiii = write_line_field(
            folder.path(),
            "Field_OIII.xisf",
            "OIII",
            (0.25, 0.0),
            0.02,
            (None, None),
        );
        let stacks: Vec<PrepareStack> = [&ha, &oiii]
            .iter()
            .map(|path| {
                StackFile::new(channel_of_file(path).unwrap(), path)
                    .unwrap()
                    .stack()
            })
            .collect();
        // A new picture, whose inputs start with a stretch the store bakes.
        let mut document =
            new_document("Field", &[StackColorRole::Ha, StackColorRole::Oiii]).unwrap();
        let prepare = |document: &Document, output: &Path| -> Vec<String> {
            let lines = Mutex::new(Vec::new());
            prepare_store(Prepare {
                stacks: &stacks,
                document,
                tools: None::<&NoTools>,
                folder: &output.with_extension("sources"),
                output,
                calibrate: &|_| Calibration::NotAsked,
                sky: None,
                report: &|line| lines.lock().unwrap().push(line.to_string()),
                progress: &|_, _, _| {},
                stopped: &|| false,
            })
            .unwrap();
            lines.into_inner().unwrap()
        };
        let plane = |store: &Path, name: &str| -> Vec<f32> {
            let store = TileStore::open(store).unwrap();
            let at = store
                .channel_names()
                .iter()
                .position(|other| other == name)
                .unwrap();
            let whole = crate::image_steps::Region {
                x: 0,
                y: 0,
                width,
                height,
            };
            store.level(0).unwrap().read_planes(whole, &[at]).unwrap()
        };
        let crop = |store: &Path| -> [usize; 4] {
            serde_json::from_value(read_prepared_record(store).unwrap()["crop"].clone()).unwrap()
        };

        let left_out = folder.path().join("left-out.pgtiles");
        let lines = prepare(&document, &left_out);
        let said = lines
            .iter()
            .find(|line| line.contains("is empty edge"))
            .unwrap_or_else(|| panic!("no line about empty edges in {lines:#?}"));
        assert!(said.contains("Ha:") && said.contains("left out"), "{said}");
        let samples = plane(&left_out, "ha");
        for y in 0..height {
            for x in 0..width {
                assert_eq!(samples[y * width + x].is_nan(), empty(x, y), "at {x}, {y}");
            }
        }
        // The stretch baked into the store has no sample there either: a
        // 0 would be drawn as black sky and measured as sky.
        let stretched = plane(&left_out, "ha@stretched");
        for y in 0..height {
            for x in 0..width {
                assert_eq!(
                    stretched[y * width + x].is_nan(),
                    empty(x, y),
                    "at {x}, {y}"
                );
            }
        }
        // The automatic crop is the largest rectangle with a sample
        // everywhere, so it has neither the corner nor the strip.
        let [x, y, crop_width, crop_height] = crop(&left_out);
        assert!(x + y >= 60, "{x}, {y}");
        assert!(x + crop_width <= 480, "{x} + {crop_width}");
        assert!(crop_width * crop_height > width * height / 2);
        // The trimmed crop is the smallest rectangle that holds every
        // pixel with a sample in both stacks. It loses the strip, which
        // is whole columns, and keeps the corner, which is part of rows
        // and columns that have samples elsewhere.
        let trimmed = read_trimmed_crop(&left_out)
            .unwrap()
            .map(|value| value as usize);
        let [left, top, trimmed_width, trimmed_height] = trimmed;
        assert!(left <= 1 && top <= 1, "{trimmed:?}");
        assert!(
            left + trimmed_width <= 480 && left + trimmed_width >= 478,
            "{trimmed:?}"
        );
        assert!(top + trimmed_height >= height - 1, "{trimmed:?}");
        assert!(left <= x && top <= y, "{trimmed:?}");
        assert!(left + trimmed_width >= x + crop_width, "{trimmed:?}");
        assert!(top + trimmed_height >= y + crop_height, "{trimmed:?}");
        // A store prepared before the crop was recorded has it measured
        // from its stacks, and its record keeps what was measured.
        let record_path = prepared_record_path(&left_out);
        let mut record = read_prepared_record(&left_out).unwrap();
        record.as_object_mut().unwrap().remove("trimmed_crop");
        std::fs::write(&record_path, record.to_string()).unwrap();
        assert_eq!(read_trimmed_crop(&left_out), None);
        let measured = measure_trimmed_crop(&left_out).unwrap();
        assert_eq!(measured.map(|value| value as usize), trimmed);
        assert_eq!(read_trimmed_crop(&left_out), Some(measured));
        assert_eq!(crop(&left_out), [x, y, crop_width, crop_height]);
        let found = read_empty_edges(&left_out).unwrap();
        let share = cut as f64 / (width * height) as f64;
        assert!((found["ha"] - share).abs() < 1e-9, "{found:?}");
        assert!(!found.contains_key("oiii"));

        // Kept: the stack is read as it is, and the keys say so.
        assert!(!crate::studio::keeps_empty_edges(&document, "ha"));
        assert!(document.keep_empty_edges("ha", true));
        assert!(!document.keep_empty_edges("ha", true));
        assert!(crate::studio::keeps_empty_edges(&document, "ha"));
        assert!(!crate::studio::keeps_empty_edges(&document, "oiii"));
        let kept = folder.path().join("kept.pgtiles");
        let lines = prepare(&document, &kept);
        assert!(
            !lines.iter().any(|line| line.contains("is empty edge")),
            "{lines:#?}"
        );
        let samples = plane(&kept, "ha");
        assert_eq!(samples[4 * width + 4], 0.0);
        assert_eq!(samples[200 * width + 500], 0.0);
        let [x, _, crop_width, _] = crop(&kept);
        assert!(x + crop_width > 480, "{x} + {crop_width}");
        assert_eq!(read_empty_edges(&kept), Some(BTreeMap::new()));
        assert_ne!(
            TileStore::open(&kept).unwrap().key(),
            TileStore::open(&left_out).unwrap().key()
        );
        let (before, after) = (
            read_prepared_record(&left_out).unwrap(),
            read_prepared_record(&kept).unwrap(),
        );
        assert_ne!(before["channel_keys"]["ha"], after["channel_keys"]["ha"]);

        // A store from before empty edges were left out has the zeros and
        // no record of what was found: it is worth preparing again. A
        // store with a record is not, whatever it holds.
        assert!(!zero_edges_were_read_as_sky(&kept));
        assert!(!zero_edges_were_read_as_sky(&left_out));
        let strip = |store: &Path| {
            let path = prepared_record_path(store);
            let mut record: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            record.as_object_mut().unwrap().remove("empty_edges");
            std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        };
        strip(&kept);
        strip(&left_out);
        assert!(zero_edges_were_read_as_sky(&kept));
        assert!(!zero_edges_were_read_as_sky(&left_out));

        // Left out again: the keys are those of the first store.
        assert!(document.keep_empty_edges("ha", false));
        let again = folder.path().join("again.pgtiles");
        prepare(&document, &again);
        assert_eq!(
            read_prepared_record(&again).unwrap()["channel_keys"]["ha"],
            before["channel_keys"]["ha"]
        );
    }

    /// A stack whose core is saturated takes it from the stack of shorter
    /// exposures a person chose, and the keys of the store and of the
    /// input say so. The other stack stays an input as it is.
    #[test]
    fn a_saturated_core_is_filled_from_shorter_exposures() {
        let folder = tempfile::tempdir().unwrap();
        let (width, height) = (512, 384);
        let sky = line_field((0.8, 0.0), 3.0, None);
        let long: Vec<f32> = sky.iter().map(|sample| sample.min(1.0)).collect();
        let short: Vec<f32> = sky.iter().map(|sample| sample * 0.1).collect();
        let long = write_field(folder.path(), "Field_Ha.xisf", "Ha", &long, None);
        let short = write_field(folder.path(), "Field_Ha_short.xisf", "Ha", &short, None);
        let stacks: Vec<PrepareStack> = [&long, &short]
            .iter()
            .map(|path| StackFile::new(StackColorRole::Ha, path).unwrap().stack())
            .collect();
        let mut document =
            new_document("Field", &[StackColorRole::Ha, StackColorRole::Ha]).unwrap();
        let prepare = |document: &Document, output: &Path| -> Vec<String> {
            let lines = Mutex::new(Vec::new());
            prepare_store(Prepare {
                stacks: &stacks,
                document,
                tools: None::<&NoTools>,
                folder: &output.with_extension("sources"),
                output,
                calibrate: &|_| Calibration::NotAsked,
                sky: None,
                report: &|line| lines.lock().unwrap().push(line.to_string()),
                progress: &|_, _, _| {},
                stopped: &|| false,
            })
            .unwrap();
            lines.into_inner().unwrap()
        };
        let plane = |store: &Path, name: &str| -> Vec<f32> {
            let store = TileStore::open(store).unwrap();
            let at = store
                .channel_names()
                .iter()
                .position(|other| other == name)
                .unwrap();
            let whole = crate::image_steps::Region {
                x: 0,
                y: 0,
                width,
                height,
            };
            store.level(0).unwrap().read_planes(whole, &[at]).unwrap()
        };
        let alone = folder.path().join("alone.pgtiles");
        prepare(&document, &alone);
        let core = 192 * width + 256;
        assert!((plane(&alone, "ha")[core] - 1.0).abs() < 0.001);

        assert_eq!(
            crate::studio::short_exposures_offered(&document, "ha"),
            ["ha.2"]
        );
        assert!(document.set_short_exposures("ha", Some("ha.2")));
        assert!(!document.set_short_exposures("ha", Some("ha.2")));
        assert!(!document.set_short_exposures("ha", Some("oiii")));
        let filled = folder.path().join("filled.pgtiles");
        let lines = prepare(&document, &filled);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Saturated parts, from Ha 2")),
            "{lines:#?}"
        );
        let samples = plane(&filled, "ha");
        assert!(
            (samples[core] / sky[core] - 1.0).abs() < 0.05,
            "{}",
            samples[core]
        );
        // The sky is the stack's own, and the other stack is as it was.
        assert_eq!(samples[4 * width + 4], plane(&alone, "ha")[4 * width + 4]);
        let bits = |store: &Path| -> Vec<u32> {
            plane(store, "ha.2")
                .iter()
                .map(|sample| sample.to_bits())
                .collect()
        };
        assert!(bits(&filled) == bits(&alone));
        assert!(read_short_exposures(&filled)["ha"].contains("of the stack filled"));
        assert!(read_short_exposures(&alone).is_empty());
        let keys = |store: &Path| read_prepared_record(store).unwrap()["channel_keys"].clone();
        assert_ne!(keys(&alone)["ha"], keys(&filled)["ha"]);
        assert_ne!(
            TileStore::open(&alone).unwrap().key(),
            TileStore::open(&filled).unwrap().key()
        );
        // None again: the first keys.
        assert!(document.set_short_exposures("ha", None));
        let again = folder.path().join("again.pgtiles");
        prepare(&document, &again);
        assert_eq!(keys(&alone)["ha"], keys(&again)["ha"]);
    }

    /// A picture with a Weighted sum step is prepared with the sum of its
    /// lines as an input of its own: at hydrogen's level, with a faint
    /// line as bright in it as hydrogen. The store's key and the sum's own
    /// key follow the step's weights, and hydrogen's key does not.
    #[test]
    fn a_line_sum_step_makes_the_lines_sum_an_input() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_line_field(
            folder.path(),
            "Field_Ha.xisf",
            "Ha",
            (0.25, 0.0),
            0.2,
            (None, None),
        );
        // Oxygen a tenth as bright as hydrogen.
        let oiii = write_line_field(
            folder.path(),
            "Field_OIII.xisf",
            "OIII",
            (0.25, 0.0),
            0.02,
            (None, None),
        );
        let stacks: Vec<PrepareStack> = [&ha, &oiii]
            .iter()
            .map(|path| {
                StackFile::new(channel_of_file(path).unwrap(), path)
                    .unwrap()
                    .stack()
            })
            .collect();
        let mut document = crate::studio::document_from_color_setup(
            "Field",
            &serde_json::json!({}),
            &["ha", "oiii"],
        )
        .unwrap();
        // Without the step the store has no sum.
        assert!(line_sums(&document, &[StackColorRole::Ha, StackColorRole::Oiii]).is_empty());
        assert_eq!(document.add_line_sum(1).as_deref(), Some("ha@sum"));
        let prepare = |document: &Document, output: &Path| -> Vec<String> {
            let lines = Mutex::new(Vec::new());
            prepare_store(Prepare {
                stacks: &stacks,
                document,
                tools: None::<&NoTools>,
                folder: &output.with_extension("sources"),
                output,
                calibrate: &|_| Calibration::NotAsked,
                sky: None,
                report: &|line| lines.lock().unwrap().push(line.to_string()),
                progress: &|_, _, _| {},
                stopped: &|| false,
            })
            .unwrap();
            lines.into_inner().unwrap()
        };
        let measured = folder.path().join("measured.pgtiles");
        let lines = prepare(&document, &measured);
        let said = lines
            .iter()
            .find(|line| line.contains("Synthetic luminance:"))
            .unwrap_or_else(|| panic!("no line about the sum in {lines:#?}"));
        assert!(said.contains("weights measured"), "{said}");
        assert!(
            said.contains("Ha 0.") && said.contains(", OIII 0."),
            "{said}"
        );

        let store = TileStore::open(&measured).unwrap();
        let names = store.channel_names();
        let plane = |name: &str| -> Vec<f32> {
            let at = names
                .iter()
                .position(|other| other == name)
                .unwrap_or_else(|| panic!("no {name} in {names:?}"));
            let whole = crate::image_steps::Region {
                x: 0,
                y: 0,
                width: 512,
                height: 384,
            };
            store.level(0).unwrap().read_planes(whole, &[at]).unwrap()
        };
        let (sum, hydrogen, oxygen) = (plane("ha@sum"), plane("ha"), plane("oiii"));
        // The glow's center, a place with no star, and the sky in a corner.
        let (center, corner) = (192 * 512 + 256, 4 * 512 + 4);
        assert!(hydrogen[center] > 5.0 * oxygen[center]);
        // Each line is brought to hydrogen's level and the weights add up
        // to 1, so the center is as bright as hydrogen's, and so is the sky.
        assert!(
            (sum[center] / hydrogen[center] - 1.0).abs() < 0.1,
            "{} against {}",
            sum[center],
            hydrogen[center]
        );
        assert!(
            (sum[corner] - hydrogen[corner]).abs() < 0.005,
            "{}",
            sum[corner]
        );

        // Hydrogen alone by hand: the sum is hydrogen.
        let step = document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::LINE_SUM)
            .unwrap()
            .id;
        let mut by_hand = document.clone();
        by_hand.set_step_settings(
            step,
            serde_json::json!({ "weights": "manual", "ha": 1.0, "oiii": 0.0 }),
        );
        let manual = folder.path().join("manual.pgtiles");
        let lines = prepare(&by_hand, &manual);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("weights set by hand")),
            "{lines:#?}"
        );
        let alone = TileStore::open(&manual).unwrap();
        assert_ne!(alone.key(), store.key());
        let at = alone
            .channel_names()
            .iter()
            .position(|name| name == "ha@sum")
            .unwrap();
        let whole = crate::image_steps::Region {
            x: 0,
            y: 0,
            width: 512,
            height: 384,
        };
        let alone_sum = alone.level(0).unwrap().read_planes(whole, &[at]).unwrap();
        assert!((alone_sum[center] - hydrogen[center]).abs() < 1e-4);

        // The sum's key follows its weights; hydrogen's does not.
        let before = read_prepared_record(&measured).unwrap();
        let after = read_prepared_record(&manual).unwrap();
        assert!(before["channel_keys"]["ha@sum"].is_string(), "{before}");
        // The record keeps how the sum was made, for the step to show.
        assert!(read_line_sums(&measured)["ha@sum"].contains("weights measured"));
        assert!(read_line_sums(&manual)["ha@sum"].contains("weights set by hand"));
        assert_ne!(
            before["channel_keys"]["ha@sum"],
            after["channel_keys"]["ha@sum"]
        );
        assert_eq!(before["channel_keys"]["ha"], after["channel_keys"]["ha"]);
    }

    /// A picture with a Weighted sum step for its luminance is prepared
    /// with the super luminance as an input of its own: luminance, red,
    /// green and blue, each fitted to luminance, so the sum is as bright
    /// as luminance and has its sky. The record says how its noise
    /// compares with luminance's.
    #[test]
    fn a_weighted_sum_step_makes_a_super_luminance_an_input() {
        let folder = tempfile::tempdir().unwrap();
        // Each color has a third of luminance's light, stars and nebula
        // alike, over the same sky.
        let files: Vec<PathBuf> = [("L", 1.0_f32), ("R", 3.0), ("G", 3.0), ("B", 3.0)]
            .iter()
            .map(|(filter, fainter)| {
                write_line_field(
                    folder.path(),
                    &format!("Field_{filter}.xisf"),
                    filter,
                    (0.25 / fainter, 0.0),
                    0.2 / fainter,
                    (None, None),
                )
            })
            .collect();
        let stacks: Vec<PrepareStack> = files
            .iter()
            .map(|path| {
                StackFile::new(channel_of_file(path).unwrap(), path)
                    .unwrap()
                    .stack()
            })
            .collect();
        let mut document = crate::studio::document_from_color_setup(
            "Field",
            &serde_json::json!({}),
            &["luminance", "red", "green", "blue"],
        )
        .unwrap();
        assert_eq!(
            document.add_sum("luminance@sum").as_deref(),
            Some("luminance@sum")
        );
        let prepare = |document: &Document, output: &Path| -> Vec<String> {
            let lines = Mutex::new(Vec::new());
            prepare_store(Prepare {
                stacks: &stacks,
                document,
                tools: None::<&NoTools>,
                folder: &output.with_extension("sources"),
                output,
                calibrate: &|_| Calibration::NotAsked,
                sky: None,
                report: &|line| lines.lock().unwrap().push(line.to_string()),
                progress: &|_, _, _| {},
                stopped: &|| false,
            })
            .unwrap();
            lines.into_inner().unwrap()
        };
        let read = |path: &Path, name: &str| -> Vec<f32> {
            let store = TileStore::open(path).unwrap();
            let names = store.channel_names();
            let at = names
                .iter()
                .position(|other| other == name)
                .unwrap_or_else(|| panic!("no {name} in {names:?}"));
            let whole = crate::image_steps::Region {
                x: 0,
                y: 0,
                width: 512,
                height: 384,
            };
            store.level(0).unwrap().read_planes(whole, &[at]).unwrap()
        };
        let measured = folder.path().join("measured.pgtiles");
        let lines = prepare(&document, &measured);
        let said = lines
            .iter()
            .find(|line| line.contains("Super luminance:"))
            .unwrap_or_else(|| panic!("no line about the sum in {lines:#?}"));
        assert!(said.contains("weights measured"), "{said}");
        assert!(said.contains("its noise is 0."), "{said}");
        let (sum, luminance) = (
            read(&measured, "luminance@sum"),
            read(&measured, "luminance"),
        );
        // The glow's center and the sky in a corner.
        let (center, corner) = (192 * 512 + 256, 4 * 512 + 4);
        assert!(
            (sum[center] / luminance[center] - 1.0).abs() < 0.03,
            "{} against {}",
            sum[center],
            luminance[center]
        );
        assert!(
            (sum[corner] - luminance[corner]).abs() < 0.002,
            "{} against {}",
            sum[corner],
            luminance[corner]
        );
        assert!(read_line_sums(&measured)["luminance@sum"].contains("weights measured"));

        // Red alone by hand: the sum is red fitted to luminance, which is
        // as bright as luminance.
        let step = document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::LINE_SUM)
            .unwrap()
            .id;
        document.set_step_settings(
            step,
            serde_json::json!({
                "weights": "manual", "luminance": 0.0, "red": 1.0, "green": 0.0, "blue": 0.0
            }),
        );
        let manual = folder.path().join("manual.pgtiles");
        let lines = prepare(&document, &manual);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("weights set by hand")),
            "{lines:#?}"
        );
        let (alone, red) = (read(&manual, "luminance@sum"), read(&manual, "red"));
        assert!(luminance[center] > 2.5 * red[center]);
        assert!(
            (alone[center] / luminance[center] - 1.0).abs() < 0.03,
            "{} against {}",
            alone[center],
            luminance[center]
        );
    }

    /// Stacks with a saturation level and no clipping map, as files from
    /// another stacker are, have their continuum subtracted: the fit finds
    /// the quarter of R's light that lies under Ha.
    #[test]
    fn a_line_with_saturation_levels_alone_has_its_continuum_subtracted() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_line_field(
            folder.path(),
            "Field_Ha.xisf",
            "Ha",
            (0.25, 0.2),
            0.05,
            (None, Some(10.0)),
        );
        let red = write_line_field(
            folder.path(),
            "Field_R.xisf",
            "R",
            (1.0, 0.0),
            0.0,
            (None, Some(10.0)),
        );
        let stacks: Vec<PrepareStack> = [&ha, &red]
            .iter()
            .map(|path| {
                StackFile::new(channel_of_file(path).unwrap(), path)
                    .unwrap()
                    .stack()
            })
            .collect();
        let document = crate::studio::document_from_color_setup(
            "Field",
            &serde_json::json!({ "emission": {} }),
            &["ha", "red"],
        )
        .unwrap();
        let output = folder.path().join("picture.pgtiles");
        let lines = Mutex::new(Vec::new());
        prepare_store(Prepare {
            stacks: &stacks,
            document: &document,
            tools: None::<&NoTools>,
            folder: &output.with_extension("sources"),
            output: &output,
            calibrate: &|_| Calibration::NotAsked,
            sky: None,
            report: &|line| lines.lock().unwrap().push(line.to_string()),
            progress: &|_, _, _| {},
            stopped: &|| false,
        })
        .unwrap();
        let lines = lines.into_inner().unwrap();
        let continuum = lines
            .iter()
            .find(|line| line.contains("continuum:"))
            .unwrap_or_else(|| panic!("no continuum line in {lines:#?}"));
        assert!(continuum.contains("subtracted"), "{continuum}");
        let weight: f64 = continuum
            .rsplit("weights ")
            .next()
            .and_then(|weights| weights.trim().parse().ok())
            .unwrap_or_else(|| panic!("no weight in {continuum}"));
        assert!((weight - 0.25).abs() < 0.03, "{continuum}");
        assert!(
            lines.iter().any(|line| line.contains("saturates at 10")),
            "{lines:#?}"
        );
    }

    /// Prepares a picture of Ha and R line fields, with continuum
    /// subtraction on, and returns what the run reported.
    fn prepare_line_fields(
        folder: &Path,
        red_clip: Option<f32>,
        document: impl FnOnce(&mut Document),
    ) -> (Vec<String>, PathBuf) {
        let ha = write_line_field(
            folder,
            "Field_Ha.xisf",
            "Ha",
            (0.25, 0.2),
            0.05,
            (None, None),
        );
        let red = write_line_field(
            folder,
            "Field_R.xisf",
            "R",
            (1.0, 0.0),
            0.0,
            (red_clip, None),
        );
        prepare_fields(folder, &[ha, red], &["ha", "red"], document)
    }

    /// Prepares a picture of the stacks `files` with continuum subtraction
    /// on, and returns what the run reported.
    fn prepare_fields(
        folder: &Path,
        files: &[PathBuf],
        channels: &[&str],
        document: impl FnOnce(&mut Document),
    ) -> (Vec<String>, PathBuf) {
        let stacks: Vec<PrepareStack> = files
            .iter()
            .map(|path| {
                StackFile::new(channel_of_file(path).unwrap(), path)
                    .unwrap()
                    .stack()
            })
            .collect();
        let mut picture = crate::studio::document_from_color_setup(
            "Field",
            &serde_json::json!({ "emission": {} }),
            channels,
        )
        .unwrap();
        document(&mut picture);
        let output = folder.join("picture.pgtiles");
        let lines = Mutex::new(Vec::new());
        prepare_store(Prepare {
            stacks: &stacks,
            document: &picture,
            tools: None::<&NoTools>,
            folder: &output.with_extension("sources"),
            output: &output,
            calibrate: &|_| Calibration::NotAsked,
            sky: None,
            report: &|line| lines.lock().unwrap().push(line.to_string()),
            progress: &|_, _, _| {},
            stopped: &|| false,
        })
        .unwrap();
        (lines.into_inner().unwrap(), output)
    }

    /// The continuum by star colors, on stars whose Ha rises as their G
    /// falls: the weight of G is negative, and the nebula stays.
    #[test]
    fn star_colors_weigh_two_stacks_under_ha() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let field = |file: &str, filter: &str, light, nebula| {
            write_line_field(folder, file, filter, light, nebula, (None, None))
        };
        let ha = field("Field_Ha.xisf", "Ha", (0.25, 0.2), 0.05);
        let red = field("Field_R.xisf", "R", (1.0, 0.0), 0.0);
        let green = field("Field_G.xisf", "G", (1.0, -0.8), 0.0);
        let by = |colors: &str| {
            let color = serde_json::json!({ "color": { "colors": colors } });
            move |document: &mut Document| {
                let step = document
                    .stage(crate::studio::StageKind::Linear)
                    .steps
                    .iter()
                    .find(|step| step.kind.name() == crate::studio::flow_operations::EMISSION)
                    .unwrap()
                    .id;
                document.set_step_settings(step, color);
            }
        };
        let said = |lines: &[String]| {
            lines
                .iter()
                .find(|line| line.contains("continuum:"))
                .unwrap_or_else(|| panic!("no continuum line in {lines:#?}"))
                .clone()
        };
        let three = [ha.clone(), red.clone(), green];
        let (lines, output) = prepare_fields(folder, &three, &["ha", "red", "green"], by("stars"));
        let words = said(&lines);
        let weight = |of: &str| -> f64 {
            let (_, rest) = words.split_once(of).unwrap_or_else(|| panic!("{words}"));
            rest.split([',', ' ']).next().unwrap().parse().unwrap()
        };
        assert!((weight("weights R ") - 0.3125).abs() < 0.01, "{words}");
        assert!((weight(", G ") + 0.0625).abs() < 0.01, "{words}");
        assert!(output.exists());

        // A galaxy's colors need all three stacks.
        let (lines, _) = prepare_fields(folder, &three, &["ha", "red", "green"], by("galaxy"));
        assert!(
            said(&lines).contains("need the R, G and B stacks"),
            "{lines:#?}"
        );

        // Without G, the line has one scale.
        let (lines, _) = prepare_fields(folder, &[ha, red], &["ha", "red"], by("stars"));
        assert!(said(&lines).contains("weights 0.2"), "{lines:#?}");
    }

    /// A stack with no clipping map and no saturation level has its
    /// saturated stars measured from its pixels: the continuum fit leaves
    /// them out, and the run records them for PSF Studio to show.
    #[test]
    fn saturated_stars_are_measured_where_nothing_says_where_a_stack_clipped() {
        let folder = tempfile::tempdir().unwrap();
        let (lines, output) = prepare_line_fields(folder.path(), Some(0.4), |_| {});
        let continuum = lines
            .iter()
            .find(|line| line.contains("continuum:"))
            .unwrap_or_else(|| panic!("no continuum line in {lines:#?}"));
        assert!(continuum.contains("subtracted"), "{continuum}");
        let weight: f64 = continuum
            .rsplit("weights ")
            .next()
            .and_then(|weights| weights.trim().parse().ok())
            .unwrap_or_else(|| panic!("no weight in {continuum}"));
        assert!((weight - 0.25).abs() < 0.03, "{continuum}");
        let measured = read_saturated_stars(&output);
        let red = measured
            .iter()
            .find(|(input, _)| input.as_str() != "ha")
            .map(|(_, stars)| stars.len())
            .unwrap_or_else(|| panic!("no red stars in {measured:?}"));
        assert!(red > 0, "{measured:?}");
        assert!(
            measured.get("ha").is_none_or(Vec::is_empty),
            "Ha did not clip: {measured:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("saturated star(s) measured")),
            "{lines:#?}"
        );
    }

    /// What a person paints over the measured stars is part of the store's
    /// key, so painting runs continuum subtraction again.
    #[test]
    fn painting_over_saturated_stars_changes_the_planned_key() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_line_field(
            folder.path(),
            "Field_Ha.xisf",
            "Ha",
            (0.25, 0.2),
            0.05,
            (None, None),
        );
        let stacks = vec![StackFile::new(channel_of_file(&ha).unwrap(), &ha)
            .unwrap()
            .stack()];
        let mut document = crate::studio::document_from_color_setup(
            "Field",
            &serde_json::json!({ "emission": {} }),
            &["ha", "red"],
        )
        .unwrap();
        let before = planned_key(&stacks, &document, false).unwrap();
        let star = crate::saturated_stars::SaturatedStar {
            x: 10.0,
            y: 10.0,
            radius: 12.0,
        };
        let mut measured = BTreeMap::new();
        measured.insert("ha".to_string(), vec![star.stroke()]);
        assert!(document.show_saturated_stars(&measured));
        // The measured stars alone do not change it: the run measures them.
        assert_eq!(planned_key(&stacks, &document, false).unwrap(), before);
        let mask = document
            .masks()
            .iter()
            .find(|mask| mask.saturated_stars.is_some())
            .unwrap()
            .id;
        assert!(document.touch_up_mask(mask, star.stroke()));
        assert_ne!(planned_key(&stacks, &document, false).unwrap(), before);
    }

    use crate::channels::{ChainResult, ChainRun, LinearProgram, LinearStep};
    use crate::studio::{tool_step, StepRecord};
    use seiza_stacking::SimilarityTransform;
    use std::sync::Mutex;

    /// The sky of [`write_ha`] at a point of the reference grid: a gradient
    /// and stars, with no noise.
    fn sky(x: f64, y: f64) -> f32 {
        let star: f64 = (0..24)
            .map(|at| {
                let at = f64::from(at);
                let (cx, cy) = (12.0 + (at * 37.0) % 168.0, 10.0 + (at * 23.0) % 108.0);
                0.6 * (-((x - cx).powi(2) + (y - cy).powi(2)) / 4.0).exp()
            })
            .sum();
        (0.05 + 0.02 * x / 192.0 + star) as f32
    }

    /// A 192 x 128 stack of `filter` whose pixel (x, y) sees the sky at
    /// `transform` of it on the reference grid.
    fn write_sky(
        folder: &Path,
        file: &str,
        filter: &str,
        transform: SimilarityTransform,
    ) -> PathBuf {
        let (width, height) = (192, 128);
        let pixels: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = transform.apply((at % width) as f64, (at / width) as f64);
                sky(x, y)
            })
            .collect();
        let path = folder.join(file);
        seiza_xisf::write_f32_image(
            &path,
            width,
            height,
            seiza_fits::F32ImageData::Mono(&pixels),
            &[WriteHeaderCard::new(
                "FILTER",
                HeaderValue::String(filter.into()),
            )],
        )
        .expect("the stack is written");
        path
    }

    /// Tools that double each image and keep what they ran on. With
    /// `smaller`, they give an image one pixel narrower.
    #[derive(Default)]
    struct Doubling {
        smaller: bool,
        runs: Mutex<Vec<(String, usize, usize)>>,
    }

    impl LinearTools for Doubling {
        type Tool = serde_json::Value;

        fn extend_chain(
            &self,
            _chain: &[serde_json::Value],
            _tool: &serde_json::Value,
        ) -> Option<Vec<serde_json::Value>> {
            None
        }

        fn name(&self, _tool: &serde_json::Value) -> String {
            "doubling".to_string()
        }

        fn run_chain(
            &self,
            run: &ChainRun<'_, serde_json::Value>,
            _progress: &dyn Fn(&str, f32),
        ) -> Result<ChainResult> {
            let image = run.image;
            self.runs
                .lock()
                .unwrap()
                .push((run.revision.to_string(), image.width, image.channels));
            let width = if self.smaller {
                image.width - 1
            } else {
                image.width
            };
            let data = (0..image.height)
                .flat_map(|y| {
                    let row = y * image.width * image.channels;
                    image.data[row..row + width * image.channels].to_vec()
                })
                .map(|sample| sample * 2.0)
                .collect();
            Ok(ChainResult {
                image: LinearImage::new(width, image.height, image.channels, data)?,
                stars: None,
                parts: crate::star_parts::StarParts::default(),
                ids: vec![format!("{}+doubled", run.revision)],
            })
        }

        fn deconvolve(
            &self,
            _config: seiza_deconvolution::DeconvolutionConfig,
            _source: &str,
            _revision: &str,
            frame: &seiza_stacking::FitsFrame,
        ) -> Result<(LinearImage, String)> {
            Ok((frame.image.clone(), "deconvolved".to_string()))
        }
    }

    fn program<'a, R: LinearTools>(
        tools: Option<&'a R>,
        roles: &[StackColorRole],
        steps: Vec<LinearStep<R::Tool>>,
    ) -> LinearProgram<'a, R> {
        LinearProgram {
            tools,
            sources: roles
                .iter()
                .map(|role| (*role, (format!("mono:{role:?}"), "1".to_string())))
                .collect(),
            steps,
            sums: Vec::new(),
            keep_empty_edges: Default::default(),
            short_exposures: Default::default(),
            progress: &|_, _, _| {},
            stopped: &|| false,
            masks: Default::default(),
            sky: None,
        }
    }

    fn background(
        strength: f64,
        regions: Vec<seiza_background::ProtectedRegion>,
    ) -> StackBackgroundExtraction {
        StackBackgroundExtraction {
            config: seiza_background::BackgroundConfig {
                search_steps: 0,
                protected_regions: regions,
                ..Default::default()
            },
            correction_mode: Default::default(),
            strength,
            protect_catalog_emission: false,
        }
    }

    use crate::color::StackBackgroundExtraction;

    /// A region drawn on the picture is kept out of the background fit of a
    /// channel registered onto it at the same place in the sky, though the
    /// channel is fitted in its own, shifted and rotated, frame.
    #[test]
    fn a_protected_region_covers_the_same_sky_in_every_channel() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_sky(
            folder.path(),
            "ha.xisf",
            "Ha",
            SimilarityTransform::IDENTITY,
        );
        let moved = SimilarityTransform {
            scale: 1.0,
            rotation_radians: 0.03,
            translation_x: 22.0,
            translation_y: -12.0,
        };
        let oiii = write_sky(folder.path(), "oiii.xisf", "OIII", moved);
        let drawn = seiza_background::ProtectedRegion::Ellipse {
            center: [0.5, 0.5],
            radii: [0.2, 0.28],
            rotation_degrees: 0.0,
        };
        let roles = [StackColorRole::Ha, StackColorRole::Oiii];
        let steps = vec![LinearStep::Background {
            step: uuid::Uuid::new_v4(),
            roles: roles.to_vec(),
            extraction: background(1.0, vec![drawn.clone()]),
            tool: None,
            reference: None,
        }];
        let prepared = RegisteredChannels::prepare(
            &[(roles[0], ha.as_path()), (roles[1], oiii.as_path())],
            Some(&program(None::<&NoTools>, &roles, steps)),
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .unwrap();
        let inside = |x: f64, y: f64| {
            let seiza_background::ProtectedRegion::Ellipse { center, radii, .. } = &drawn else {
                unreachable!()
            };
            // A little inside the edge, which a sample's window may touch.
            let (dx, dy) = (x / 191.0 - center[0], y / 127.0 - center[1]);
            (dx / (0.8 * radii[0])).powi(2) + (dy / (0.8 * radii[1])).powi(2) <= 1.0
        };
        for (role, fit) in &prepared.backgrounds {
            assert!(fit.diagnostics.protected_regions > 0, "{role:?}");
            let onto = if *role == StackColorRole::Oiii {
                moved
            } else {
                SimilarityTransform::IDENTITY
            };
            for sample in &fit.samples {
                let (x, y) = onto.apply(sample.x as f64, sample.y as f64);
                assert!(
                    !inside(x, y),
                    "{role:?} sampled ({}, {}), which is ({x:.0}, {y:.0}) on the picture",
                    sample.x,
                    sample.y
                );
            }
        }
    }

    /// Stacks with one canvas in their headers are not matched on their
    /// stars. These are two pixels apart, which a registration would undo.
    #[test]
    fn stacks_on_one_canvas_are_not_registered() {
        let folder = tempfile::tempdir().unwrap();
        let shifted = |x: f64| SimilarityTransform {
            translation_x: x,
            ..SimilarityTransform::IDENTITY
        };
        let on = |file: &str, filter: &str, x: f64, canvas: &str| {
            let path = write_sky(folder.path(), file, filter, shifted(x));
            let frame = crate::image_io::open_linear_frame(&path).unwrap();
            let path = path.with_extension("fits");
            seiza_stacking::write_processed_image_fits_f32(
                &path,
                &frame.image,
                &[],
                &[WriteHeaderCard::new(
                    crate::shared_canvas::CANVAS_CARD,
                    HeaderValue::String(canvas.into()),
                )],
            )
            .unwrap();
            path
        };
        let ha = on("ha.xisf", "Ha", 0.0, "one");
        let oiii = on("oiii.xisf", "OIII", 2.0, "one");
        let other = on("sii.xisf", "SII", 2.0, "two");
        let prepared = RegisteredChannels::prepare(
            &[
                (StackColorRole::Ha, ha.as_path()),
                (StackColorRole::Oiii, oiii.as_path()),
                (StackColorRole::Sii, other.as_path()),
            ],
            None::<&LinearProgram<'_, NoTools>>,
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .unwrap();
        let moved: Vec<Option<f64>> = prepared
            .placements
            .iter()
            .map(|placement| {
                let registration = placement.registration.as_ref()?;
                Some(registration.drift_pixels.round())
            })
            .collect();
        assert_eq!(moved, [None, None, Some(2.0)]);
    }

    /// A Background extraction step with the multiscale method runs as any
    /// other: the store's record of the fit is Seiza's grid model, and a
    /// region a person drew is kept out of the cells it is made from.
    #[test]
    fn a_multiscale_background_is_fitted_outside_a_protected_region() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_sky(
            folder.path(),
            "ha.xisf",
            "Ha",
            SimilarityTransform::IDENTITY,
        );
        let drawn = seiza_background::ProtectedRegion::Ellipse {
            center: [0.5, 0.5],
            radii: [0.2, 0.28],
            rotation_degrees: 0.0,
        };
        let mut settings = serde_json::to_value(background(1.0, vec![drawn])).unwrap();
        crate::background_method::set_method(
            &mut settings,
            crate::background_method::Method::Multiscale,
        );
        let extraction: StackBackgroundExtraction = serde_json::from_value(settings).unwrap();
        let roles = [StackColorRole::Ha];
        let steps = vec![LinearStep::Background {
            step: uuid::Uuid::new_v4(),
            roles: roles.to_vec(),
            extraction,
            tool: None,
            reference: None,
        }];
        let prepared = RegisteredChannels::prepare(
            &[(roles[0], ha.as_path())],
            Some(&program(None::<&NoTools>, &roles, steps)),
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .unwrap();
        let (_, fit) = &prepared.backgrounds[0];
        assert!(
            matches!(fit.model, seiza_background::FittedModel::Grid { .. }),
            "{:?}",
            fit.model
        );
        assert_eq!(fit.diagnostics.protected_regions, 1);
        assert!(!fit.samples.is_empty());
        for sample in &fit.samples {
            let (dx, dy) = (sample.x as f64 / 191.0 - 0.5, sample.y as f64 / 127.0 - 0.5);
            assert!(
                (dx / 0.2).powi(2) + (dy / 0.28).powi(2) > 1.0,
                "a cell at ({}, {}) is inside the region",
                sample.x,
                sample.y
            );
        }
    }

    /// A tool that halves each image and counts the times it really runs,
    /// not the times its result is read from the cache.
    struct CountingTool(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl crate::tools::host::ToolEngine for CountingTool {
        fn providers(&self) -> Vec<&'static str> {
            vec![crate::tools::steps::NOISE_MODEL]
        }

        fn schema(&self, _provider: &str) -> Result<seiza_stacking::ExternalToolSchema, String> {
            Ok(seiza_stacking::ExternalToolSchema {
                schema_version: 6,
                cli_version: "counting 1".into(),
                key: crate::tools::steps::NOISE_MODEL.into(),
                name: crate::tools::steps::NOISE_MODEL_NAME.into(),
                ml_version: None,
                licensed: true,
                license_message: None,
                parameters: Vec::new(),
            })
        }

        fn run(
            &self,
            _schema: &seiza_stacking::ExternalToolSchema,
            _request: &seiza_stacking::ExternalToolRequest,
            image: &LinearImage,
            _headers: &[(String, seiza_fits::HeaderValue)],
            _stopped: &(dyn Fn() -> bool + Sync),
            _progress: &(dyn Fn(f32) + Sync),
        ) -> Result<seiza_stacking::ProcessedStackImage, String> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut image = image.clone();
            image.data.iter_mut().for_each(|sample| *sample *= 0.5);
            Ok(seiza_stacking::ProcessedStackImage {
                image,
                stars: None,
                device: None,
                warnings: Vec::new(),
            })
        }
    }

    /// A star removal that keeps a quarter of each sample as stars, and a
    /// noise reduction that halves an image and counts its runs. Each part
    /// the removal is asked to keep apart is a sixteenth of the sample,
    /// out of the stars.
    struct SplittingTool(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl crate::tools::host::ToolEngine for SplittingTool {
        fn providers(&self) -> Vec<&'static str> {
            vec!["sxt", crate::tools::steps::NOISE_MODEL]
        }

        fn schema(&self, provider: &str) -> Result<seiza_stacking::ExternalToolSchema, String> {
            Ok(seiza_stacking::ExternalToolSchema {
                schema_version: 6,
                cli_version: "splitting 1".into(),
                key: provider.into(),
                name: provider.into(),
                ml_version: None,
                licensed: true,
                license_message: None,
                // A star removal saves the stars it takes out, and can
                // keep each part apart from them.
                parameters: (provider == "sxt")
                    .then(|| seiza_stacking::ExternalToolParameter {
                        name: "stars".into(),
                        flag: Some("--stars".into()),
                        label: "Stars".into(),
                        description: "Save the stars.".into(),
                        kind: seiza_stacking::ExternalParameterKind::Bool { default: true },
                    })
                    .into_iter()
                    .chain(
                        Made::PARTS
                            .into_iter()
                            .filter(|_| provider == "sxt")
                            .map(|made| {
                                let name = crate::studio::separate_setting(made);
                                seiza_stacking::ExternalToolParameter {
                                    flag: Some(format!("--{}", name.replace('_', "-"))),
                                    name,
                                    label: made.title().into(),
                                    description: "Keep this part apart.".into(),
                                    kind: seiza_stacking::ExternalParameterKind::Bool {
                                        default: false,
                                    },
                                }
                            }),
                    )
                    .collect(),
            })
        }

        fn run_with_parts(
            &self,
            schema: &seiza_stacking::ExternalToolSchema,
            request: &seiza_stacking::ExternalToolRequest,
            image: &LinearImage,
            headers: &[(String, seiza_fits::HeaderValue)],
            stopped: &(dyn Fn() -> bool + Sync),
            progress: &(dyn Fn(f32) + Sync),
        ) -> Result<crate::tools::chain::StepImages, String> {
            let mut images = crate::tools::chain::StepImages::from(
                self.run(schema, request, image, headers, stopped, progress)?,
            );
            let Some(stars) = &mut images.processed.stars else {
                return Ok(images);
            };
            for made in Made::PARTS {
                let name = crate::studio::separate_setting(made);
                let asked = request.parameters.iter().any(|(key, value)| {
                    *key == name
                        && matches!(value, seiza_stacking::ExternalParameterValue::Bool(true))
                });
                if asked {
                    let mut part = image.clone();
                    for (taken, star) in part.data.iter_mut().zip(&mut stars.data) {
                        *taken *= 0.0625;
                        *star -= *taken;
                    }
                    images.parts.set(made, part)?;
                }
            }
            Ok(images)
        }

        fn run(
            &self,
            schema: &seiza_stacking::ExternalToolSchema,
            _request: &seiza_stacking::ExternalToolRequest,
            image: &LinearImage,
            _headers: &[(String, seiza_fits::HeaderValue)],
            _stopped: &(dyn Fn() -> bool + Sync),
            _progress: &(dyn Fn(f32) + Sync),
        ) -> Result<seiza_stacking::ProcessedStackImage, String> {
            let scaled = |by: f32| {
                let mut scaled = image.clone();
                scaled.data.iter_mut().for_each(|sample| *sample *= by);
                scaled
            };
            if schema.key == "sxt" {
                return Ok(seiza_stacking::ProcessedStackImage {
                    image: scaled(0.75),
                    stars: Some(scaled(0.25)),
                    device: None,
                    warnings: Vec::new(),
                });
            }
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(seiza_stacking::ProcessedStackImage {
                image: scaled(0.5),
                stars: None,
                device: None,
                warnings: Vec::new(),
            })
        }
    }

    /// A linear fit brings each channel of its group to the levels of the
    /// reference, which keeps its samples, and what follows starts from the
    /// fitted channels.
    #[test]
    fn a_linear_fit_brings_a_groups_channels_to_the_reference() {
        let folder = tempfile::tempdir().unwrap();
        let green = write_sky(
            folder.path(),
            "green.xisf",
            "G",
            SimilarityTransform::IDENTITY,
        );
        // Red is the same sky at half the level, on a pedestal.
        let (width, height) = (192, 128);
        let dimmer: Vec<f32> = (0..width * height)
            .map(|at| 0.5 * sky((at % width) as f64, (at / width) as f64) + 0.01)
            .collect();
        let red = folder.path().join("red.xisf");
        seiza_xisf::write_f32_image(
            &red,
            width,
            height,
            seiza_fits::F32ImageData::Mono(&dimmer),
            &[WriteHeaderCard::new(
                "FILTER",
                HeaderValue::String("R".into()),
            )],
        )
        .unwrap();
        let roles = [StackColorRole::Red, StackColorRole::Green];
        let fit = uuid::Uuid::new_v4();
        let steps: Vec<LinearStep<crate::tools::chain::ProcessingStep>> =
            vec![LinearStep::LinearFit {
                step: fit,
                roles: roles.to_vec(),
                reference: StackColorRole::Green,
            }];
        let prepared = RegisteredChannels::prepare(
            &[(roles[0], red.as_path()), (roles[1], green.as_path())],
            Some(&program(
                None::<&crate::tools::host::HostTools<crate::tools::host::LocalHost>>,
                &roles,
                steps,
            )),
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .unwrap();
        let (stacked_red, stacked_green) = (
            prepared.stacked(StackColorRole::Red).unwrap(),
            prepared.stacked(StackColorRole::Green).unwrap(),
        );
        let (fitted, reference) = (
            prepared.last_state("red").unwrap(),
            prepared.last_state("green").unwrap(),
        );
        let far = |a: &[f32], b: &[f32]| {
            a.iter()
                .zip(b)
                .filter(|(a, b)| a.is_finite() && b.is_finite())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max)
        };
        // Outside the stacks the grid has no samples.
        assert_eq!(far(&reference.data, &stacked_green.data), 0.0);
        assert!(far(&stacked_red.data, &stacked_green.data) > 0.02);
        assert!(far(&fitted.data, &reference.data) < 2e-3);
        // Both channels have a state after the step.
        for channel in ["red", "green"] {
            assert!(prepared.states[channel]
                .iter()
                .any(|state| state.step == fit));
        }

        // Color calibration adjusts after the fit: its gain is what the
        // channel's light becomes, as stacked, so the fitted state takes it
        // over the fit's own gain of 2, and the stacked plane takes it
        // whole. The fit's offset stays.
        let mut prepared = prepared;
        let at = (0..fitted.data.len())
            .filter(|at| fitted.data[*at].is_finite())
            .max_by(|a, b| fitted.data[*a].total_cmp(&fitted.data[*b]))
            .unwrap();
        prepared.scale_channel(StackColorRole::Red, 3.0);
        let stacked_after = prepared.stacked(StackColorRole::Red).unwrap();
        let fitted_after = prepared.last_state("red").unwrap();
        assert!((stacked_after.data[at] / stacked_red.data[at] - 3.0).abs() < 1e-4);
        assert!((fitted_after.data[at] / fitted.data[at] - 1.5).abs() < 0.01);
    }

    /// A tool on the stars a star removal took out runs on those stars, as
    /// on any input, and leaves the channel they came from as it was. A
    /// tool on the stars before they are taken out is passed over.
    #[test]
    fn a_tool_on_the_stars_runs_on_the_stars_a_removal_took_out() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_sky(
            folder.path(),
            "ha.xisf",
            "Ha",
            SimilarityTransform::IDENTITY,
        );
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let host = crate::tools::host::LocalHost::with_rc_astro(None)
            .with_engine(Box::new(SplittingTool(runs.clone())));
        let tools = crate::tools::host::HostTools {
            host: &host,
            cache: &folder.path().join("cache"),
            cancel: None,
        };
        let roles = [StackColorRole::Ha];
        let tool = |provider: &str, stars: bool| LinearStep::Tool {
            step: uuid::Uuid::new_v4(),
            roles: roles.to_vec(),
            label: if stars { "ha@stars" } else { "ha" }.into(),
            tool: crate::tools::chain::ProcessingStep {
                provider: provider.into(),
                parameters: BTreeMap::new(),
            },
            shifted: false,
            stars,
        };
        let removal = tool("sxt", false);
        let noise = tool(crate::tools::steps::NOISE_MODEL, true);
        let LinearStep::Tool { step: noise_id, .. } = &noise else {
            unreachable!()
        };
        let noise_id = *noise_id;
        let prepare = |steps: Vec<LinearStep<crate::tools::chain::ProcessingStep>>| {
            RegisteredChannels::prepare(
                &[(roles[0], ha.as_path())],
                Some(&program(Some(&tools), &roles, steps)),
                None,
                &seiza_stacking::GpuOptions::cpu(),
            )
            .unwrap()
        };
        let tool_with_id = |id: uuid::Uuid, provider: &str, stars: bool| LinearStep::Tool {
            step: id,
            roles: roles.to_vec(),
            label: "ha".into(),
            tool: crate::tools::chain::ProcessingStep {
                provider: provider.into(),
                parameters: BTreeMap::new(),
            },
            shifted: false,
            stars,
        };
        let removal_id = match &removal {
            LinearStep::Tool { step, .. } => *step,
            _ => unreachable!(),
        };
        let prepared = prepare(vec![removal, noise]);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
        let taken_out = prepared.plane("ha@stars").unwrap();
        let stars = prepared.last_state("ha@stars").unwrap();
        for (after, before) in stars.data.iter().zip(&taken_out.data) {
            assert!((after - before * 0.5).abs() < 1e-6);
        }
        assert_eq!(
            prepared.states["ha@stars"]
                .iter()
                .map(|state| state.step)
                .collect::<Vec<_>>(),
            [noise_id]
        );
        // Ha is the removal's starless result, untouched by the stars' tool.
        let stacked = prepared.stacked(StackColorRole::Ha).unwrap();
        let starless = prepared.last_state("ha").unwrap();
        for (after, before) in starless.data.iter().zip(&stacked.data) {
            assert!((after - before * 0.75).abs() < 1e-4 * before.abs().max(1.0));
        }

        // Prepared again: the stars' tool is read from the cache.
        let again = prepare(vec![
            tool_with_id(removal_id, "sxt", false),
            tool_with_id(noise_id, crate::tools::steps::NOISE_MODEL, true),
        ]);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(again.last_state("ha@stars").unwrap().data, stars.data);

        // Before the stars are taken out, there are none to run on.
        let early = prepare(vec![
            tool_with_id(noise_id, crate::tools::steps::NOISE_MODEL, true),
            tool_with_id(removal_id, "sxt", false),
        ]);
        assert!(!early.states.contains_key("ha@stars"));
        // A removal that keeps no part apart makes no plane for one.
        for made in Made::PARTS {
            assert!(prepared.plane(&made_input("ha", made)).is_none());
        }

        // A removal that keeps the halos and the galaxies apart makes a
        // plane for each beside the stars, and none for the spikes. The
        // starless image, the stars and the parts add back to the stack.
        let apart = |id: uuid::Uuid| LinearStep::Tool {
            step: id,
            roles: roles.to_vec(),
            label: "ha".into(),
            tool: crate::tools::chain::ProcessingStep {
                provider: "sxt".into(),
                parameters: BTreeMap::from([
                    (
                        "separate_halos".to_string(),
                        seiza_stacking::ExternalParameterValue::Bool(true),
                    ),
                    (
                        "separate_galaxies".to_string(),
                        seiza_stacking::ExternalParameterValue::Bool(true),
                    ),
                ]),
            },
            shifted: false,
            stars: false,
        };
        let parted = prepare(vec![apart(removal_id)]);
        let (halos, galaxies) = (
            parted.plane("ha@halos").unwrap(),
            parted.plane("ha@galaxies").unwrap(),
        );
        assert!(parted.plane("ha@spikes").is_none());
        let (starless, stars) = (
            parted.last_state("ha").unwrap(),
            parted.plane("ha@stars").unwrap(),
        );
        for (at, before) in stacked.data.iter().enumerate() {
            let near = |value: f32, share: f32| {
                (value - before * share).abs() < 1e-4 * before.abs().max(1.0)
            };
            assert!(near(halos.data[at], 0.0625) && near(galaxies.data[at], 0.0625));
            assert!(near(stars.data[at], 0.125) && near(starless.data[at], 0.75));
            let sum = starless.data[at] + stars.data[at] + halos.data[at] + galaxies.data[at];
            assert!(near(sum, 1.0));
        }
        // Prepared again, the parts are read back from the step's cache.
        let again = prepare(vec![apart(removal_id)]);
        assert_eq!(again.plane("ha@halos").unwrap().data, halos.data);
        assert_eq!(again.plane("ha@galaxies").unwrap().data, galaxies.data);
    }

    /// A Background extraction after an input's tool uses the tool's
    /// result: a change to the background reads that result again rather
    /// than running the tool.
    #[test]
    fn a_background_change_after_a_tool_does_not_run_the_tool_again() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_sky(
            folder.path(),
            "ha.xisf",
            "Ha",
            SimilarityTransform::IDENTITY,
        );
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let host = crate::tools::host::LocalHost::with_rc_astro(None)
            .with_engine(Box::new(CountingTool(runs.clone())));
        let tools = crate::tools::host::HostTools {
            host: &host,
            cache: &folder.path().join("cache"),
            cancel: None,
        };
        let roles = [StackColorRole::Ha];
        let (tool_step, background_step) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let prepare = |strength: f64| {
            let steps = vec![
                LinearStep::Tool {
                    step: tool_step,
                    roles: roles.to_vec(),
                    label: "ha".into(),
                    tool: crate::tools::chain::ProcessingStep {
                        provider: crate::tools::steps::NOISE_MODEL.into(),
                        parameters: BTreeMap::new(),
                    },
                    shifted: false,
                    stars: false,
                },
                LinearStep::Background {
                    step: background_step,
                    roles: roles.to_vec(),
                    extraction: background(strength, Vec::new()),
                    tool: None,
                    reference: None,
                },
            ];
            RegisteredChannels::prepare(
                &[(roles[0], ha.as_path())],
                Some(&program(Some(&tools), &roles, steps)),
                None,
                &seiza_stacking::GpuOptions::cpu(),
            )
            .unwrap()
        };
        let first = prepare(1.0);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
        let second = prepare(0.5);
        assert_eq!(
            runs.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the tool ran again for a change after it"
        );
        assert_ne!(
            first.last_state("ha").unwrap().data,
            second.last_state("ha").unwrap().data
        );
    }

    /// A tool step with a painted mask leaves the channel as it was where
    /// the mask covers and takes the tool's result elsewhere. A change to
    /// the mask reads the tool's kept result again instead of running it.
    #[test]
    fn a_masked_tool_keeps_the_input_where_its_mask_covers() {
        use crate::studio::{PaintedMask, Stroke, StrokeMode};
        let folder = tempfile::tempdir().unwrap();
        let ha = write_sky(
            folder.path(),
            "ha.xisf",
            "Ha",
            SimilarityTransform::IDENTITY,
        );
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let host = crate::tools::host::LocalHost::with_rc_astro(None)
            .with_engine(Box::new(CountingTool(runs.clone())));
        let tools = crate::tools::host::HostTools {
            host: &host,
            cache: &folder.path().join("cache"),
            cancel: None,
        };
        let roles = [StackColorRole::Ha];
        let tool_step = uuid::Uuid::new_v4();
        let dab = |x: f32| PaintedMask {
            strokes: vec![Stroke {
                points: vec![[x, 64.0]],
                radius: 20.0,
                hardness: 1.0,
                mode: StrokeMode::Add,
                opacity: None,
            }],
            ..PaintedMask::default()
        };
        let prepare = |mask: Option<PaintedMask>, with_tool: bool| {
            let steps = if with_tool {
                vec![LinearStep::Tool {
                    step: tool_step,
                    roles: roles.to_vec(),
                    label: "ha".into(),
                    tool: crate::tools::chain::ProcessingStep {
                        provider: crate::tools::steps::NOISE_MODEL.into(),
                        parameters: BTreeMap::new(),
                    },
                    shifted: false,
                    stars: false,
                }]
            } else {
                Vec::new()
            };
            let mut linear = program(Some(&tools), &roles, steps);
            if let Some(mask) = mask {
                linear.masks.insert(
                    tool_step,
                    crate::channels::StepMask {
                        parts: mask.parts(),
                        key: short_digest(&serde_json::to_string(&mask).unwrap()),
                    },
                );
            }
            RegisteredChannels::prepare(
                &[(roles[0], ha.as_path())],
                Some(&linear),
                None,
                &seiza_stacking::GpuOptions::cpu(),
            )
            .unwrap()
            .last_state("ha")
            .unwrap()
        };
        let stacked = prepare(None, false);
        let masked = prepare(Some(dab(40.0)), true);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
        let at = |image: &LinearImage, x: usize, y: usize| image.data[y * image.width + x];
        // Under the dab the stack is as it was; away from it, halved.
        assert_eq!(at(&masked, 40, 64), at(&stacked, 40, 64));
        assert!((at(&masked, 150, 64) - at(&stacked, 150, 64) * 0.5).abs() < 1e-6);
        // The dab moved: the tool's kept result is read again.
        let moved = prepare(Some(dab(150.0)), true);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(at(&moved, 150, 64), at(&stacked, 150, 64));
        assert!((at(&moved, 40, 64) - at(&stacked, 40, 64) * 0.5).abs() < 1e-6);
    }

    /// A tool on the stars changes the stars' key and no other: the stars
    /// are an input with steps of their own.
    #[test]
    fn a_tool_on_the_stars_changes_the_stars_key_alone() {
        let stack = |role| PrepareStack {
            role,
            path: PathBuf::new(),
            source: String::new(),
            revision: String::new(),
            key: format!("{role:?}-1"),
            clipping: None,
            stars: false,
        };
        let stacks = [stack(StackColorRole::Red)];
        let entry = |step: &str, operation: &str, band: &str, settings: f64| {
            serde_json::json!({
                "step": step, "operation": operation, "band": band, "settings": settings,
            })
        };
        let programs = |stars: Option<f64>| {
            let mut programs = serde_json::Map::new();
            programs.insert(
                "red".into(),
                serde_json::json!([entry("sr", op::STAR_REMOVAL, "red", 1.0)]),
            );
            programs.insert(
                "red@stars".into(),
                serde_json::Value::Array(
                    stars
                        .map(|settings| entry("nr", op::NOISE_REDUCTION, "red@stars", settings))
                        .into_iter()
                        .collect(),
                ),
            );
            programs
        };
        let keys = |programs| {
            channel_keys(
                &stacks,
                &[],
                &programs,
                &Calibration::NotAsked,
                &BTreeMap::new(),
            )
            .unwrap()
        };
        let without = keys(programs(None));
        let with = keys(programs(Some(1.0)));
        let changed = keys(programs(Some(0.5)));
        assert_eq!(with["red"], without["red"]);
        assert_ne!(with["red@stars"], without["red@stars"]);
        assert_ne!(changed["red@stars"], with["red@stars"]);
    }

    /// A channel's key follows its own steps and the channels they read;
    /// the stars' key stops at the star removal that took them out.
    #[test]
    fn each_channels_key_follows_what_its_planes_are_made_from() {
        let stack = |role| PrepareStack {
            role,
            path: PathBuf::new(),
            source: String::new(),
            revision: String::new(),
            key: format!("{role:?}-1"),
            clipping: None,
            stars: false,
        };
        let stacks = [
            stack(StackColorRole::Red),
            stack(StackColorRole::Green),
            stack(StackColorRole::Blue),
        ];
        let entry = |step: &str, operation: &str, band: Option<&str>, settings: f64| {
            serde_json::json!({
                "step": step, "operation": operation, "band": band, "settings": settings,
            })
        };
        // Red: a star removal of its own, then one background over all
        // three, then a noise reduction of its own.
        let programs = |removal: f64, background: f64, after: f64| {
            let shared = entry("bg", op::BACKGROUND, None, background);
            let mut programs = serde_json::Map::new();
            programs.insert(
                "red".into(),
                serde_json::json!([
                    entry("sr", op::STAR_REMOVAL, Some("red"), removal),
                    shared.clone(),
                    entry("nr", op::NOISE_REDUCTION, Some("red"), after),
                ]),
            );
            for channel in ["green", "blue"] {
                programs.insert(channel.into(), serde_json::json!([shared.clone()]));
            }
            programs
        };
        let keys = |programs: &serde_json::Map<String, serde_json::Value>,
                    calibration: &Calibration| {
            channel_keys(&stacks, &[], programs, calibration, &BTreeMap::new()).unwrap()
        };
        let not_asked = Calibration::NotAsked;
        let before = keys(&programs(1.0, 1.0, 1.0), &not_asked);
        assert!(before.contains_key("red@stars"));
        assert!(!before.contains_key("green@stars"));

        // A background change: every channel's key changes, the stars' not.
        let background = keys(&programs(1.0, 0.5, 1.0), &not_asked);
        for channel in ["red", "green", "blue"] {
            assert_ne!(background[channel], before[channel], "{channel}");
        }
        assert_eq!(background["red@stars"], before["red@stars"]);

        // A change to red's star removal: red's stars and red change, and
        // so do green and blue, whose background was fitted with red.
        let removal = keys(&programs(0.5, 1.0, 1.0), &not_asked);
        assert_ne!(removal["red@stars"], before["red@stars"]);
        assert_ne!(removal["green"], before["green"]);

        // A step red alone takes after the background: only red changes.
        let after = keys(&programs(1.0, 1.0, 0.5), &not_asked);
        assert_ne!(after["red"], before["red"]);
        assert_eq!(after["green"], before["green"]);
        assert_eq!(after["blue"], before["blue"]);
        assert_eq!(after["red@stars"], before["red@stars"]);

        // A rebuilt stack changes the channels that read it.
        let mut rebuilt = stacks
            .iter()
            .map(|stack| stack.key.clone())
            .collect::<Vec<_>>();
        rebuilt[2] = "Blue-2".into();
        let restacked: Vec<PrepareStack> = stacks
            .iter()
            .zip(&rebuilt)
            .map(|(stack, key)| PrepareStack {
                key: key.clone(),
                ..copy_stack(stack)
            })
            .collect();
        let rebuilt = channel_keys(
            &restacked,
            &[],
            &programs(1.0, 1.0, 1.0),
            &not_asked,
            &BTreeMap::new(),
        )
        .unwrap();
        assert_ne!(rebuilt["blue"], before["blue"]);
        assert_eq!(rebuilt["red@stars"], before["red@stars"]);
    }

    fn copy_stack(stack: &PrepareStack) -> PrepareStack {
        stack.clone()
    }

    /// The same through a picture's document: a tool step before the
    /// Background extraction step, then a change to the background only.
    #[test]
    fn a_documents_background_change_reads_the_tools_kept_result() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let stack = StackFile::new(StackColorRole::Ha, &file).unwrap();
        let mut document = new_document("M 42", &[StackColorRole::Ha]).unwrap();
        document
            .insert_step(
                StageKind::Linear,
                0,
                tool_step(serde_json::json!({ "provider": crate::tools::steps::NOISE_MODEL }))
                    .for_band("ha"),
            )
            .unwrap();
        let background = document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::BACKGROUND)
            .expect("the default flow extracts the background")
            .clone();
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let host = crate::tools::host::LocalHost::with_rc_astro(None)
            .with_engine(Box::new(CountingTool(runs.clone())));
        let output = folder.path().join("picture.pgtiles");
        let sources = output.with_extension("sources");
        let tools = crate::tools::host::HostTools {
            host: &host,
            cache: &sources,
            cancel: None,
        };
        let prepare = |document: &Document| {
            prepare_store(Prepare {
                stacks: &[stack.stack()],
                document,
                tools: Some(&tools),
                folder: &sources,
                output: &output,
                calibrate: &|_| Calibration::NotAsked,
                sky: None,
                report: &|_| {},
                progress: &|_, _, _| {},
                stopped: &|| false,
            })
            .unwrap();
        };
        prepare(&document);
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
        let StepKind::Operation { mut settings, .. } = background.kind.clone() else {
            unreachable!()
        };
        settings["strength"] = serde_json::json!(0.4);
        settings["config"]["border_fraction"] = serde_json::json!(0.07);
        assert!(document.set_step_settings(background.id, settings));
        prepare(&document);
        assert_eq!(
            runs.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the tool ran again for a background change after it"
        );
    }

    /// The stretched plane of a channel with the layered stretch is made
    /// from the channel as the background extraction left it at its
    /// strength, not corrected in full.
    #[test]
    fn a_stretched_plane_is_made_at_the_backgrounds_strength() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_sky(
            folder.path(),
            "ha.xisf",
            "Ha",
            SimilarityTransform::IDENTITY,
        );
        let roles = [StackColorRole::Ha];
        let steps = vec![LinearStep::Background {
            step: uuid::Uuid::new_v4(),
            roles: roles.to_vec(),
            extraction: background(0.5, Vec::new()),
            tool: None,
            reference: None,
        }];
        let mut prepared = RegisteredChannels::prepare(
            &[(roles[0], ha.as_path())],
            Some(&program(None::<&NoTools>, &roles, steps)),
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .unwrap();
        let half = prepared.last_state_at("ha", 0.5).unwrap();
        let full = prepared.last_state_at("ha", 1.0).unwrap();
        assert_ne!(half.data, full.data);
        assert_eq!(prepared.last_state("ha").unwrap().data, half.data);
        let stages: Vec<StackStretchRequest> =
            serde_json::from_value(serde_json::json!([{ "model": { "type": "layered" } }]))
                .unwrap();
        let stretches = BTreeMap::from([(StackColorRole::Ha, stages.clone())]);
        let added = stretch_whole_images(&mut prepared, &stretches, false, &[], &[], &|_| {});
        assert_eq!(added, ["ha@stretched"]);
        let (expected, _) = stretch_for_display(&half, &stages).unwrap();
        assert_eq!(prepared.plane("ha@stretched").unwrap().data, expected.data);
    }

    /// A picture whose document has the layered stretch: the record keeps
    /// the strength of the last background extraction, so a change to it
    /// shows the store needs preparing again.
    #[test]
    fn the_record_keeps_a_strength_the_store_baked() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let stack = StackFile::new(StackColorRole::Ha, &file).unwrap();
        let mut document = new_document("M 42", &[StackColorRole::Ha]).unwrap();
        let step = document
            .stage(StageKind::Linear)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::BACKGROUND)
            .unwrap();
        let StepKind::Operation { settings, .. } = &step.kind else {
            unreachable!()
        };
        let (id, mut settings) = (step.id, settings.clone());
        settings["strength"] = 0.5.into();
        assert!(document.set_step_settings(id, settings));
        let output = folder.path().join("picture.pgtiles");
        prepare(&[stack.stack()], &document, &output, &|_| {
            Calibration::NotAsked
        })
        .unwrap();
        let record = read_prepared_record(&output).unwrap();
        let steps = record["program"]["ha"].as_array().unwrap();
        let background = steps
            .iter()
            .find(|step| step["operation"] == op::BACKGROUND)
            .unwrap();
        assert_eq!(background["settings"]["strength"], 0.5, "{record}");
    }

    /// Continuum subtraction is made from a line and the broadband under it
    /// at the background's strength, so their records keep it; a channel it
    /// does not use leaves the strength to the canvas.
    #[test]
    fn the_record_keeps_a_strength_continuum_subtraction_used() {
        let settings = serde_json::json!({
            "background_extraction": { "config": {}, "strength": 0.5 },
            "emission": {},
        });
        let document = crate::studio::document_from_color_setup(
            "Lines",
            &settings,
            &["ha", "red", "luminance"],
        )
        .unwrap();
        let strength = |channel: &str| {
            input_program(&document, channel)[0]["settings"]
                .get("strength")
                .cloned()
        };
        assert_eq!(strength("ha"), Some(0.5.into()));
        assert_eq!(strength("red"), Some(0.5.into()));
        assert_eq!(strength("luminance"), None);
    }

    /// Prepares `stacks` without tools into `output`.
    fn prepare(
        stacks: &[PrepareStack],
        document: &Document,
        output: &Path,
        calibrate: &dyn Fn(&mut RegisteredChannels) -> Calibration,
    ) -> Result<crate::image_steps::ImageShape> {
        prepare_store(Prepare {
            stacks,
            document,
            tools: None::<&NoTools>,
            folder: &output.with_extension("sources"),
            output,
            calibrate,
            sky: None,
            report: &|_| {},
            progress: &|_, _, _| {},
            stopped: &|| false,
        })
    }

    /// A color group's tool with a shifted second pass runs it, on the
    /// group's color image shifted, and keeps the average.
    #[test]
    fn a_color_groups_shifted_pass_runs() {
        let folder = tempfile::tempdir().unwrap();
        let roles = [
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ];
        let paths: Vec<PathBuf> = roles
            .iter()
            .map(|role| {
                write_sky(
                    folder.path(),
                    &format!("{role:?}.xisf"),
                    role.label(),
                    SimilarityTransform::IDENTITY,
                )
            })
            .collect();
        let stacks: Vec<(StackColorRole, &Path)> = roles
            .iter()
            .copied()
            .zip(paths.iter().map(PathBuf::as_path))
            .collect();
        let id = uuid::Uuid::new_v4();
        let tools = Doubling::default();
        let steps = vec![LinearStep::Tool {
            step: id,
            roles: roles.to_vec(),
            label: "rgb".to_string(),
            tool: serde_json::json!({ "provider": "bxt" }),
            shifted: true,
            stars: false,
        }];
        let prepared = RegisteredChannels::prepare(
            &stacks,
            Some(&program(Some(&tools), &roles, steps)),
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .unwrap();
        let runs = tools.runs.lock().unwrap().clone();
        assert!(runs.len() >= 2, "{runs:?}");
        assert!(
            runs.iter()
                .any(|(revision, width, channels)| revision.contains(":shifted:")
                    && *width > 192
                    && *channels == 3),
            "{runs:?}"
        );
        // Both passes doubled the image, so their average is doubled too.
        let red = prepared.stacked(StackColorRole::Red).unwrap();
        let after = prepared.plane(&step_channel("red", id)).unwrap();
        for (before, after) in red.data.iter().zip(&after.data) {
            assert!((after - 2.0 * before).abs() < 1e-5, "{before} {after}");
        }
    }

    use crate::studio::step_channel;

    /// A tool that gives the reference channel an image of another size is
    /// refused with an error, not stored.
    #[test]
    fn a_tool_result_of_another_size_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let ha = write_sky(
            folder.path(),
            "ha.xisf",
            "Ha",
            SimilarityTransform::IDENTITY,
        );
        let roles = [StackColorRole::Ha];
        let tools = Doubling {
            smaller: true,
            ..Default::default()
        };
        let steps = vec![LinearStep::Tool {
            step: uuid::Uuid::new_v4(),
            roles: roles.to_vec(),
            label: "ha".to_string(),
            tool: serde_json::json!({ "provider": "nxt" }),
            shifted: false,
            stars: false,
        }];
        let error = RegisteredChannels::prepare(
            &[(roles[0], ha.as_path())],
            Some(&program(Some(&tools), &roles, steps)),
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .err()
        .expect("a smaller image is refused");
        assert!(error.to_string().contains("191 x 128"), "{error}");
    }

    /// A deconvolution of a color group deconvolves each of the group's
    /// stacks; without tools it is left to run, and the record says so.
    #[test]
    fn a_color_groups_deconvolution_runs_on_each_member() {
        let mut document = Document::new("Group");
        let config = seiza_deconvolution::DeconvolutionConfig::conservative(2.5);
        let step = StepRecord::new(StepKind::Operation {
            operation: op::DECONVOLUTION.to_string(),
            accepts: crate::image_steps::Accepts::Linear,
            settings: serde_json::to_value(config).unwrap(),
        })
        .for_band("rgb");
        let id = step.id;
        document
            .insert_step(StageKind::Linear, usize::MAX, step)
            .unwrap();
        let roles = [
            StackColorRole::Red,
            StackColorRole::Green,
            StackColorRole::Blue,
        ];
        let (steps, skipped) = linear_steps::<serde_json::Value>(&document, &roles, true).unwrap();
        let deconvolved: Vec<StackColorRole> = steps
            .iter()
            .map(|step| match step {
                LinearStep::Deconvolution { step, role, .. } if *step == id => *role,
                _ => panic!("only the deconvolution was asked for"),
            })
            .collect();
        assert_eq!(deconvolved, roles);
        assert!(skipped.is_empty());
        let (steps, skipped) = linear_steps::<serde_json::Value>(&document, &roles, false).unwrap();
        assert!(steps.is_empty());
        assert_eq!(skipped, BTreeSet::from([id]));
    }

    /// A Deconvolution step that leaves a setting out runs with the value
    /// its slider shows for the setting, and with its own for the rest.
    #[test]
    fn a_deconvolution_runs_with_the_values_its_sliders_show() {
        let mut document = Document::new("Partial");
        let partial = serde_json::json!({ "psf_fwhm_pixels": 2.5, "amount": 0.6 });
        let step = StepRecord::new(StepKind::Operation {
            operation: op::DECONVOLUTION.to_string(),
            accepts: crate::image_steps::Accepts::Linear,
            settings: partial.clone(),
        })
        .for_band("ha");
        document
            .insert_step(StageKind::Linear, usize::MAX, step)
            .unwrap();
        let (steps, _) =
            linear_steps::<serde_json::Value>(&document, &[StackColorRole::Ha], true).unwrap();
        let [LinearStep::Deconvolution { config, .. }] = steps.as_slice() else {
            panic!("one deconvolution was asked for");
        };
        let ran = serde_json::to_value(config).unwrap();
        for key in [
            "psf_fwhm_pixels",
            "iterations",
            "amount",
            "noise_fraction",
            "max_correction",
        ] {
            let shown = crate::studio::step_setting(op::DECONVOLUTION, &partial, key).unwrap();
            assert!((ran[key].as_f64().unwrap() - shown).abs() < 1e-6, "{key}");
        }
        assert_eq!((config.psf_fwhm_pixels, config.amount), (2.5, 0.6));
        assert_eq!(
            *config,
            seiza_deconvolution::DeconvolutionConfig {
                amount: 0.6,
                ..seiza_deconvolution::DeconvolutionConfig::conservative(2.5)
            }
        );
    }

    /// The tools that run nothing, given as tools, leave the tool steps to
    /// run later, as no tools do.
    #[test]
    fn no_tools_given_as_tools_leave_the_tool_steps_to_run() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let stack = StackFile::new(StackColorRole::Ha, &file).unwrap();
        let mut document = new_document("M 42", &[StackColorRole::Ha]).unwrap();
        document
            .insert_step(
                StageKind::Linear,
                0,
                tool_step(serde_json::json!({ "provider": "nxt" })).for_band("ha"),
            )
            .unwrap();
        let output = folder.path().join("picture.pgtiles");
        prepare_store(Prepare {
            stacks: &[stack.stack()],
            document: &document,
            tools: Some(&NoTools),
            folder: &output.with_extension("sources"),
            output: &output,
            calibrate: &|_| Calibration::NotAsked,
            sky: None,
            report: &|_| {},
            progress: &|_, _, _| {},
            stopped: &|| false,
        })
        .unwrap();
        let record = read_prepared_record(&output).unwrap();
        let steps = record["program"]["ha"].as_array().unwrap();
        assert!(
            steps
                .iter()
                .all(|step| step["operation"] != op::NOISE_REDUCTION),
            "{record}"
        );
    }

    /// A second set of red, green and blue, such as short exposures for
    /// the stars, gets the steps the first set has: each stack's own, and
    /// one copy of each step for the set's group and for its stars.
    #[test]
    fn a_second_set_gets_the_first_set_s_steps() {
        use StackColorRole::{Blue, Green, Ha, Oiii, Red, Sii};
        // With narrowband lines the default picture takes the stars of
        // red, green and blue: a star removal on the group, and a Star
        // stretch on its stars.
        let first = [Red, Green, Blue, Sii, Ha, Oiii];
        let both: Vec<StackColorRole> = first.iter().copied().chain([Red, Green, Blue]).collect();
        let document = new_document("NGC 7000", &both).unwrap();
        assert_eq!(
            document.channels(),
            ["red", "red.2", "green", "green.2", "blue", "blue.2", "sii", "ha", "oiii"]
        );
        let steps_for = |band: &str| {
            document
                .stages()
                .iter()
                .flat_map(|stage| &stage.steps)
                .filter(|step| step.band.as_deref() == Some(band))
                .map(|step| step.kind.name().to_string())
                .collect::<Vec<_>>()
        };
        for band in ["red", "rgb", "rgb@stars"] {
            let second = match band.split_once('@') {
                Some((stack, made)) => format!("{stack}.2@{made}"),
                None => format!("{band}.2"),
            };
            assert_eq!(steps_for(band), steps_for(&second), "{band}");
        }
        assert!(!steps_for("rgb@stars").is_empty());
        // The first set's layers are as they are with one set.
        let one = new_document("NGC 7000", &first).unwrap();
        let layers = |document: &Document| {
            document
                .stages()
                .iter()
                .flat_map(|stage| &stage.layers)
                .map(|layer| layer.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(layers(&document), layers(&one));
    }

    /// Two stacks of one channel are both inputs of the picture: the first
    /// by the channel's name and the second numbered, each with its own
    /// states, on one grid. One set of stacks still takes one stack per
    /// channel.
    #[test]
    fn two_stacks_of_one_channel_are_both_inputs() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let stack = StackFile::new(StackColorRole::Ha, &file).unwrap();
        let roles = [StackColorRole::Ha, StackColorRole::Ha];
        let document = new_document("M 42", &roles).unwrap();
        assert_eq!(document.channels(), ["ha", "ha.2"]);
        // The second stack starts with the first's own steps, and is in
        // no layer.
        let own = |band: &str| {
            document
                .stages()
                .iter()
                .flat_map(|stage| &stage.steps)
                .filter(|step| step.band.as_deref() == Some(band))
                .map(|step| step.kind.name().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(own("ha"), own("ha.2"));
        assert!(!document.to_json().contains("\"channel\":\"ha.2\""));
        let output = folder.path().join("picture.pgtiles");
        let stacks = [stack.stack(), stack.stack()];
        assert_eq!(stack_input_names(&stacks), ["ha", "ha.2"]);
        prepare(&stacks, &document, &output, &|_| Calibration::NotAsked).unwrap();
        let record = read_prepared_record(&output).unwrap();
        let program = record["program"].as_object().unwrap();
        assert!(program.contains_key("ha") && program.contains_key("ha.2"));
        let keys = record["channel_keys"].as_object().unwrap();
        assert!(keys.contains_key("ha") && keys.contains_key("ha.2"));
        assert_ne!(keys["ha"], keys["ha.2"]);
        // The store planned for these stacks is the one written.
        let store = TileStore::open(&output).unwrap();
        let planned = planned_key(&stacks, &document, false).unwrap();
        let (before, stretches) = planned.rsplit_once("|stretches:").unwrap();
        let key = store.key().strip_prefix("channels:").unwrap();
        assert!(key.starts_with(&format!("{before}|calibration:")), "{key}");
        assert!(key.ends_with(&format!("|stretches:{stretches}")), "{key}");
        // A document saved before the second stack was there gains it.
        let saved = folder.path().join("saved.json");
        std::fs::write(
            &saved,
            new_document("M 42", &[StackColorRole::Ha])
                .unwrap()
                .to_json(),
        )
        .unwrap();
        let opened = picture_document("M 42", &roles, None, Some(&saved)).unwrap();
        assert_eq!(opened.channels(), ["ha", "ha.2"]);
        let reread = Document::from_json(&std::fs::read_to_string(&saved).unwrap()).unwrap();
        assert_eq!(reread.channels(), ["ha", "ha.2"]);
        let error = RegisteredChannels::prepare(
            &[
                (StackColorRole::Ha, file.as_path()),
                (StackColorRole::Ha, file.as_path()),
            ],
            None::<&LinearProgram<'_, NoTools>>,
            None,
            &seiza_stacking::GpuOptions::cpu(),
        )
        .err()
        .expect("two stacks of one channel are refused");
        assert!(error.to_string().contains("two stacks"), "{error}");
    }

    /// A 192 x 128 stack of `filter` made on a comet at `nucleus`: the sky
    /// and stars of [`write_sky`] times `scale`, with the coma added.
    fn write_comet_stack(folder: &Path, file: &str, filter: &str, scale: f32) -> PathBuf {
        let (width, height) = (192, 128);
        let nucleus = (96.0, 64.0);
        let pixels: Vec<f32> = (0..width * height)
            .map(|at| {
                let (x, y) = ((at % width) as f64, (at / width) as f64);
                let coma = (-((x - nucleus.0).powi(2) + (y - nucleus.1).powi(2)) / 32.0).exp();
                scale * (sky(x, y) + 0.8 * coma as f32)
            })
            .collect();
        let comet = crate::stacked_comet::StackedComet::of(nucleus, []).moving(
            crate::stacked_comet::CometMotion {
                pixels_per_hour: (0.0, 0.0),
                julian_date: 2_460_960.0,
            },
        );
        let mut cards = vec![WriteHeaderCard::new(
            "FILTER",
            HeaderValue::String(filter.into()),
        )];
        cards.extend(
            comet
                .cards()
                .into_iter()
                .map(|(key, value)| WriteHeaderCard::new(&key, value)),
        );
        let path = folder.join(file);
        seiza_xisf::write_f32_image(
            &path,
            width,
            height,
            seiza_fits::F32ImageData::Mono(&pixels),
            &cards,
        )
        .expect("the stack is written");
        path
    }

    /// The stars of a set made on a comet are trails, so its colors cannot
    /// be calibrated on them. The set takes the gains measured on the
    /// first set's stacks, taken through the same filters, and its sky is
    /// levelled as the first set's is. Without them the comet set keeps the
    /// colors it was stacked with: here a red half as bright as green.
    #[test]
    fn a_comet_set_takes_the_first_set_s_color_gains() {
        use StackColorRole::{Blue, Green, Red};
        let folder = tempfile::tempdir().unwrap();
        let mut stacks = Vec::new();
        for role in [Red, Green, Blue] {
            let file = write_sky(
                folder.path(),
                &format!("{role:?}.xisf"),
                role.label(),
                SimilarityTransform::IDENTITY,
            );
            stacks.push(StackFile::new(role, &file).unwrap().stack());
        }
        // Red was recorded at half its light, which the gain of 2 that
        // calibration measures on the first set puts right.
        for (role, scale) in [(Red, 0.5), (Green, 1.0), (Blue, 1.0)] {
            let file = write_comet_stack(
                folder.path(),
                &format!("{role:?}-comet.xisf"),
                role.label(),
                scale,
            );
            stacks.push(StackFile::new(role, &file).unwrap().stack());
        }
        let roles: Vec<StackColorRole> = stacks.iter().map(|stack| stack.role).collect();
        let document = picture_document("Lemmon", &roles, Some(2), None).unwrap();
        let measured = std::cell::Cell::new(0);
        let calibrate = |channels: &mut RegisteredChannels| {
            measured.set(measured.get() + 1);
            if measured.get() > 1 {
                return Calibration::Skipped {
                    why: "the stars are trails".into(),
                };
            }
            channels.scale_channel(Red, 2.0);
            Calibration::Done {
                neutral_sky: true,
                gains: [2.0, 1.0, 1.0],
                stars: 24,
                with_spectra: 0,
                gaia_release: Default::default(),
                lines: None,
                lines_skipped: None,
                into: None,
                camera_channels: None,
            }
        };
        let output = folder.path().join("picture.pgtiles");
        prepare(&stacks, &document, &output, &calibrate).unwrap();
        assert_eq!(measured.get(), 1, "the comet set is not measured");
        // Both sets are balanced, so each set's channels may share a range.
        let record = read_prepared_record(&output).unwrap();
        assert_eq!(record["calibrated_sets"], serde_json::json!([1, 2]));

        let store = TileStore::open(&output).unwrap();
        let plane = |name: &str| {
            store
                .channel_names()
                .iter()
                .position(|other| other == name)
                .unwrap_or_else(|| panic!("no {name} in {:?}", store.channel_names()))
        };
        let level = store.level(0).unwrap();
        let shape = crate::studio::RegionReader::shape(&level);
        let whole = crate::image_steps::Region {
            x: 0,
            y: 0,
            width: shape.width,
            height: shape.height,
        };
        let read = |name: &str| level.read_planes(whole, &[plane(name)]).unwrap();
        let (red, green) = (read("red.2"), read("green.2"));
        // The coma's peak over the sky, which levelling leaves alone.
        let rise = |samples: &[f32]| {
            let mut sorted: Vec<f32> = samples.iter().copied().filter(|v| v.is_finite()).collect();
            sorted.sort_by(f32::total_cmp);
            sorted[sorted.len() - 1] - sorted[sorted.len() / 2]
        };
        let ratio = rise(&red) / rise(&green);
        assert!((ratio - 1.0).abs() < 0.05, "red over green {ratio}");
        // And the sky of red is green's.
        let median = |samples: &[f32]| {
            let mut sorted: Vec<f32> = samples.iter().copied().filter(|v| v.is_finite()).collect();
            sorted.sort_by(f32::total_cmp);
            sorted[sorted.len() / 2]
        };
        assert!(
            (median(&red) - median(&green)).abs() < 0.01 * median(&green),
            "red sky {}, green sky {}",
            median(&red),
            median(&green)
        );
    }

    /// The store's key changes with what color calibration did and with the
    /// stretches baked into it, and the record beside a store is read only
    /// when it is that store's.
    #[test]
    fn the_record_and_the_key_follow_the_store() {
        let folder = tempfile::tempdir().unwrap();
        let file = write_ha(folder.path());
        let stack = StackFile::new(StackColorRole::Ha, &file).unwrap();
        let document = new_document("M 42", &[StackColorRole::Ha]).unwrap();
        let key = |output: &Path| TileStore::open(output).unwrap().key().to_string();

        let first = folder.path().join("first.pgtiles");
        prepare(&[stack.stack()], &document, &first, &|_| {
            Calibration::NotAsked
        })
        .unwrap();
        let calibrated = folder.path().join("calibrated.pgtiles");
        prepare(&[stack.stack()], &document, &calibrated, &|_| {
            Calibration::Done {
                neutral_sky: false,
                gains: [1.1, 1.0, 0.9],
                stars: 12,
                with_spectra: 0,
                gaia_release: Default::default(),
                lines: None,
                lines_skipped: None,
                into: None,
                camera_channels: None,
            }
        })
        .unwrap();
        assert_ne!(key(&first), key(&calibrated));

        // Another stretch baked into the stretched plane.
        let mut stretched = document.clone();
        let stretch = stretched
            .stage(StageKind::Stretch)
            .steps
            .iter()
            .find(|step| step.kind.name() == op::STRETCH)
            .map(|step| step.id)
            .unwrap();
        assert!(stretched.set_step_settings(
            stretch,
            serde_json::json!({ "model": { "type": "layered", "target_background": 0.2 } })
        ));
        let other = folder.path().join("other.pgtiles");
        prepare(&[stack.stack()], &stretched, &other, &|_| {
            Calibration::NotAsked
        })
        .unwrap();
        assert_ne!(key(&first), key(&other));

        // A record beside the store it was written for is read; beside
        // another store, it is not.
        let record = read_prepared_record(&first).unwrap();
        assert_eq!(record["store_key"], key(&first));
        std::fs::copy(
            prepared_record_path(&first),
            prepared_record_path(&calibrated),
        )
        .unwrap();
        assert!(read_prepared_record(&calibrated).is_none());
        // A record from before records carried their store's key is read.
        let mut legacy = record.clone();
        legacy.as_object_mut().unwrap().remove("store_key");
        write_atomically(&prepared_record_path(&calibrated), legacy.to_string()).unwrap();
        assert!(read_prepared_record(&calibrated).is_some());
    }

    /// A write replaces the file whole and leaves no temporary file.
    #[test]
    fn a_file_is_written_whole() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("record.json");
        write_atomically(&path, "first").unwrap();
        write_atomically(&path, "second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        let files: Vec<_> = std::fs::read_dir(folder.path()).unwrap().collect();
        assert_eq!(files.len(), 1);
        // A write that cannot finish leaves no temporary file.
        assert!(write_atomically(&folder.path().join("missing").join("a.json"), "x").is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    /// A file's identity is the one it had when it was hashed from its path
    /// as text, so results kept under it are found again.
    #[test]
    fn a_files_identity_is_unchanged_for_a_unicode_path() {
        use sha2::{Digest, Sha256};
        let path = Path::new("/pictures/M 42 Hα.xisf");
        let before: String = Sha256::digest(format!("{}|{}|{}", path.display(), 1234, 5678))
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(file_identity(path, 1234, 5678), before);
    }

    /// A path that is not valid Unicode is refused with an error that says
    /// so, before a store is written for it.
    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_unicode_is_refused() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/pictures/M42_\xff.xisf"));
        let error = unicode_path(path).unwrap_err();
        assert!(error.to_string().contains("not valid Unicode"), "{error}");
        let stack = StackFile {
            role: StackColorRole::Ha,
            path: path.to_path_buf(),
            identity: file_identity(path, 1, 2),
            revision: "1-2".to_string(),
            label: "M42".to_string(),
            osc: None,
            stars: false,
            comet: false,
            fused: None,
        };
        let folder = tempfile::tempdir().unwrap();
        let sources = folder.path().join("sources");
        assert!(write_file_sources(&sources, &[stack], (4, 3)).is_err());
        assert!(!sources.exists());
    }

    /// A channel's stack fused from two files is listed by those files:
    /// Setup shows them, each with the channel, and the picture is
    /// prepared from them again.
    #[test]
    fn a_fused_stack_is_listed_by_the_files_it_was_fused_from() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = folder.path().join(name);
            std::fs::write(&path, b"stack").unwrap();
            path
        };
        let wide = StackFile::new(StackColorRole::Ha, &file("wide_Ha.fits")).unwrap();
        let narrow = StackFile::new(StackColorRole::Ha, &file("narrow_Ha.fits")).unwrap();
        let oiii = StackFile::new(StackColorRole::Oiii, &file("wide_OIII.fits")).unwrap();
        let sources = folder.path().join("sources");
        let parts = [wide.clone(), narrow.clone()];
        let fused = fused_stack_file(&parts, 1, "v1", &sources).unwrap();
        assert_eq!(fused.role, StackColorRole::Ha);
        assert_eq!(fused.label, "Fused: wide_Ha.fits, narrow_Ha.fits");
        assert!(fused.path.starts_with(&sources));
        // The same files fused the same way are the same file; another
        // order or another way of fusing are not.
        let again = fused_stack_file(&parts, 1, "v1", &sources).unwrap();
        assert_eq!(again.path, fused.path);
        for other in [
            fused_stack_file(&[narrow.clone(), wide.clone()], 1, "v1", &sources).unwrap(),
            fused_stack_file(&parts, 1, "v2", &sources).unwrap(),
        ] {
            assert_ne!(other.path, fused.path);
        }

        // One stack placed on the picture's canvas keeps its own name.
        let placed = fused_stack_file(&parts[..1], 0, "v1", &sources).unwrap();
        assert_eq!(placed.label, wide.label);

        write_file_sources(&sources, &[fused, oiii.clone()], (4, 3)).unwrap();
        assert_eq!(
            picture_files(&sources).unwrap(),
            vec![wide.path.clone(), narrow.path.clone(), oiii.path.clone()]
        );
        let roles = picture_roles(&sources);
        assert_eq!(roles.get(&wide.path), Some(&StackColorRole::Ha));
        assert_eq!(roles.get(&narrow.path), Some(&StackColorRole::Ha));
        assert_eq!(roles.get(&oiii.path), Some(&StackColorRole::Oiii));
        let fused_stacks = picture_fused_stacks(&sources);
        assert_eq!(fused_stacks.len(), 1);
        assert_eq!(fused_stacks[0].0, StackColorRole::Ha);
        assert!(fused_stacks[0].1.starts_with(&sources));
        let grids = picture_grid_files(&sources);
        assert_eq!(grids.get(&StackColorRole::Ha), Some(&narrow.path));
        assert_eq!(grids.get(&StackColorRole::Oiii), Some(&oiii.path));
        assert_eq!(picture_marks(&sources), FileMarks::default());
    }

    /// A file's channel comes from its name when its header has none.
    #[test]
    fn a_files_channel_comes_from_its_name_without_a_filter() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("NGC7000_OIII_stack.xisf");
        seiza_xisf::write_f32_image(
            &path,
            4,
            3,
            seiza_fits::F32ImageData::Mono(&[0.1; 12]),
            &[WriteHeaderCard::new(
                "IMAGETYP",
                HeaderValue::String("LIGHT".into()),
            )],
        )
        .unwrap();
        assert_eq!(channel_of_file(&path).unwrap(), StackColorRole::Oiii);
    }

    /// A 192 x 128 one-shot-color stack through `filter`, as an integrated
    /// stack: three planes and no Bayer headers. H-alpha is the sky of
    /// [`sky`] and OIII a fainter copy of it over a slope down the frame,
    /// each as an IMX571 records it, over a sky level with a little noise.
    fn write_osc(folder: &Path, file: &str, filter: Option<&str>) -> PathBuf {
        use seiza_compose::LineResponse;
        let (width, height) = (192, 128);
        let (ha, oiii) = (LineResponse::IMX571_HA, LineResponse::IMX571_OIII);
        let mut state = 0x9e37_79b9_u32;
        let mut noise = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state as f32 / u32::MAX as f32 - 0.5) * 0.002
        };
        let mut pixels = Vec::with_capacity(width * height * 3);
        for at in 0..width * height {
            let (x, y) = ((at % width) as f64, (at / width) as f64);
            let h = f64::from(sky(x, y));
            let o = 0.4 * h + 0.02 * y / height as f64;
            for (r, line) in [
                (ha.red, oiii.red),
                (ha.green, oiii.green),
                (ha.blue, oiii.blue),
            ] {
                pixels.push((0.03 + h * r + o * line) as f32 + noise());
            }
        }
        let mut cards = vec![
            WriteHeaderCard::new("IMAGETYP", HeaderValue::String("LIGHT".into())),
            WriteHeaderCard::new("OBJECT", HeaderValue::String("NGC 2238".into())),
        ];
        if let Some(filter) = filter {
            cards.push(WriteHeaderCard::new(
                "FILTER",
                HeaderValue::String(filter.into()),
            ));
        }
        let path = folder.join(file);
        seiza_xisf::write_f32_image(
            &path,
            width,
            height,
            seiza_fits::F32ImageData::RgbInterleaved(&pixels),
            &cards,
        )
        .expect("the stack is written");
        path
    }

    /// Prepares a picture from `stacks` with no tools, and returns its
    /// record and whether color calibration was asked for red, green and
    /// blue together.
    fn prepare_files(folder: &Path, stacks: &[StackFile]) -> (serde_json::Value, bool) {
        let roles: Vec<StackColorRole> = stacks.iter().map(|stack| stack.role).collect();
        let document = picture_document("NGC 2238", &roles, None, None).unwrap();
        let output = folder.join("picture.pgtiles");
        let prepare_stacks: Vec<PrepareStack> = stacks.iter().map(StackFile::stack).collect();
        let had_rgb = std::sync::atomic::AtomicBool::new(false);
        prepare_store(Prepare {
            stacks: &prepare_stacks,
            document: &document,
            tools: None::<&NoTools>,
            folder: &output.with_extension("sources"),
            output: &output,
            calibrate: &|channels| {
                let has = |name: &str| channels.names.iter().any(|own| own == name);
                if has("red") && has("green") && has("blue") {
                    had_rgb.store(true, std::sync::atomic::Ordering::Relaxed);
                    Calibration::Skipped {
                        why: "this test has no star catalog".to_string(),
                    }
                } else {
                    Calibration::NotAsked
                }
            },
            sky: None,
            report: &|_| {},
            progress: &|_, _, _| {},
            stopped: &|| false,
        })
        .unwrap();
        assert!(output.is_file());
        let record = serde_json::from_str(
            &std::fs::read_to_string(output.with_extension("prepared.json")).unwrap(),
        )
        .unwrap();
        (record, had_rgb.into_inner())
    }

    /// A stack through a dual-band filter opens as H-alpha and OIII: its
    /// mode comes from its FILTER, each channel is a stack file in the
    /// sources folder, the folder's list says where they came from, and the
    /// picture prepares as a narrowband one.
    #[test]
    fn a_dual_band_one_shot_color_stack_becomes_h_alpha_and_oiii() {
        use crate::osc::{OscMode, OscSplit};
        let folder = tempfile::tempdir().unwrap();
        let file = write_osc(folder.path(), "rosette.xisf", Some("L-eXtreme"));
        let whole = std::fs::canonicalize(&file).unwrap();
        assert_eq!(crate::osc::planes(&file).unwrap(), 3);
        let (split, filter) = default_split_of_file(&file).unwrap();
        assert_eq!(split, OscSplit::of(OscMode::HaOiii));
        assert_eq!(filter.as_deref(), Some("L-eXtreme"));

        let sources = folder.path().join("picture.sources");
        let lines = osc_stack_files(&file, &split, &sources).unwrap();
        let roles: Vec<StackColorRole> = lines.iter().map(|stack| stack.role).collect();
        assert_eq!(roles, [StackColorRole::Ha, StackColorRole::Oiii]);
        for stack in &lines {
            assert_eq!(stack.path.parent(), Some(sources.as_path()));
            assert_eq!(crate::osc::planes(&stack.path).unwrap(), 1);
            assert_eq!(channel_of_file(&stack.path).unwrap(), stack.role);
            let origin = stack.osc.as_ref().unwrap();
            assert_eq!((&origin.file, &origin.split), (&whole, &split));
        }
        // H-alpha's stars are where the stack's are, and the channel is not
        // the red plane: the OIII that red records is taken off.
        let ha = crate::image_io::open_linear_frame(&lines[0].path).unwrap();
        let stack = crate::image_io::open_linear_frame(&file).unwrap();
        assert_eq!((ha.image.width, ha.image.height), (192, 128));
        assert!(ha
            .image
            .data
            .iter()
            .zip(stack.image.data.iter().step_by(3))
            .any(|(line, red)| (line - red).abs() > 1e-4));

        // The same stack split the same way is the same files, left alone.
        let written =
            |stack: &StackFile| std::fs::metadata(&stack.path).unwrap().modified().unwrap();
        let before: Vec<_> = lines.iter().map(written).collect();
        let again = osc_stack_files(&file, &split, &sources).unwrap();
        assert_eq!(
            again
                .iter()
                .map(|stack| &stack.identity)
                .collect::<Vec<_>>(),
            lines
                .iter()
                .map(|stack| &stack.identity)
                .collect::<Vec<_>>()
        );
        assert_eq!(again.iter().map(written).collect::<Vec<_>>(), before);
        // Another mode is other files, of other identities.
        let rgb = osc_stack_files(&file, &OscSplit::of(OscMode::Rgb), &sources).unwrap();
        assert_eq!(rgb.len(), 3);
        assert!(rgb
            .iter()
            .all(|channel| lines.iter().all(|line| line.identity != channel.identity)));

        // The sources folder lists the channels and the stack they are of.
        write_file_sources(&sources, &lines, (192, 128)).unwrap();
        assert_eq!(
            osc_origins(&sources),
            [OscOrigin {
                file: whole.clone(),
                filter: Some("L-eXtreme".to_string()),
                split: split.clone(),
            }]
        );
        assert_eq!(picture_files(&sources), Some(vec![whole]));
        let listed = stacks_of_sources(&sources).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|stack| (stack.role, &stack.path))
                .collect::<Vec<_>>(),
            lines
                .iter()
                .map(|stack| (stack.role, &stack.path))
                .collect::<Vec<_>>()
        );

        let (record, had_rgb) = prepare_files(folder.path(), &lines);
        assert!(!had_rgb);
        assert!(record["program"]["ha"].is_array(), "{record}");
        assert!(record["program"]["oiii"].is_array(), "{record}");
        let document = picture_document("NGC 2238", &roles, None, None).unwrap();
        let recipes: Vec<&str> = crate::studio::recipes_for(&document.channels())
            .iter()
            .map(|recipe| recipe.name)
            .collect();
        assert!(recipes.contains(&"Narrowband"), "{recipes:?}");
        assert!(!recipes.contains(&"RGB"), "{recipes:?}");
    }

    /// A new picture of red, green and blue with the three lines starts as
    /// the SHO nebula with the stars of red, green and blue over it, as the
    /// recipe does when a person chooses it. Without the lines it starts as
    /// before.
    #[test]
    fn a_new_picture_of_color_and_lines_starts_as_narrowband_with_rgb_stars() {
        use crate::studio::LayerSource;
        use StackColorRole::{Blue, Green, Ha, Oiii, Red, Sii};
        let shown = |document: &Document| -> Vec<String> {
            document
                .layers()
                .iter()
                .filter_map(|layer| match &layer.source {
                    LayerSource::Band { band } => Some(band.clone()),
                    _ => None,
                })
                .collect()
        };
        let both = new_document("NGC 7000", &[Red, Green, Blue, Sii, Ha, Oiii]).unwrap();
        assert_eq!(both.recipe.as_deref(), Some("Narrowband with RGB stars"));
        let layers = shown(&both);
        for band in [
            "sii",
            "ha",
            "oiii",
            "red@stars",
            "green@stars",
            "blue@stars",
        ] {
            assert!(
                layers.iter().any(|shown| shown == band),
                "{band}: {layers:?}"
            );
        }
        // The broadband inputs are shown only as stars.
        assert!(!layers.iter().any(|band| band == "red"), "{layers:?}");
        // Every input still starts with the Layered, HDR stretch.
        let stretches = both
            .stage(crate::studio::StageKind::Stretch)
            .steps
            .iter()
            .filter(|step| step.kind.name() == crate::studio::flow_operations::STRETCH)
            .count();
        assert!(stretches >= 6, "{stretches}");

        let color = new_document("M 31", &[Red, Green, Blue]).unwrap();
        assert_eq!(color.recipe, None);
        assert_eq!(shown(&color), ["blue", "green", "red"]);
        let lines = new_document("NGC 2238", &[Sii, Ha, Oiii]).unwrap();
        assert_eq!(lines.recipe, None);
    }

    /// A stack with no dual-band filter opens as red, green and blue, the
    /// planes as they are, and its colors are calibrated as three mono
    /// stacks' are.
    #[test]
    fn a_broadband_one_shot_color_stack_becomes_red_green_and_blue() {
        use crate::osc::{OscMode, OscSplit};
        let folder = tempfile::tempdir().unwrap();
        // No FILTER header: the mode comes from the file's name.
        let file = write_osc(folder.path(), "M45_NoFilter_RGB.xisf", None);
        let (split, filter) = default_split_of_file(&file).unwrap();
        assert_eq!((split.clone(), filter), (OscSplit::of(OscMode::Rgb), None));
        let named = write_osc(folder.path(), "M101_L-Extreme_master.xisf", None);
        assert_eq!(
            default_split_of_file(&named).unwrap().0,
            OscSplit::of(OscMode::HaOiii)
        );

        let sources = folder.path().join("picture.sources");
        let planes = osc_stack_files(&file, &split, &sources).unwrap();
        let roles: Vec<StackColorRole> = planes.iter().map(|stack| stack.role).collect();
        assert_eq!(
            roles,
            [
                StackColorRole::Red,
                StackColorRole::Green,
                StackColorRole::Blue
            ]
        );
        let stack = crate::image_io::open_linear_frame(&file).unwrap();
        for (at, channel) in planes.iter().enumerate() {
            let frame = crate::image_io::open_linear_frame(&channel.path).unwrap();
            assert!(frame
                .image
                .data
                .iter()
                .zip(stack.image.data.iter().skip(at).step_by(3))
                .all(|(channel, plane)| channel == plane));
        }
        let (record, had_rgb) = prepare_files(folder.path(), &planes);
        assert!(had_rgb);
        assert_eq!(record["calibration"]["status"], "skipped", "{record}");
        let document = picture_document("M 45", &roles, None, None).unwrap();
        let recipes: Vec<&str> = crate::studio::recipes_for(&document.channels())
            .iter()
            .map(|recipe| recipe.name)
            .collect();
        assert!(recipes.contains(&"RGB"), "{recipes:?}");
        assert!(recipes.contains(&"RGB with RGB stars"), "{recipes:?}");

        // A mono stack is not split.
        let mono = write_ha(folder.path());
        assert!(osc_stack_files(&mono, &split, &sources).is_err());
        // A picture of mono files lists no one-shot-color stack.
        let other = folder.path().join("other.sources");
        let ha = StackFile::new(StackColorRole::Ha, &mono).unwrap();
        write_file_sources(&other, std::slice::from_ref(&ha), (192, 128)).unwrap();
        assert!(osc_origins(&other).is_empty());
        assert_eq!(picture_files(&other), Some(vec![ha.path.clone()]));
    }
}
