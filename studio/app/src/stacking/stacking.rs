//! A picture from light frames: Studio stacks them itself.
//!
//! A person chooses the folders with a target's light frames and its
//! calibration frames. Studio reads every frame's header, sorts the frames
//! into lights, bias, darks, dark flats and flats, matches the calibration
//! frames to the lights, builds the masters and stacks each filter's lights,
//! all with the code PSF Guard's server stacks with
//! ([`psf_stacking::workspace`]). The stacks then open as a picture the way
//! stack files do.
//!
//! The picture remembers the folders. Its stacking workspace is a folder
//! beside its store, `NAME.stacking`, with the folders chosen, an index of
//! the frames, the masters, the stacks and their checkpoints. **Update
//! stacks**, in Setup, reads the folders again, adds new frames to the
//! stacks they belong to, and prepares the picture again with its edits
//! kept.

use super::page::{unavailable, ListRow, Page, RowLook, SettingRow, Table, TableColumn, TableRow};
use super::panes::{QUIET, TEXT, WARNING};
use super::widgets::{column, Panel};
use super::Studio;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, PathPromptOptions, SharedString};
use psf_stacking::calibration::CalibrationMode;
use psf_stacking::concurrency::Stop;
use psf_stacking::workspace::{
    display_target, mosaic_name, CalibrationCounts, ChannelSummary, FilterCorrection, FilterPlan,
    FilterResult, InputsSeen, Progress, Request, RunOptions, SolvedPanels, StackingChoices,
    TargetSummary, Workspace, NO_FILTER,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The file in a stacking workspace that records how its last run went.
const OUTCOME_FILE: &str = "outcome.json";

/// The file in a stacking workspace that records a run that did not
/// finish: why, and when. A run that finishes removes it.
const FAILURE_FILE: &str = "failure.json";

/// A look at the folders of the picture whose store is `store`, on a
/// thread of its own, for whether their frame files changed since the
/// picture's last run. No header is read.
struct FolderCheck {
    store: PathBuf,
    seen: Arc<Mutex<Option<InputsSeen>>>,
    stop: Stop,
}

/// The stacking workspace of the picture whose store is `store`.
pub(super) fn workspace_folder(store: &Path) -> PathBuf {
    psf_studio_core::workspace::stacking_folder(store)
}

/// Whether the picture whose store is `store` was stacked by Studio.
pub(super) fn is_stacked_here(store: &Path) -> bool {
    Workspace::at(workspace_folder(store)).request().is_some()
}

/// What the scan of the chosen folders found.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Found {
    /// The targets, each filter with the lights the calibration frames
    /// match.
    pub targets: Vec<TargetSummary>,
    /// The light frames and the calibration frames in each chosen folder
    /// or file, in the order they were chosen.
    pub inputs: Vec<(usize, usize)>,
    correctable: Vec<BTreeMap<String, usize>>,
    solved: Option<Arc<SolvedPanels>>,
    unsolved: Vec<PathBuf>,
    /// Why the calibration frames could not be matched to the lights.
    pub unmatched: Option<String>,
    pub calibration: CalibrationCounts,
    /// Frame files whose header could not be read.
    pub unreadable: usize,
    /// Frame files that are neither lights nor calibration frames.
    pub other: usize,
    /// Frame files in folders named for rejects, which are not read.
    pub set_aside: usize,
    /// Whether the lights are stacked images: the folders have no light
    /// frames.
    pub stacked_lights: bool,
    /// The stacked images among `other`, left out because the folders
    /// also have light frames.
    pub stacks_set_aside: usize,
}

/// What Studio does with folders of stacked images and no light frames,
/// for the start page.
pub(super) const STACKED_LIGHTS: &str = "These folders have stacked images and no light frames, so Studio stacks the stacked images as they are: no calibration frames are applied, and frame selection does not judge them. To join the panels of a mosaic, click Mosaic beside Picture of.";

/// The frame files a scan left out, a sentence for each reason.
pub(super) fn left_out(found: &Found) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(first) = found.unsolved.first() {
        notes.push(format!(
            "Studio could not solve {} and left them out. First file: {}. Check the star catalog in Setup or choose Header name.",
            count(found.unsolved.len(), "light", "lights"),
            first.display()
        ));
    }
    if found.unreadable > 0 {
        notes.push(format!(
            "{} could not be read and {} left out.",
            count(found.unreadable, "file", "files"),
            if found.unreadable == 1 { "is" } else { "are" }
        ));
    }
    if found.set_aside > 0 {
        notes.push(format!(
            "Left out {} in reject folders. Add a reject folder itself to stack its frames.",
            count(found.set_aside, "frame", "frames")
        ));
    }
    if found.stacks_set_aside > 0 {
        notes.push(format!(
            "Left out {}: these folders also have light frames. To make a picture from stacked images, add only them.",
            count(found.stacks_set_aside, "stacked image", "stacked images")
        ));
    }
    let other = found.other.saturating_sub(found.stacks_set_aside);
    if other > 0 {
        notes.push(format!(
            "Left out {}: not light or calibration frames.",
            count(other, "file", "files")
        ));
    }
    notes
}

/// A scan of the chosen folders, on a thread of its own.
struct Scanning {
    /// Headers read, of how many.
    read: (usize, usize),
    solving: Option<(usize, usize)>,
    found: Option<Found>,
}

/// A filter's row on the page of a stacking run.
#[derive(Clone, Debug, PartialEq)]
struct FilterStep {
    plan: FilterPlan,
    /// What the run is doing to the filter's stack. Empty until the run
    /// starts on the filter.
    doing: String,
    /// How the work on the filter's stack ended, once it has.
    result: Option<FilterResult>,
}

impl FilterStep {
    /// The row's progress cell, and whether the run is working on the
    /// filter now. `run_ended` is whether the run has ended: it then
    /// works on no filter, and a filter without a stack was not started
    /// or not finished.
    fn progress(&self, run_ended: bool) -> (String, bool) {
        match &self.result {
            Some(FilterResult::Built { accepted, frames }) => (
                format!(
                    "Stacked {accepted} of {}",
                    count(*frames, "frame", "frames")
                ),
                false,
            ),
            Some(FilterResult::UpToDate { accepted, frames }) => (
                format!(
                    "Up to date: {accepted} of {}",
                    count(*frames, "frame", "frames")
                ),
                false,
            ),
            Some(FilterResult::Failed(why)) => (format!("Not stacked: {why}"), false),
            None if run_ended && self.doing.is_empty() => ("Not started".to_string(), false),
            None if run_ended => ("Not finished".to_string(), false),
            None if self.doing.is_empty() => ("Waiting".to_string(), false),
            None => (capitalized(&self.doing), true),
        }
    }
}

/// How far a stacking run has got. The run's thread writes it, and the
/// run's page and Setup read it.
#[derive(Clone, Debug, Default, PartialEq)]
struct RunSteps {
    /// What the run is doing before it stacks the filters: it reads the
    /// frame headers and sorts the calibration frames.
    reading: String,
    /// The filters the run stacks, once it has sorted the frames.
    filters: Option<Vec<FilterStep>>,
    /// The stacks are built, and the picture is being prepared from them.
    preparing: bool,
    /// How the run ended, once it has.
    ended: Option<Result<(), String>>,
    /// How many times the run reported, so the window is drawn again.
    reports: usize,
}

impl RunSteps {
    fn hear(&mut self, report: Progress) {
        self.reports += 1;
        match report {
            Progress::Reading(sentence) => self.reading = sentence,
            Progress::Filters(filters) => {
                self.filters = Some(
                    filters
                        .into_iter()
                        .map(|plan| FilterStep {
                            plan,
                            doing: String::new(),
                            result: None,
                        })
                        .collect(),
                );
            }
            Progress::Filter { filter, doing } => {
                if let Some(step) = self.step(&filter) {
                    step.doing = doing;
                }
            }
            Progress::Ended { filter, result } => {
                if let Some(step) = self.step(&filter) {
                    step.result = Some(result);
                }
            }
        }
    }

    fn step(&mut self, filter: &str) -> Option<&mut FilterStep> {
        self.filters
            .as_mut()?
            .iter_mut()
            .find(|step| step.plan.filter == filter)
    }
}

/// A stacking run, as its page shows it.
struct StackingRun {
    request: Request,
    steps: Arc<Mutex<RunSteps>>,
    /// The run makes a new picture and was started on the start page. Its
    /// page covers the start page until the picture opens.
    from_start: bool,
}

/// The start page's state for a picture from light frames.
#[derive(Default)]
pub struct Stacking {
    /// The stacking run under way, or the one from the start page that
    /// did not finish.
    run: Option<StackingRun>,
    /// The folders and files a person chose.
    inputs: Vec<PathBuf>,
    corrections: Vec<FilterCorrection>,
    solve: bool,
    editing_filters: bool,
    scan: Option<(Arc<Mutex<Scanning>>, Stop)>,
    /// The target a person chose among those the scan found. Without one,
    /// the target with the most frames is stacked.
    target: Option<String>,
    /// The targets a person chose as the panels of one mosaic. `None`
    /// stacks one target.
    panels: Option<Vec<String>>,
    /// The chosen target's filters a person left out
    /// ([`Request::leave_out`]).
    leave_out: Vec<String>,
    /// How the lights are calibrated.
    calibration: CalibrationMode,
    /// How the new picture's lights are stacked.
    pub(super) stack_with: StackingChoices,
    /// How many times a person changed a choice above, so the window is
    /// drawn again when the control socket changes one.
    choices: usize,
    /// How the last run of each picture's workspace went, read from its
    /// folder for Setup.
    outcome: Option<(PathBuf, Option<serde_json::Value>)>,
    /// How many times `outcome` was read, so the window is drawn again
    /// when a run replaces it.
    outcome_reads: usize,
    /// A run was started since `outcome` was read: it is read again when
    /// the run ends.
    outcome_stale: bool,
    /// The run that did not finish, when the open picture's last one did
    /// not, read with `outcome`.
    failure: Option<serde_json::Value>,
    /// The look at the open picture's folders that Setup shows.
    check: Option<FolderCheck>,
}

/// A total exposure in hours and minutes, or minutes and seconds.
pub(super) fn exposure_words(seconds: f64) -> String {
    let seconds = seconds.round() as u64;
    let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if minutes > 0 {
        format!("{minutes} min {rest} s")
    } else {
        format!("{rest} s")
    }
}

fn count(number: usize, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

/// What a filter's lights are called in a table and in
/// [`Request::leave_out`]: the FILTER header, or [`NO_FILTER`].
pub(super) fn filter_label(channel: &ChannelSummary) -> &str {
    channel.filter.as_deref().unwrap_or(NO_FILTER)
}

/// What a run does with the lights of `target` when they are from more than
/// one telescope or camera, as sentences for the start page. Empty when the
/// stacked filters' lights are from one. `catalog` says whether the star
/// catalog, which
/// fusing plate solves with, is on this computer; it is asked only when
/// stacks are to be fused or placed on the same pixels.
pub(super) fn telescopes_note(
    target: &TargetSummary,
    request: &Request,
    catalog: impl FnOnce() -> bool,
) -> Option<String> {
    use psf_stacking::telescopes::Telescopes;
    let several: Vec<&ChannelSummary> = target
        .channels
        .iter()
        .filter(|channel| !request.leaves_out(channel) && channel.telescopes.len() > 1)
        .collect();
    let Some(first) = several.first() else {
        // Each filter's lights are from one telescope, but not the same one.
        let mut telescopes: Vec<&str> = Vec::new();
        for channel in &target.channels {
            for telescope in &channel.telescopes {
                if !request.leaves_out(channel) && !telescopes.contains(&telescope.as_str()) {
                    telescopes.push(telescope);
                }
            }
        }
        if telescopes.len() < 2 || request.stacking.telescopes == Telescopes::Together {
            return None;
        }
        let from = format!(
            "The filters have lights from {} telescopes or cameras ({}).",
            telescopes.len(),
            telescopes.join("; ")
        );
        return Some(if catalog() {
            format!("{from} Every filter's stack is placed on the same pixels.")
        } else {
            format!(
                "{from} Lining up their stacks may need the star catalog, which is not \
                 installed. Install it in Settings."
            )
        });
    };
    let filters = match several.as_slice() {
        [one] => format!("{} has", filter_label(one)),
        many => format!("{} filters have", many.len()),
    };
    let from = format!(
        "{filters} lights from {} telescopes or cameras ({})",
        first.telescopes.len(),
        first.telescopes.join("; ")
    );
    let fuses = request.stacking.telescopes == Telescopes::Fuse;
    Some(match (request.stacking.telescopes, fuses && catalog()) {
        (Telescopes::Together, _) => format!(
            "{from}. They are stacked as one stack: lights whose frames are another size \
             than the reference frame's are left out."
        ),
        (Telescopes::Fuse, true) => format!(
            "{from}. Each one's lights are stacked on their own, and the stacks are fused: \
             each counts by how sharp and how clean it is."
        ),
        (Telescopes::Fuse, false) => format!(
            "{from}. Fusing their stacks needs the star catalog, which is not installed. \
             Install it in Settings, or choose Stack together under Lights from several \
             telescopes."
        ),
    })
}

/// How many of a filter's `frames` lights have matching calibration frames
/// of one kind, for a table cell.
pub(super) fn matched_words(matched: Option<usize>, frames: usize) -> String {
    match matched {
        None => "Not known".to_string(),
        Some(0) => "None".to_string(),
        Some(all) if all >= frames => "All".to_string(),
        Some(some) => format!("{some} of {frames}"),
    }
}

/// What a calibration mode does, in a sentence for the start page.
pub(super) fn calibration_help(mode: CalibrationMode) -> &'static str {
    match mode {
        CalibrationMode::Auto => "Applies every master the frames can build. Skips a flat it cannot apply safely.",
        CalibrationMode::On => "Also applies a flat that Automatic skips. Skips a filter whose masters cannot be built.",
        CalibrationMode::Off => "Stacks the lights uncalibrated.",
    }
}

/// Show where the aggregate counts hide a panel with missing matches.
fn panel_calibration(request: &Request, targets: &[TargetSummary]) -> Vec<String> {
    let mut lines = Vec::new();
    for target in targets
        .iter()
        .filter(|t| request.panel_number(&t.name).is_some())
    {
        for channel in &target.channels {
            if request.leaves_out(channel) {
                continue;
            }
            let Some(matched) = channel.matched else {
                continue;
            };
            let missing = [
                ("bias", matched.bias),
                ("darks", matched.dark),
                ("flats", matched.flat),
            ]
            .into_iter()
            .filter(|(_, n)| *n < channel.frames)
            .map(|(kind, n)| format!("{kind} for {n} of {}", channel.frames))
            .collect::<Vec<_>>();
            if !missing.is_empty() {
                lines.push(format!(
                    "{} · {} — matched {}.",
                    display_target(&target.name),
                    filter_label(channel),
                    missing.join(", ")
                ));
            }
        }
    }
    lines
}

/// What a picture's request chose besides its folders, for Setup: a
/// mosaic's panels, the filters left out and a calibration other than
/// automatic. `None` when it chose none of them.
pub(super) fn request_line(request: &Request) -> Option<String> {
    let mut chosen = Vec::new();
    if request.solved_panels.is_some() {
        chosen.push("Grouped by solved position.".into());
    }
    for change in &request.corrections {
        chosen.push(format!(
            "{} → {} in {}.",
            change.from,
            change.to,
            change.input.display()
        ));
    }
    if request.is_mosaic() {
        chosen.push(format!(
            "Mosaic of {} panels: {}.",
            request.panels.len(),
            request.panels.join(", ")
        ));
        if let Some(anchor) = &request.anchor {
            chosen.push(format!("The canvas is laid out around {anchor}."));
        }
    }
    if !request.leave_out.is_empty() {
        chosen.push(format!("Left out: {}.", request.leave_out.join(", ")));
    }
    match request.calibration {
        CalibrationMode::Auto => {}
        CalibrationMode::On => chosen.push("Calibration: every master.".to_string()),
        CalibrationMode::Off => chosen.push("Calibration: off.".to_string()),
    }
    (!chosen.is_empty()).then(|| chosen.join(" "))
}

/// The request the start page's choices make for the scan's `found`
/// frames, and the lights it stacks as one target. With `panels`, the
/// request is a mosaic of the targets in it that the scan found; else it
/// stacks `target`, or the target with the most frames. The filters in
/// `leave_out` that the stacked lights have are left out. `None` when the
/// scan found no lights.
pub(super) fn request_of(
    inputs: &[PathBuf],
    found: &Found,
    target: Option<&str>,
    panels: Option<&[String]>,
    leave_out: &[String],
    calibration: CalibrationMode,
) -> Option<(Request, TargetSummary)> {
    let (target, panels, chosen) = match panels {
        Some(panels) => {
            // In the order the scan lists the panels' names, so the same
            // panels make the same request however they were chosen.
            let mut chosen: Vec<&TargetSummary> = found
                .targets
                .iter()
                .filter(|target| {
                    panels
                        .iter()
                        .any(|panel| panel.eq_ignore_ascii_case(&target.name))
                })
                .collect();
            chosen.sort_by_key(|target| target.name.to_lowercase());
            let names: Vec<String> = chosen.iter().map(|target| target.name.clone()).collect();
            found.targets.first()?;
            let summary = TargetSummary::of_panels(mosaic_name(&names), &chosen);
            (None, names, summary)
        }
        None => {
            let at = target
                .and_then(|wanted| {
                    found
                        .targets
                        .iter()
                        .position(|target| target.name.eq_ignore_ascii_case(wanted))
                })
                .unwrap_or(0);
            let chosen = found.targets.get(at)?;
            (Some(chosen.name.clone()), Vec::new(), chosen.clone())
        }
    };
    let request = Request {
        inputs: inputs.to_vec(),
        corrections: Vec::new(),
        solved_panels: None,
        target,
        calibration,
        leave_out: chosen
            .channels
            .iter()
            .map(filter_label)
            .filter(|label| {
                leave_out
                    .iter()
                    .any(|left_out| left_out.eq_ignore_ascii_case(label))
            })
            .map(str::to_string)
            .collect(),
        panels,
        // The run chooses the panel the canvas is laid out around.
        anchor: None,
        stacking: StackingChoices::default(),
    };
    Some((request, chosen))
}

/// The targets a mosaic starts with when a person chooses one: those
/// named as panels, such as `M31 Panel 2`, or every target when none is.
fn likely_panels(targets: &[TargetSummary]) -> Vec<String> {
    let named: Vec<String> = targets
        .iter()
        .filter(|target| target.name.to_lowercase().contains("panel"))
        .map(|target| target.name.clone())
        .collect();
    if named.len() >= 2 {
        named
    } else {
        targets.iter().map(|target| target.name.clone()).collect()
    }
}

/// The calibration frames a scan found, as a sentence.
pub(super) fn calibration_line(counts: &CalibrationCounts) -> String {
    if counts.total() == 0 {
        return "No calibration frames found: the lights are stacked uncalibrated.".to_string();
    }
    let kinds: Vec<String> = [
        (counts.bias, "bias frame", "bias frames"),
        (counts.dark, "dark", "darks"),
        (counts.dark_flat, "dark flat", "dark flats"),
        (counts.flat, "flat", "flats"),
    ]
    .into_iter()
    .filter(|(number, _, _)| *number > 0)
    .map(|(number, one, many)| count(number, one, many))
    .collect();
    format!("Found {}.", kinds.join(", "))
}

/// The name of the picture stacked from `request`: the target, and a few
/// characters that tell this choice of folders, and of filters left out,
/// from another.
pub(super) fn picture_name(request: &Request) -> String {
    use sha2::{Digest, Sha256};
    let mut inputs: Vec<PathBuf> = request
        .inputs
        .iter()
        .map(|input| std::fs::canonicalize(input).unwrap_or_else(|_| input.clone()))
        .collect();
    inputs.sort();
    let mut hash = Sha256::new();
    for input in &inputs {
        hash.update(input.to_string_lossy().as_bytes());
        hash.update([0]);
    }
    let target = request.target.as_deref().map(str::trim).unwrap_or_default();
    hash.update(target.to_lowercase().as_bytes());
    // A mosaic of other panels is another picture.
    let mut panels: Vec<String> = request
        .panels
        .iter()
        .map(|panel| panel.trim().to_lowercase())
        .collect();
    panels.sort();
    for panel in &panels {
        hash.update([1]);
        hash.update(panel.as_bytes());
    }
    // A picture without one of the target's filters has other inputs.
    let mut left_out: Vec<String> = request
        .leave_out
        .iter()
        .map(|filter| filter.trim().to_lowercase())
        .collect();
    left_out.sort();
    left_out.dedup();
    for filter in &left_out {
        hash.update([0]);
        hash.update(filter.as_bytes());
    }
    if request.solved_panels.is_some() {
        hash.update(b"\0solved-panels");
    }
    for change in &request.corrections {
        hash.update([2]);
        hash.update(change.input.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(change.from.as_bytes());
        hash.update([0]);
        hash.update(change.to.as_bytes());
    }
    let identity: String = hash
        .finalize()
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mosaic = mosaic_name(&request.panels);
    let stem = match target {
        "" if request.is_mosaic() => mosaic.as_str(),
        "" => "stack",
        target => target,
    };
    format!("{stem}-{identity}")
}

/// Stacks `request` in the workspace at `root`, then prepares the picture
/// from the stacks. A run that changes no stack leaves a picture that is
/// already prepared as it is. `run` shows what is being done, and stops the
/// work when a person asks.
/// Whether a run ended because a person stopped it: while it stacked, or
/// while it prepared the picture.
fn was_stopped(error: &str) -> bool {
    error == psf_stacking::workspace::STOPPED || error == psf_studio_core::tools::host::STOPPED
}

/// Where a stacking run works: the workspace folder, and the store and
/// document it prepares.
#[derive(Clone, Copy)]
struct StackingPaths<'a> {
    root: &'a Path,
    store: &'a Path,
    document: &'a Path,
}

fn stack_and_prepare(
    host: &psf_studio_core::tools::host::LocalHost,
    request: &Request,
    options: RunOptions,
    paths: StackingPaths<'_>,
    run: &Arc<Mutex<super::tools::Run>>,
    steps: &Arc<Mutex<RunSteps>>,
) -> Result<(), String> {
    let done = stack_and_prepare_once(host, request, options, paths, run, steps);
    steps.lock().expect("stacking steps").ended = Some(done.clone());
    // Setup shows a run that did not finish until one does. A run a
    // person stopped is not a failure.
    let root = paths.root;
    let failure = root.join(FAILURE_FILE);
    match &done {
        Err(error) if !was_stopped(error) && root.is_dir() => {
            let finished_at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs() as i64);
            let _ = psf_studio_core::tools::write_json_atomic(
                &failure,
                &serde_json::json!({ "error": error, "finished_at": finished_at }),
            );
        }
        Err(_) => {}
        Ok(()) => {
            let _ = std::fs::remove_file(&failure);
        }
    }
    done
}

fn stack_and_prepare_once(
    host: &psf_studio_core::tools::host::LocalHost,
    request: &Request,
    options: RunOptions,
    paths: StackingPaths<'_>,
    run: &Arc<Mutex<super::tools::Run>>,
    steps: &Arc<Mutex<RunSteps>>,
) -> Result<(), String> {
    let StackingPaths {
        root,
        store,
        document,
    } = paths;
    let stop = Stop::new();
    let ended = std::sync::atomic::AtomicBool::new(false);
    let outcome = std::thread::scope(|scope| {
        // Stop reaches the stacking through its own flag.
        scope.spawn(|| {
            while !ended.load(std::sync::atomic::Ordering::Relaxed) {
                if super::tools::is_stopped(run) {
                    stop.request();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        let outcome = Workspace::at(root).run(request, options, &stop, &mut |report| {
            if let Some(line) = report.sentence() {
                super::tools::set_line(run, &line);
            }
            steps.lock().expect("stacking steps").hear(report);
        });
        ended.store(true, std::sync::atomic::Ordering::Relaxed);
        outcome
    })?;
    psf_studio_core::tools::write_json_atomic(&root.join(OUTCOME_FILE), &outcome)?;
    if !outcome.changed() && store.is_file() && document.is_file() {
        super::tools::set_line(
            run,
            "The stacks are up to date: no frames were added, removed or changed",
        );
        return Ok(());
    }
    {
        let mut steps = steps.lock().expect("stacking steps");
        steps.preparing = true;
        steps.reports += 1;
    }
    // The picture keeps the files a person added to it beside the stacks,
    // such as stars removed in another program, with what each holds.
    let sources = psf_studio_core::tools::host::sources_folder(store);
    let stacks = root.join("stacks");
    let added: Vec<PathBuf> = psf_studio_core::prepare::picture_files(&sources)
        .unwrap_or_default()
        .into_iter()
        .filter(|file| !file.starts_with(&stacks))
        .collect();
    let marks = psf_studio_core::prepare::picture_marks(&sources);
    let roles = psf_studio_core::prepare::picture_roles(&sources);
    let modes: BTreeMap<PathBuf, _> = psf_studio_core::prepare::osc_origins(&sources)
        .into_iter()
        .map(|origin| (origin.file, origin.split.mode))
        .collect();
    let mut files = outcome.stack_files();
    let has_added = !added.is_empty();
    files.extend(added);
    let splits: Vec<_> = files
        .iter()
        .map(|file| super::open::split_of_file(file, &modes))
        .collect();
    // The stack files are named for the target and a filter; the picture
    // is named for the target. Lights with no OBJECT header leave the
    // picture the title a stack file gives it.
    let title = (!outcome.target.is_empty()).then_some(outcome.target.as_str());
    let choices = super::open::FileChoices {
        splits: &splits,
        marks: &marks,
        roles: &roles,
        title,
        // The run placed its own stacks. Files a person added are lined up
        // with them.
        cover: has_added.then(|| super::fuse_files::picture_cover(&sources).unwrap_or_default()),
    };
    super::open::prepare_files(host, &files, &choices, store, document, run).map_err(|error| {
        let failed = outcome
            .failed
            .iter()
            .map(|channel| {
                format!(
                    "{}: {}",
                    channel.filter.as_deref().unwrap_or("No filter"),
                    channel.error
                )
            })
            .collect::<Vec<_>>();
        if failed.is_empty() {
            format!("{error:#}")
        } else {
            format!("{error:#}. Not stacked: {}", failed.join("; "))
        }
    })
}

impl Studio {
    /// A value that changes when the start page's stacking block does, or
    /// when Setup has read how the picture's stacks were built.
    pub(super) fn stacking_mark(&self) -> (usize, usize, bool, usize) {
        let checked = self
            .stacking
            .check
            .as_ref()
            .is_some_and(|check| check.seen.lock().expect("folder check").is_some());
        let reports = self.stacking.run.as_ref().map_or(0, |run| {
            let steps = run.steps.lock().expect("stacking steps");
            1 + steps.reports + usize::from(steps.ended.is_some())
        });
        let outcome = self.stacking.outcome_reads
            + self.stacking.choices
            + usize::from(checked)
            + self.picture_files.mark()
            + reports;
        match &self.stacking.scan {
            Some((scan, _)) => {
                let scan = scan.lock().expect("frame scan");
                (
                    scan.read.0,
                    scan.read.1,
                    scan.found.is_some(),
                    outcome + scan.solving.map_or(0, |(n, _)| n + 1),
                )
            }
            None => (0, 0, false, outcome),
        }
    }

    /// Asks which folders, or which frame files, to add to the chosen
    /// ones, then reads the headers of them all.
    pub(super) fn pick_frames(&mut self, folders: bool, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(chosen))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.add_frame_inputs(chosen);
                cx.notify();
            });
        })
        .detach();
    }

    /// Adds folders and frame files to the chosen ones and reads the
    /// headers again. An input that is already chosen is not added twice.
    pub(super) fn add_frame_inputs(&mut self, chosen: Vec<PathBuf>) {
        let mut inputs = self.stacking.inputs.clone();
        for input in chosen {
            if !inputs.contains(&input) {
                inputs.push(input);
            }
        }
        self.scan_frames(inputs);
    }

    /// Takes a folder or file off the chosen ones and reads the headers of
    /// the others again.
    pub(super) fn remove_frame_input(&mut self, input: &Path) {
        let inputs = self
            .stacking
            .inputs
            .iter()
            .filter(|chosen| chosen.as_path() != input)
            .cloned()
            .collect();
        self.scan_frames(inputs);
    }

    /// Chooses the target to stack among those the scan found. The filters
    /// left out were another target's, and are forgotten.
    pub(super) fn choose_frames_target(&mut self, target: &str) {
        self.stacking.target = Some(target.to_string());
        self.stacking.panels = None;
        self.stacking.leave_out.clear();
        self.stacking.choices += 1;
    }

    /// Chooses whether the picture is a mosaic of several of the targets
    /// the scan found, or of one target. A mosaic starts with the targets
    /// named as panels.
    pub(super) fn choose_frames_mosaic(&mut self, mosaic: bool) {
        if mosaic == self.stacking.panels.is_some() {
            return;
        }
        self.stacking.panels = mosaic.then(|| {
            let found = self
                .stacking
                .scan
                .as_ref()
                .and_then(|(scan, _)| scan.lock().expect("frame scan").found.clone());
            found.map_or_else(Vec::new, |found| likely_panels(&found.targets))
        });
        self.stacking.leave_out.clear();
        self.stacking.choices += 1;
    }

    /// Makes exactly `panels` the panels of the mosaic.
    pub(super) fn choose_frames_panels(&mut self, panels: Vec<String>) {
        self.stacking.panels = Some(panels);
        self.stacking.leave_out.clear();
        self.stacking.choices += 1;
    }

    /// Adds the target `panel` to the mosaic, or takes it out.
    pub(super) fn toggle_frames_panel(&mut self, panel: &str) {
        let panels = self.stacking.panels.get_or_insert_with(Vec::new);
        match panels
            .iter()
            .position(|known| known.eq_ignore_ascii_case(panel))
        {
            Some(at) => {
                panels.remove(at);
            }
            None => panels.push(panel.to_string()),
        }
        self.stacking.choices += 1;
    }

    /// Leaves the filter `label` of the chosen target out of the picture,
    /// or puts it back.
    pub(super) fn leave_filter_out(&mut self, label: &str, out: bool) {
        self.stacking
            .leave_out
            .retain(|left_out| !left_out.eq_ignore_ascii_case(label));
        if out {
            self.stacking.leave_out.push(label.to_string());
        }
        self.stacking.choices += 1;
    }

    /// Leaves `filters` out of the picture and stacks every other filter.
    /// A name the chosen target does not have changes nothing, so the
    /// names can be given before the frames are read.
    pub(super) fn leave_filters_out(&mut self, filters: Vec<String>) {
        self.stacking.leave_out = filters;
        self.stacking.choices += 1;
    }

    /// Chooses how the lights are calibrated.
    pub(super) fn choose_frames_calibration(&mut self, mode: CalibrationMode) {
        self.stacking.calibration = mode;
        self.stacking.choices += 1;
    }

    /// Chooses how the new picture's lights are stacked.
    pub(super) fn choose_frames_stacking(&mut self, choices: StackingChoices) {
        self.stacking.stack_with = choices;
        self.stacking.choices += 1;
    }

    /// The request the start page's choices make for the scan's `found`
    /// frames, and the lights it stacks as one target.
    fn chosen_request(&self, found: &Found) -> Option<(Request, TargetSummary)> {
        request_of(
            &self.stacking.inputs,
            found,
            self.stacking.target.as_deref(),
            self.stacking.panels.as_deref(),
            &self.stacking.leave_out,
            self.stacking.calibration,
        )
        .map(|(request, target)| {
            (
                Request {
                    corrections: self.stacking.corrections.clone(),
                    solved_panels: found.solved.as_deref().cloned(),
                    stacking: self.stacking.stack_with,
                    ..request
                },
                target,
            )
        })
    }

    /// The request the start page's choices make, once the scan has found
    /// lights.
    pub(super) fn frames_request(&self) -> Option<Request> {
        let (scan, _) = self.stacking.scan.as_ref()?;
        let scan = scan.lock().expect("frame scan");
        self.chosen_request(scan.found.as_ref()?)
            .map(|(request, _)| request)
    }

    /// Reads the headers of the frames in `inputs` on a thread of its own,
    /// and matches the calibration frames to the lights. The start page
    /// shows what is found. A scan under way is stopped.
    pub(super) fn scan_frames(&mut self, inputs: Vec<PathBuf>) {
        let mut solved = self.stacking.solve.then(|| {
            self.stacking
                .scan
                .as_ref()
                .and_then(|(scan, _)| {
                    scan.lock()
                        .expect("frame scan")
                        .found
                        .as_ref()?
                        .solved
                        .clone()
                })
                .unwrap_or_default()
        });
        let catalogs = super::settings::solve_folder();
        self.stacking
            .corrections
            .retain(|change| inputs.contains(&change.input));
        let corrections = self.stacking.corrections.clone();
        if let Some((_, stop)) = self.stacking.scan.take() {
            stop.request();
        }
        self.stacking.inputs = inputs.clone();
        self.stacking.choices += 1;
        if inputs.is_empty() {
            self.stacking.solve = false;
            self.stacking.panels = None;
            self.stacking.editing_filters = false;
            return;
        }
        let scanning = Arc::new(Mutex::new(Scanning {
            read: (0, 0),
            solving: None,
            found: None,
        }));
        let stop = Stop::new();
        self.stacking.scan = Some((scanning.clone(), stop.clone()));
        std::thread::spawn(move || {
            let mut scan = psf_stacking::workspace::scan(&inputs, &stop, &mut |read, total| {
                scanning.lock().expect("frame scan").read = (read, total);
            });
            if stop.requested() {
                return;
            }
            let correctable = (0..inputs.len()).map(|i| scan.correctable(i)).collect();
            if scan.stacked_lights {
                solved = None;
            }
            let unsolved = if let Some(grouping) = &mut solved {
                scan.solve_panels(
                    Arc::make_mut(grouping),
                    catalogs.as_deref(),
                    &stop,
                    |done, total| {
                        scanning.lock().expect("frame scan").solving = Some((done, total));
                    },
                )
            } else {
                Vec::new()
            };
            if scan
                .correct_filters(&inputs, &corrections, None, &stop)
                .is_err()
                || stop.requested()
            {
                return;
            }
            let mut targets = scan.targets();
            let unmatched = scan
                .match_calibration(&mut targets)
                .err()
                .map(|error| format!("{error:#}"));
            if stop.requested() {
                return;
            }
            scanning.lock().expect("frame scan").found = Some(Found {
                targets,
                correctable,
                solved,
                unsolved,
                inputs: (0..inputs.len())
                    .map(|input| scan.frames_in(input))
                    .collect(),
                unmatched,
                calibration: scan.calibration_counts(),
                unreadable: scan.unreadable.len(),
                other: scan.other,
                set_aside: scan.set_aside,
                stacked_lights: scan.stacked_lights,
                stacks_set_aside: scan.stacks_set_aside,
            });
        });
    }

    /// Stacks `request`'s frames and opens the stacks as a picture. The
    /// same folders and target are the same picture: stacking them again
    /// updates its stacks and keeps its edits. Returns whether the run
    /// started.
    pub(super) fn stack_frames(&mut self, request: Request) -> bool {
        if request.inputs.is_empty() {
            return false;
        }
        let folder = super::open::pictures_folder();
        let name = super::open::file_name(&picture_name(&request));
        let store = folder.join(format!("{name}.pgtiles"));
        let document = folder.join(format!("{name}.json"));
        let from_start = self.start_shown();
        let options = RunOptions {
            catalogs: super::settings::solve_folder(),
            ..RunOptions::default()
        };
        self.start_stacking(request, options, store, document, from_start)
    }

    /// Reads the open picture's folders again, adds the new frames to its
    /// stacks and prepares the picture again. With `fresh`, every frame is
    /// stacked again. Returns whether the run started; a picture that was
    /// not stacked here starts none.
    pub(super) fn update_stacks(&mut self, fresh: bool) -> bool {
        let (Some(store), Some(document)) = (
            self.store_path().map(Path::to_path_buf),
            self.document_path().map(Path::to_path_buf),
        ) else {
            self.say("Not updated: no picture is open");
            return false;
        };
        let Some(request) = Workspace::at(workspace_folder(&store)).request() else {
            self.say("Not updated: this picture was not stacked from light frames in Studio");
            return false;
        };
        // The run prepares the picture from its document's file.
        if let Err(error) = self.save_document_now() {
            self.say(&format!(
                "Not updated: the document could not be saved ({error})"
            ));
            return false;
        }
        let options = RunOptions {
            fresh,
            catalogs: super::settings::solve_folder(),
            ..RunOptions::default()
        };
        self.start_stacking(request, options, store, document, false)
    }

    fn start_stacking(
        &mut self,
        request: Request,
        options: RunOptions,
        store: PathBuf,
        document: PathBuf,
        from_start: bool,
    ) -> bool {
        let root = workspace_folder(&store);
        let host = self.tool_host();
        let opens = Some((store.clone(), document.clone()));
        let steps = Arc::new(Mutex::new(RunSteps::default()));
        let (asked, heard) = (request.clone(), steps.clone());
        let started = self.start_job(opens, move |run| {
            stack_and_prepare(
                &host,
                &request,
                options,
                StackingPaths {
                    root: &root,
                    store: &store,
                    document: &document,
                },
                run,
                &heard,
            )
        });
        if started {
            self.stacking.outcome_stale = true;
            self.stacking.run = Some(StackingRun {
                request: asked,
                steps,
                from_start,
            });
        }
        started
    }

    /// Takes the page of a stacking run that did not finish off the start
    /// page, so the choices show again.
    pub(super) fn leave_stacking_run(&mut self) {
        if !self.is_running() {
            self.stacking.run = None;
        }
    }

    /// Stacks the folders of the run that did not finish again.
    pub(super) fn stack_again(&mut self) {
        if let Some(run) = self.stacking.run.as_ref().filter(|_| !self.is_running()) {
            let request = run.request.clone();
            self.stack_frames(request);
        }
    }

    /// Forgets a stacking run once it has ended. A run from the start
    /// page that did not finish stays, so its page shows why, unless a
    /// person stopped it.
    fn follow_stacking_run(&mut self) {
        let Some(run) = &self.stacking.run else {
            return;
        };
        if self.is_running() {
            return;
        }
        let mut steps = run.steps.lock().expect("stacking steps");
        // A run whose thread ended without a result stopped unexpectedly.
        let ended = steps
            .ended
            .get_or_insert_with(|| Err("The run stopped unexpectedly".to_string()));
        // The page of a run from the start page stays while its picture
        // opens, and stays to show why a run did not finish.
        let stays = run.from_start
            && match ended {
                Ok(()) => self.start_shown() && self.store_opening.is_some(),
                Err(error) => !was_stopped(error),
            };
        // A run that updated the picture already open opens no picture, so
        // nothing else takes the start page away.
        let made = run.from_start && ended.is_ok();
        drop(steps);
        if !stays {
            self.stacking.run = None;
            if made && self.start_shown() && self.has_picture() {
                self.show_start(false);
            }
        }
    }

    /// Changes the folders the open picture is stacked from: adds `add`
    /// and takes `remove` off. Nothing is stacked until a person asks.
    /// Returns why the folders were not changed, when they were not.
    pub(super) fn change_stacking_folders(
        &mut self,
        add: Vec<PathBuf>,
        remove: &[PathBuf],
    ) -> Result<(), String> {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return Err("Not changed: no picture is open".to_string());
        };
        let workspace = Workspace::at(workspace_folder(&store));
        let Some(mut request) = workspace.request() else {
            return Err(
                "Not changed: this picture was not stacked from light frames in Studio".to_string(),
            );
        };
        if self.is_running() {
            return Err("Not changed: wait for the run under way to end".to_string());
        }
        request.inputs.retain(|input| !remove.contains(input));
        request
            .corrections
            .retain(|change| request.inputs.contains(&change.input));
        for input in add {
            if !request.inputs.contains(&input) {
                request.inputs.push(input);
            }
        }
        if request.inputs.is_empty() {
            return Err(
                "Not changed: a picture is stacked from at least one folder. Add the new folder first, then remove this one."
                    .to_string(),
            );
        }
        workspace
            .save_request(&request)
            .map_err(|error| format!("Not changed: {error}"))?;
        // The folders are looked at again.
        self.check_stacking_folders();
        Ok(())
    }

    /// Changes how the open picture's lights are stacked. Nothing is
    /// stacked until an update.
    pub(super) fn change_stacking_choices(
        &mut self,
        choices: StackingChoices,
    ) -> Result<(), String> {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return Err("Not changed: no picture is open".to_string());
        };
        let workspace = Workspace::at(workspace_folder(&store));
        let Some(request) = workspace.request() else {
            return Err(
                "Not changed: this picture was not stacked from light frames in Studio".to_string(),
            );
        };
        if self.is_running() {
            return Err("Not changed: wait for the run under way to end".to_string());
        }
        choices
            .validate()
            .map_err(|why| format!("Not changed: {why}"))?;
        workspace
            .save_request(&Request {
                stacking: choices,
                ..request
            })
            .map_err(|error| format!("Not changed: {error}"))?;
        self.stacking.choices += 1;
        Ok(())
    }

    /// Asks which folders, or which frame files, to add to those the open
    /// picture is stacked from.
    pub(super) fn pick_stacking_folders(&mut self, folders: bool, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(chosen))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(why) = this.change_stacking_folders(chosen, &[]) {
                    this.say(&why);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Looks at the open picture's folders again for frame files added,
    /// removed or changed since its last run.
    pub(super) fn check_stacking_folders(&mut self) {
        if let Some(check) = self.stacking.check.take() {
            check.stop.request();
        }
        self.stacking.choices += 1;
    }

    /// The folders the open picture was stacked from, when Studio stacked
    /// it.
    pub(super) fn stacking_request(&self) -> Option<Request> {
        Workspace::at(workspace_folder(self.store_path()?)).request()
    }

    /// Reads how the open picture's stacks were built while Setup shows
    /// it: called a few times a second, and read once for each picture and
    /// again after each run. Setup keeps the last run's table while a run
    /// is under way.
    pub(super) fn follow_stacking(&mut self) {
        self.follow_stacking_run();
        if self.is_running() {
            return;
        }
        if std::mem::take(&mut self.stacking.outcome_stale) {
            self.stacking.outcome = None;
            self.check_stacking_folders();
        }
        if !self.setup_open {
            return;
        }
        self.follow_picture_files();
        self.read_stacking_outcome();
        self.look_at_stacking_folders();
    }

    /// Starts a look at the open picture's folders, on a thread of its
    /// own, unless one was started: one look for each picture, and another
    /// after each run and each change of the folders.
    fn look_at_stacking_folders(&mut self) {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return;
        };
        if self
            .stacking
            .check
            .as_ref()
            .is_some_and(|check| check.store == store)
        {
            return;
        }
        if let Some(check) = self.stacking.check.take() {
            check.stop.request();
        }
        let Some(request) = Workspace::at(workspace_folder(&store)).request() else {
            return;
        };
        let (seen, stop) = (Arc::new(Mutex::new(None)), Stop::new());
        self.stacking.check = Some(FolderCheck {
            store,
            seen: seen.clone(),
            stop: stop.clone(),
        });
        std::thread::spawn(move || {
            let now = psf_stacking::workspace::inputs_seen(&request.inputs, &stop);
            if !stop.requested() {
                *seen.lock().expect("folder check") = Some(now);
            }
        });
    }

    /// What the look at the open picture's folders found, once it has
    /// ended.
    fn stacking_folders_seen(&self) -> Option<InputsSeen> {
        let check = self.stacking.check.as_ref()?;
        (Some(check.store.as_path()) == self.store_path())
            .then(|| check.seen.lock().expect("folder check").clone())?
    }

    /// How the last run of the open picture's stacking went, as its
    /// workspace recorded it. Read once for each picture.
    pub(super) fn read_stacking_outcome(&mut self) {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            self.stacking.outcome = None;
            return;
        };
        if self
            .stacking
            .outcome
            .as_ref()
            .is_some_and(|(read_for, _)| *read_for == store)
        {
            return;
        }
        let read = |file: &str| {
            std::fs::read(workspace_folder(&store).join(file))
                .ok()
                .and_then(|text| serde_json::from_slice(&text).ok())
        };
        let outcome = read(OUTCOME_FILE);
        self.stacking.failure = read(FAILURE_FILE);
        self.stacking.outcome = Some((store, outcome));
        self.stacking.outcome_reads += 1;
    }

    /// What the scan of the chosen folders has found so far, for the
    /// control socket.
    pub(super) fn control_frames_found(&self) -> serde_json::Value {
        let Some((scan, _)) = &self.stacking.scan else {
            return serde_json::json!({ "scanning": false, "found": null });
        };
        let scan = scan.lock().expect("frame scan");
        serde_json::json!({
            "inputs": self.stacking.inputs,
            "scanning": scan.found.is_none(),
            "headers_read": scan.read.0,
            "frame_files": scan.read.1,
            "request": scan.found.as_ref()
                .and_then(|found| self.chosen_request(found))
                .map(|(request, _)| request),
            "found": scan.found.as_ref().map(|found| serde_json::json!({
                "targets": found.targets,
                "frames_in_inputs": found.inputs,
                "unsolved": found.unsolved,
                "unmatched": found.unmatched,
                "calibration": found.calibration,
                "unreadable": found.unreadable,
                "other": found.other,
                "set_aside": found.set_aside,
                "stacked_lights": found.stacked_lights,
                "stacks_set_aside": found.stacks_set_aside,
            })),
        })
    }

    /// The open picture's stacking, for the control socket: the folders it
    /// reads and how its last run went. `null` for a picture that was not
    /// stacked here.
    pub(super) fn control_stacking(&mut self) -> serde_json::Value {
        let Some(request) = self.stacking_request() else {
            return serde_json::Value::Null;
        };
        self.read_stacking_outcome();
        if !self.is_running() {
            self.look_at_stacking_folders();
        }
        let outcome = self
            .stacking
            .outcome
            .as_ref()
            .and_then(|(_, outcome)| outcome.clone());
        let seen = self.stacking_folders_seen();
        let (folders, wants_run) = folders_line(&request, outcome.as_ref(), seen.as_ref());
        serde_json::json!({
            "inputs": request.inputs,
            "target": request.target,
            "calibration": request.calibration,
            "leave_out": request.leave_out,
            "stacking": request.stacking,
            "folders": folders,
            "folders_changed": wants_run,
            "folders_now": seen,
            "last_run": outcome,
            "last_failure": self.stacking.failure,
        })
    }

    /// The start page's block for a picture from light frames: the buttons
    /// that add folders and files, the chosen folders with the frames in
    /// each, and, once their headers are read, the choices a person makes
    /// before stacking: the target, the filters, and how the lights are
    /// calibrated.
    pub(super) fn stacking_block(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            Self::action_line()
                .child(
                    Self::button("Add folders…", "start-frames", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.pick_frames(true, cx);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    Self::button("Add frame files…", "start-frame-files", false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.pick_frames(false, cx);
                            cx.notify();
                        }),
                    ),
                )
                .into_any_element(),
        );
        rows.push(
            Self::note(
                "Add folders of light and calibration frames. Studio sorts them by their headers.",
            )
            .into_any_element(),
        );
        if self.stacking.inputs.is_empty() {
            return rows;
        }
        let (read, solving, found) = match &self.stacking.scan {
            Some((scan, _)) => {
                let scan = scan.lock().expect("frame scan");
                (scan.read, scan.solving, scan.found.clone())
            }
            None => ((0, 0), None, None),
        };
        // Folders with no light frames have their stacked images stacked.
        let stacked = found.as_ref().is_some_and(|found| found.stacked_lights);
        for (index, input) in self.stacking.inputs.iter().enumerate() {
            let frames = found
                .as_ref()
                .and_then(|found| found.inputs.get(index))
                .map(|(lights, calibration)| {
                    format!(
                        "{} · {}",
                        match stacked {
                            true => count(*lights, "stacked image", "stacked images"),
                            false => count(*lights, "light frame", "light frames"),
                        },
                        count(*calibration, "calibration frame", "calibration frames")
                    )
                });
            let path = input.clone();
            let mut row = ListRow::new(input.display().to_string());
            if let Some(frames) = frames {
                row = row.note(frames);
            }
            rows.push(
                row.end(Self::trash(
                    ("start-frames-remove", index),
                    "Remove from the list",
                    "Deletes no files",
                    cx,
                    move |this| this.remove_frame_input(&path),
                ))
                .into_any_element(),
            );
        }
        if !stacked
            && (found.as_ref().is_some_and(|f| !f.targets.is_empty()) || self.stacking.solve)
        {
            let solve = self.stacking.solve;
            let buttons = Self::choice_row()
                .child(Self::act(
                    "Header name",
                    "frames-object",
                    !solve,
                    cx,
                    |this| this.group_lights(false),
                ))
                .child(Self::act(
                    "Solved position",
                    "frames-solve",
                    solve,
                    cx,
                    |this| this.group_lights(true),
                ));
            rows.push(
                SettingRow::new("Group lights by", buttons)
                    .note("Solving checks the stars in each light and leaves out unsolved lights. Install the star catalog in Setup first.")
                    .into_any_element(),
            );
        }
        let Some(found) = found else {
            rows.push(
                div()
                    .child(SharedString::from(
                        if let Some((done, total)) = solving
                            && done < total
                        {
                            format!("Solving lights: {done} of {total}")
                        } else if read.1 > 0 && read.0 >= read.1 {
                            "Matching the calibration frames to the lights".to_string()
                        } else {
                            format!("Reading frame headers: {} of {}", read.0, read.1)
                        },
                    ))
                    .into_any_element(),
            );
            return rows;
        };
        rows.extend(self.filter_correction_rows(&found, cx));
        let chosen = self.chosen_request(&found);
        let Some((request, target)) = chosen else {
            rows.push(
                div()
                    .child(if found.unsolved.is_empty() {
                        "No light frames were found in these folders."
                    } else {
                        "Studio could not solve any of these lights."
                    })
                    .into_any_element(),
            );
            rows.extend(Self::scan_notes(&found));
            return rows;
        };
        let target = &target;
        let mosaic = request.is_mosaic() || self.stacking.panels.is_some();
        if found.targets.len() > 1 {
            // One target, or several targets as the panels of a mosaic.
            let kinds = [("One target", false), ("Mosaic", true)]
                .into_iter()
                .enumerate()
                .map(|(index, (words, several))| {
                    Self::act(
                        words,
                        ("start-picture-of", index),
                        mosaic == several,
                        cx,
                        move |this| this.choose_frames_mosaic(several),
                    )
                });
            rows.push(
                SettingRow::new("Picture of", Self::choice_row().children(kinds))
                    .into_any_element(),
            );
            let buttons = found.targets.iter().enumerate().map(|(index, other)| {
                let name = other.name.clone();
                let chosen = if mosaic {
                    request
                        .panels
                        .iter()
                        .any(|panel| panel.eq_ignore_ascii_case(&other.name))
                } else {
                    other.name.eq_ignore_ascii_case(&target.name)
                };
                Self::act(
                    SharedString::from(format!(
                        "{} · {}",
                        capitalized(display_target(&other.name)),
                        count(other.frames(), "frame", "frames")
                    )),
                    ("start-target", index),
                    chosen,
                    cx,
                    move |this| {
                        if mosaic {
                            this.toggle_frames_panel(&name);
                        } else {
                            this.choose_frames_target(&name);
                        }
                    },
                )
            });
            let mut row = SettingRow::new(
                if mosaic { "Panels" } else { "Target" },
                Self::choice_flow().children(buttons),
            );
            if mosaic {
                row = row.note(
                    "Stacks the chosen panels onto one canvas. Neighboring panels must overlap.",
                );
            }
            rows.push(row.into_any_element());
        }
        rows.push(
            Self::card_name(SharedString::from(format!(
                "{}: {}, {}",
                capitalized(display_target(&target.name)),
                match found.stacked_lights {
                    true => count(target.frames(), "stacked image", "stacked images"),
                    false => count(target.frames(), "light frame", "light frames"),
                },
                exposure_words(target.exposure_seconds())
            )))
            .pt_2()
            .into_any_element(),
        );

        // A row for each filter: its lights, the lights each kind of
        // calibration frame matches, and whether it is stacked.
        let mut stacked = (0, 0, 0.0);
        let filters = target.channels.iter().enumerate().map(|(index, channel)| {
            let label = filter_label(channel).to_string();
            let out = request.leaves_out(channel);
            if !out {
                stacked.0 += 1;
                stacked.1 += channel.frames;
                stacked.2 += channel.exposure_seconds;
            }
            let matched = |kind: fn(&psf_stacking::workspace::MatchedLights) -> usize| {
                matched_words(channel.matched.as_ref().map(kind), channel.frames)
            };
            let cells = [
                if channel.filter.is_none() && channel.one_shot_color {
                    "One-shot color".to_string()
                } else {
                    label.clone()
                },
                channel.frames.to_string(),
                exposure_words(channel.exposure_seconds),
                matched(|matched| matched.bias),
                matched(|matched| matched.dark),
                matched(|matched| matched.flat),
            ];
            let chosen = Self::act(
                if out { "Left out" } else { "Stacked" },
                ("start-filter", index),
                !out,
                cx,
                move |this| this.leave_filter_out(&label, !out),
            )
            .w(px(84.0))
            .text_center()
            .tooltip(super::top_bar::tip(
                if out { "Left out" } else { "Stacked" },
                if out {
                    "Click to stack it"
                } else {
                    "Click to leave it out"
                },
            ));
            TableRow::new(cells)
                .look(if out { RowLook::Quiet } else { RowLook::Plain })
                .end(chosen)
        });
        let filters: Vec<_> = filters.collect();
        rows.push(Table::new(FILTER_COLUMNS).rows(filters).into_any_element());
        if let Some(note) =
            telescopes_note(target, &request, super::settings::star_catalog_installed)
        {
            rows.push(Self::note(SharedString::from(note)).into_any_element());
        }
        rows.push(
            Self::note(match &found.unmatched {
                _ if found.stacked_lights => SharedString::from(STACKED_LIGHTS),
                Some(why) => {
                    SharedString::from(format!("Calibration frames could not be matched: {why}"))
                }
                None => SharedString::from(format!(
                    "Bias, Darks and Flats count the lights with matching calibration frames. {}",
                    calibration_line(&found.calibration)
                )),
            })
            .into_any_element(),
        );

        if mosaic && !found.stacked_lights && found.calibration.total() > 0 {
            for line in panel_calibration(&request, &found.targets) {
                rows.push(Self::note(SharedString::from(line)).into_any_element());
            }
        }
        let modes = [
            ("Automatic", CalibrationMode::Auto),
            ("Every master", CalibrationMode::On),
            ("Off", CalibrationMode::Off),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (words, mode))| {
            Self::act(
                words,
                ("start-calibration", index),
                self.stacking.calibration == mode,
                cx,
                move |this| this.choose_frames_calibration(mode),
            )
        });
        rows.push(
            SettingRow::new("Calibration", Self::choice_row().children(modes))
                .note(calibration_help(self.stacking.calibration))
                .into_any_element(),
        );
        rows.extend(self.stack_choice_rows(
            self.stacking.stack_with,
            super::stack_choices::ChoicesFor::NewPicture,
            cx,
        ));

        let panels_chosen = !mosaic || request.panels.len() >= 2;
        let ready = stacked.0 > 0 && panels_chosen;
        let name = super::open::file_name(&picture_name(&request));
        let exists = super::open::pictures_folder()
            .join(format!("{name}.pgtiles"))
            .is_file();
        let summary = if !panels_chosen {
            "Choose at least two panels.".to_string()
        } else if !ready {
            "Choose at least one filter.".to_string()
        } else {
            format!(
                "{}, {}, {}.{}",
                count(stacked.1, "light frame", "light frames"),
                count(stacked.0, "filter", "filters"),
                exposure_words(stacked.2),
                if exists {
                    " Updates the picture stacked from these folders before, and keeps its edits."
                } else {
                    ""
                }
            )
        };
        let stack = Self::button("Stack and open", "start-stack", false);
        rows.push(Self::note(SharedString::from(summary)).into_any_element());
        rows.push(
            Self::action_line()
                .child(if ready {
                    Self::main_action(stack).on_click(cx.listener(move |this, _, _, cx| {
                        // When a run is under way the top bar gives the
                        // reason this one did not start.
                        this.stack_frames(request.clone());
                        cx.notify();
                    }))
                } else {
                    // Disabled until a filter is stacked.
                    unavailable(stack)
                })
                .into_any_element(),
        );
        rows.extend(Self::scan_notes(&found));
        rows
    }

    fn group_lights(&mut self, solve: bool) {
        if self.stacking.solve != solve {
            self.stacking.solve = solve;
            self.stacking.panels = None;
            self.stacking.target = None;
            self.stacking.leave_out.clear();
            self.scan_frames(self.stacking.inputs.clone());
        }
    }

    fn filter_correction_rows(&self, found: &Found, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if found.correctable.iter().all(BTreeMap::is_empty) {
            return Vec::new();
        }
        let mut rows = vec![Self::act(
            "Correct filters",
            "frames-filter-edit",
            self.stacking.editing_filters,
            cx,
            |this| {
                this.stacking.editing_filters = !this.stacking.editing_filters;
            },
        )
        .into_any_element()];
        if !self.stacking.editing_filters {
            for change in &self.stacking.corrections {
                rows.push(
                    Self::note(SharedString::from(format!(
                        "{} → {} in {}",
                        change.from,
                        change.to,
                        change.input.display()
                    )))
                    .into_any_element(),
                );
            }
            return rows;
        }
        rows.push(Self::note("Choose the actual filter for each group of FITS lights. Studio stacks working copies and leaves originals unchanged. Choose the original filter to undo.").into_any_element());
        let mut choices = vec!["L", "R", "G", "B", "Ha", "OIII", "SII"];
        for label in found.correctable.iter().flat_map(|counts| counts.keys()) {
            if !choices.contains(&label.as_str()) {
                choices.push(label)
            }
        }
        let mut id = 0_usize;
        for (input, filters) in self.stacking.inputs.iter().zip(&found.correctable) {
            if filters.is_empty() {
                continue;
            }
            rows.push(
                Self::note(SharedString::from(input.display().to_string())).into_any_element(),
            );
            for (from, n) in filters {
                let selected = self
                    .stacking
                    .corrections
                    .iter()
                    .find(|c| c.input == *input && c.from == *from)
                    .map_or(from, |c| &c.to);
                let mut buttons = Self::choice_flow();
                for to in &choices {
                    id += 1;
                    let change = FilterCorrection {
                        input: input.clone(),
                        from: from.clone(),
                        to: to.to_string(),
                    };
                    buttons = buttons.child(Self::act(
                        to.to_string(),
                        ("correct-filter", id),
                        selected == *to,
                        cx,
                        move |this| {
                            let changes = &mut this.stacking.corrections;
                            changes.retain(|c| c.input != change.input || c.from != change.from);
                            if change.to != change.from {
                                changes.push(change.clone())
                            }
                            changes.sort_by(|a, b| (&a.input, &a.from).cmp(&(&b.input, &b.from)));
                            this.stacking.leave_out.clear();
                            this.scan_frames(this.stacking.inputs.clone());
                        },
                    ));
                }
                rows.push(
                    SettingRow::new(
                        format!("{from} · {}", count(*n, "light", "lights")),
                        buttons,
                    )
                    .into_any_element(),
                );
            }
        }
        rows
    }

    /// Notes on the frame files a scan left out.
    fn scan_notes(found: &Found) -> Vec<AnyElement> {
        left_out(found)
            .into_iter()
            .map(|note| Self::note(SharedString::from(note)).into_any_element())
            .collect()
    }

    /// The table of a stacking run's filters: each filter's lights and how
    /// far the run has got with its stack.
    fn run_filters_table(filters: &[FilterStep], run_ended: bool) -> AnyElement {
        let rows = filters.iter().map(|step| {
            let (progress, working) = step.progress(run_ended);
            let waiting = step.result.is_none() && !working;
            TableRow::new([
                step.plan.filter.clone(),
                step.plan.frames.to_string(),
                exposure_words(step.plan.exposure_seconds),
                progress,
            ])
            .look(if working {
                RowLook::Current
            } else if waiting {
                RowLook::Quiet
            } else {
                RowLook::Plain
            })
        });
        Table::new([
            TableColumn::text("Filter", 110.0),
            TableColumn::number("Lights", 60.0),
            TableColumn::number("Exposure", 100.0),
            TableColumn::rest("Progress"),
        ])
        .rows(rows)
        .into_any_element()
    }

    /// The page of a stacking run started on the start page: what the run
    /// has read, each filter's stack, and the picture being prepared. It
    /// covers the start page until the picture opens. `None` when no such
    /// run is under way and none failed.
    pub(super) fn stacking_run_page(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let run = self.stacking.run.as_ref().filter(|run| run.from_start)?;
        let steps = run.steps.lock().expect("stacking steps").clone();
        let running = self.is_running();
        let progress = self.run_progress().filter(|_| running);
        let title = match &run.request.target {
            Some(target) => format!("Stacking {}", capitalized(display_target(target))),
            None if run.request.is_mosaic() => {
                format!("Stacking {}", mosaic_name(&run.request.panels))
            }
            None => "Stacking light frames".to_string(),
        };
        // A step's line: what the run is doing in it, or that it waits.
        let line = |text: String, quiet: bool| {
            div()
                .text_sm()
                .text_color(rgb(if quiet { QUIET } else { TEXT }))
                .child(SharedString::from(text))
        };
        let failed = match &steps.ended {
            Some(Err(error)) => Some(error.clone()),
            _ => None,
        };
        let read = match &steps.filters {
            Some(filters) => line(
                format!(
                    "{}, {}",
                    count(
                        filters.iter().map(|step| step.plan.frames).sum(),
                        "light frame",
                        "light frames"
                    ),
                    count(filters.len(), "filter", "filters")
                ),
                false,
            ),
            None if failed.is_some() && steps.reading.is_empty() => {
                line("Not started".to_string(), true)
            }
            None if failed.is_some() => line("Not finished".to_string(), true),
            None if steps.reading.is_empty() => line("Starting".to_string(), false),
            None => line(steps.reading.clone(), false),
        };
        let stacks = match &steps.filters {
            Some(filters) => Self::run_filters_table(filters, steps.ended.is_some()),
            None if failed.is_some() => line("Not started".to_string(), true).into_any_element(),
            None => line(
                "The filters are listed here when the frames are read.".to_string(),
                true,
            )
            .into_any_element(),
        };
        let stacks_done = steps.filters.as_ref().map(|filters| {
            format!(
                "{} of {} done",
                filters.iter().filter(|step| step.result.is_some()).count(),
                filters.len()
            )
        });
        let prepared = if steps.ended == Some(Ok(())) {
            line("Opening the picture".to_string(), false)
        } else if steps.preparing && failed.is_none() {
            line(
                progress
                    .as_ref()
                    .map_or_else(|| "Starting".to_string(), |(what, _, _)| what.clone()),
                false,
            )
        } else if steps.preparing {
            line("Not finished".to_string(), true)
        } else if failed.is_some() {
            line("Not started".to_string(), true)
        } else {
            line("Waiting".to_string(), true)
        };
        let elapsed = progress.as_ref().map(|(_, _, elapsed)| {
            let seconds = elapsed.as_secs();
            format!("{}:{:02}", seconds / 60, seconds % 60)
        });
        let folders = run
            .request
            .inputs
            .iter()
            .map(|input| Self::note(SharedString::from(input.display().to_string())));
        let panels = run.request.is_mosaic().then(|| {
            Self::note(SharedString::from(format!(
                "Mosaic of {} panels: {}.",
                run.request.panels.len(),
                run.request.panels.join(", ")
            )))
        });
        let quiet = |words: String| {
            div()
                .text_sm()
                .text_color(rgb(QUIET))
                .child(SharedString::from(words))
        };
        let mut page = Page::new("stacking-run", title).width(720.0);
        if let Some(elapsed) = elapsed {
            page = page.end(quiet(elapsed));
        }
        if running {
            page = page.end(Self::action(Self::act(
                "Stop",
                "stacking-run-stop",
                false,
                cx,
                |this| this.stop_run(),
            )));
        }
        if let Some(error) = failed {
            page = page.with(
                Panel::of_cards()
                    .named("The picture was not made")
                    .edge(WARNING)
                    .child(line(error, false))
                    .child(Self::note(
                        "Finished stacks are kept. Stack again builds only the missing ones.",
                    ))
                    .child(
                        Self::action_line()
                            .child(Self::main_action(Self::act(
                                "Stack again",
                                "stacking-run-again",
                                false,
                                cx,
                                |this| this.stack_again(),
                            )))
                            .child(Self::act(
                                "Back to the choices",
                                "stacking-run-back",
                                false,
                                cx,
                                |this| this.leave_stacking_run(),
                            )),
                    ),
            );
        }
        page = page
            .card("Light frames")
            .children(folders)
            .children(panels)
            .card("1. Read the frames")
            .child(read)
            .card("2. Stack each filter");
        if let Some(done) = stacks_done {
            page = page.card_end(quiet(done));
        }
        page = page
            .child(stacks)
            .card("3. Prepare the picture")
            .child(prepared)
            .child(Self::note("Aligns the stacks, then opens the picture."));
        if running {
            page = page.child(Self::note("Stop keeps the finished stacks."));
        }
        Some(page.into_any_element())
    }

    /// The stacking run under way, or the one from the start page that did
    /// not finish, for the control socket.
    pub(super) fn control_stacking_run(&self) -> Option<serde_json::Value> {
        let run = self.stacking.run.as_ref()?;
        let steps = run.steps.lock().expect("stacking steps").clone();
        let filters = steps.filters.as_ref().map(|filters| {
            filters
                .iter()
                .map(|step| {
                    let (progress, working) = step.progress(steps.ended.is_some());
                    serde_json::json!({
                        "filter": step.plan.filter,
                        "frames": step.plan.frames,
                        "exposure_seconds": step.plan.exposure_seconds,
                        "progress": progress,
                        "working": working,
                        "ended": step.result.is_some(),
                    })
                })
                .collect::<Vec<_>>()
        });
        Some(serde_json::json!({
            "request": run.request,
            "page_shown": run.from_start && self.start_shown(),
            "running": self.is_running(),
            "reading": steps.reading,
            "filters": filters,
            "preparing": steps.preparing,
            "error": steps.ended.and_then(Result::err),
        }))
    }

    /// Setup's block for a picture stacked here: the folders it reads, how
    /// each filter's stack was built, and **Update stacks**. `None` for any
    /// other picture.
    pub(super) fn setup_stacking_block(&self, cx: &mut Context<Self>) -> Option<Panel> {
        let request = self.stacking_request()?;
        let folders: Vec<AnyElement> = request
            .inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let path = input.clone();
                ListRow::new(input.display().to_string())
                    .end(Self::trash(
                        ("setup-stacking-remove", index),
                        "Remove from the list",
                        "Deletes no files",
                        cx,
                        move |this| {
                            if let Err(why) = this
                                .change_stacking_folders(Vec::new(), std::slice::from_ref(&path))
                            {
                                this.say(&why);
                            }
                        },
                    ))
                    .into_any_element()
            })
            .collect();
        let outcome = self
            .stacking
            .outcome
            .as_ref()
            .and_then(|(_, outcome)| outcome.as_ref());
        let rows = outcome.map(outcome_rows).unwrap_or_default();
        let table = (!rows.is_empty()).then(|| Self::stacks_table(&rows));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64);
        let last_run = outcome
            .and_then(|outcome| last_run_line(outcome, now))
            .map(|line| Self::note(SharedString::from(line)));
        // While a run updates this picture's stacks: each filter and how
        // far the run has got with it.
        let this_run = self
            .stacking
            .run
            .as_ref()
            .filter(|run| !run.from_start && self.is_running())
            .map(|run| {
                let steps = run.steps.lock().expect("stacking steps").clone();
                let rows = match &steps.filters {
                    Some(filters) => Self::run_filters_table(filters, false),
                    None => Self::note(SharedString::from(if steps.reading.is_empty() {
                        "Starting".to_string()
                    } else {
                        steps.reading.clone()
                    }))
                    .into_any_element(),
                };
                column()
                    .child(Self::group_name(if steps.preparing {
                        "The run under way: preparing the picture"
                    } else {
                        "The run under way"
                    }))
                    .child(rows)
            });
        let seen = self.stacking_folders_seen();
        // A run that stopped because a folder is absent is explained by
        // the sentence about the folders while the folder stays absent.
        let folder_absent = seen.as_ref().is_some_and(|seen| !seen.missing.is_empty());
        let failure = self
            .stacking
            .failure
            .as_ref()
            .filter(|_| !folder_absent)
            .and_then(|failure| failure_line(failure, now))
            .map(|line| div().child(SharedString::from(line)));
        let (folders_line, wants_run) = folders_line(&request, outcome, seen.as_ref());
        let add = |label: &'static str, id: &'static str, folders: bool| {
            Self::button(label, id, false).on_click(cx.listener(move |this, _, _, cx| {
                this.pick_stacking_folders(folders, cx);
                cx.notify();
            }))
        };
        Some(
            Panel::of_cards()
                .named("Light frames")
                .child(Self::note("The folders this picture is stacked from."))
                .children(folders)
                .children(request_line(&request).map(|line| Self::note(SharedString::from(line))))
                .child(
                    Self::action_line()
                        .child(add("Add folders…", "setup-stacking-add", true))
                        .child(add("Add frame files…", "setup-stacking-add-files", false))
                        .child(Self::act(
                            "Check the folders again",
                            "setup-stacking-check",
                            false,
                            cx,
                            |this| this.check_stacking_folders(),
                        )),
                )
                .named("Stacking")
                .child(Self::note(
                    "A change here applies the next time you click Update stacks.",
                ))
                .children(self.stack_choice_rows(
                    request.stacking,
                    super::stack_choices::ChoicesFor::OpenPicture,
                    cx,
                ))
                .named("Stacks")
                .child(div().text_sm().child(SharedString::from(folders_line)))
                .children(failure)
                .children(table)
                .children(last_run)
                .children(this_run)
                .child(
                    Self::action_line()
                        .child({
                            let update = Self::act(
                                "Update stacks",
                                "setup-update-stacks",
                                false,
                                cx,
                                |this| {
                                    this.update_stacks(false);
                                },
                            );
                            if wants_run {
                                Self::main_action(update)
                            } else {
                                update
                            }
                        })
                        .child(Self::act(
                            "Stack everything again",
                            "setup-restack",
                            false,
                            cx,
                            |this| {
                                this.update_stacks(true);
                            },
                        )),
                )
                .child(Self::note(
                    "Update stacks adds new frames and rebuilds the stacks whose frames changed. Stack everything again rebuilds every stack. Both keep your edits.",
                )),
        )
    }
}

/// The start page's table of a target's filters, before the button that
/// stacks a filter or leaves it out.
const FILTER_COLUMNS: [TableColumn; 6] = [
    TableColumn::text("Filter", 100.0),
    TableColumn::number("Lights", 50.0),
    TableColumn::number("Exposure", 90.0),
    TableColumn::text("Bias", 60.0),
    TableColumn::text("Darks", 60.0),
    TableColumn::text("Flats", 60.0),
];

impl Studio {
    /// Setup's table of a picture's stacks: a row for each filter, and
    /// under a row what needs saying about it.
    fn stacks_table(rows: &[StackRow]) -> AnyElement {
        let rows = rows.iter().map(|row| {
            row.details.iter().fold(
                TableRow::new(row.cells().map(str::to_string)),
                |line, (about, detail)| line.detail(*about, detail.clone()),
            )
        });
        Table::new([
            TableColumn::text(STACK_COLUMNS[0], 90.0),
            TableColumn::text(STACK_COLUMNS[1], 130.0),
            TableColumn::number(STACK_COLUMNS[2], 110.0),
            TableColumn::rest(STACK_COLUMNS[3]),
            TableColumn::text(STACK_COLUMNS[4], 90.0),
        ])
        .rows(rows)
        .into_any_element()
    }
}

/// A name with its first letter in upper case, to start a line.
fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// One filter's stack in Setup's table: a cell for each column, and the
/// details listed under the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StackRow {
    pub filter: String,
    /// `45 of 45 frames`, or `Not stacked` for a filter that failed.
    pub stacked: String,
    pub exposure: String,
    /// The kinds of master applied, such as `Bias, dark, flat`.
    pub calibration: String,
    /// `None`, or the number of frames the stack left out.
    pub left_out: String,
    /// What needs saying about the row, each with the column it explains.
    pub details: Vec<(&'static str, String)>,
}

/// The column titles of Setup's table of stacks, in the order of
/// [`StackRow::cells`].
pub(super) const STACK_COLUMNS: [&str; 5] = [
    "Filter",
    "Frames stacked",
    "Exposure",
    "Calibration masters",
    "Left out",
];

impl StackRow {
    pub(super) fn cells(&self) -> [&str; 5] {
        [
            &self.filter,
            &self.stacked,
            &self.exposure,
            &self.calibration,
            &self.left_out,
        ]
    }
}

/// The kinds of master a stack's calibration applied, in the order they are
/// applied. A stack calibrated in several sessions lists every kind any
/// session applied.
fn master_kinds(calibration: &serde_json::Value) -> Vec<&'static str> {
    const KINDS: [(&str, &str, &str); 4] = [
        ("bias", "bias_master", "bias"),
        ("dark", "dark_master", "dark"),
        ("dark_flat", "dark_flat_master", "dark flat"),
        ("flat", "flat_master", "flat"),
    ];
    let signature = calibration["masters_signature"].as_str().unwrap_or("");
    let in_signature = |kind: &str| {
        signature
            .split("||")
            .flat_map(|session| session.split(';'))
            .filter_map(|entry| entry.split_once('='))
            .any(|(name, master)| name == kind && master != "none")
    };
    KINDS
        .into_iter()
        .filter(|(kind, key, _)| calibration[*key].is_string() || in_signature(kind))
        .map(|(_, _, word)| word)
        .collect()
}

/// A row for each filter of a run's outcome, then one for each filter that
/// could not be stacked.
pub(super) fn outcome_rows(outcome: &serde_json::Value) -> Vec<StackRow> {
    let text = |value: &serde_json::Value, key: &str| value[key].as_str().map(str::to_string);
    let calibration_frames: u64 = ["bias", "dark", "dark_flat", "flat"]
        .iter()
        .filter_map(|kind| outcome["calibration_frames"][*kind].as_u64())
        .sum();
    let mut rows = Vec::new();
    for channel in outcome["channels"].as_array().into_iter().flatten() {
        let frames = channel["frames"].as_u64().unwrap_or(0) as usize;
        let accepted = channel["accepted"].as_u64().unwrap_or(0) as usize;
        let calibration = &channel["calibration"];
        let masters = master_kinds(calibration);
        let sessions = calibration["sessions"].as_u64().unwrap_or(0);
        let mut details = Vec::new();
        let calibrated = if masters.is_empty() {
            if calibration_frames > 0 {
                details.push((
                    "Calibration",
                    "The calibration frames in the chosen folders do not make a set that \
                     matches these lights"
                        .to_string(),
                ));
            }
            "Not calibrated".to_string()
        } else if sessions > 1 {
            format!(
                "{}, {sessions} sets of masters",
                capitalized(&masters.join(", "))
            )
        } else {
            capitalized(&masters.join(", "))
        };
        if let Some(warning) = text(calibration, "warning") {
            details.push(("Calibration", brief_warning(&warning)));
        }
        let reasons = left_out_reasons(&channel["rejected"]);
        let left_out: usize = reasons.iter().map(|(frames, _)| frames).sum();
        for (frames, reason) in reasons.into_iter().take(LEFT_OUT_REASONS) {
            details.push((
                "Left out",
                format!("{}: {reason}", count(frames, "frame", "frames")),
            ));
        }
        for note in channel["notes"].as_array().into_iter().flatten() {
            if let Some(note) = note.as_str() {
                details.push(("Note", note.to_string()));
            }
        }
        rows.push(StackRow {
            filter: text(channel, "filter").unwrap_or_else(|| "No filter".to_string()),
            stacked: format!("{accepted} of {}", count(frames, "frame", "frames")),
            exposure: exposure_words(channel["exposure_seconds"].as_f64().unwrap_or(0.0)),
            calibration: calibrated,
            left_out: if left_out == 0 {
                "None".to_string()
            } else {
                count(left_out, "frame", "frames")
            },
            details,
        });
    }
    for channel in outcome["failed"].as_array().into_iter().flatten() {
        rows.push(StackRow {
            filter: text(channel, "filter").unwrap_or_else(|| "No filter".to_string()),
            stacked: "Not stacked".to_string(),
            exposure: String::new(),
            calibration: String::new(),
            left_out: String::new(),
            details: vec![("Error", text(channel, "error").unwrap_or_default())],
        });
    }
    rows
}

/// Whether the folders of a picture's `request` changed since its last
/// run, as a sentence for Setup, and whether the stacks need a run to
/// catch up. `outcome` is the last run's record, and `seen` the frame
/// files the folders have now, once they have been looked at.
pub(super) fn folders_line(
    request: &Request,
    outcome: Option<&serde_json::Value>,
    seen: Option<&InputsSeen>,
) -> (String, bool) {
    if let Some(missing) = seen.and_then(|seen| seen.missing.first()) {
        return (
            format!(
                "{} was not found. Connect its disk, or add the folder's new location and remove this one.",
                missing.display()
            ),
            false,
        );
    }
    let Some(outcome) = outcome else {
        return ("Not stacked yet. Click Update stacks.".to_string(), true);
    };
    // A record written before runs kept their request has none.
    let ran_with = &outcome["request"];
    // Compared as requests, not as JSON: a limit such as 0.3 is read back
    // from the record as the f64 0.3, while the f32 widens to 0.30000001.
    if !ran_with.is_null()
        && serde_json::from_value::<Request>(ran_with.clone())
            .ok()
            .as_ref()
            != Some(request)
    {
        return (
            "The folders or choices changed since the last run. Click Update stacks.".to_string(),
            true,
        );
    }
    let Some(seen) = seen else {
        return ("Looking at the folders for new frames…".to_string(), false);
    };
    let (Some(then), Some(digest)) = (
        outcome["inputs"]["files"].as_u64(),
        outcome["inputs"]["digest"].as_str(),
    ) else {
        return (
            format!(
                "The folders have {}.",
                count(seen.files, "frame file", "frame files")
            ),
            false,
        );
    };
    if digest == seen.digest {
        return (
            format!(
                "Up to date: {}, as in the last run.",
                count(seen.files, "frame file", "frame files")
            ),
            false,
        );
    }
    let now = seen.files as u64;
    (
        if now == then {
            "Frame files changed since the last run. Click Update stacks.".to_string()
        } else {
            format!(
                "{} now, {then} in the last run. Click Update stacks.",
                count(seen.files, "frame file", "frame files")
            )
        },
        true,
    )
}

/// A run that did not finish, as a sentence for Setup.
pub(super) fn failure_line(failure: &serde_json::Value, now: i64) -> Option<String> {
    let error = failure["error"].as_str()?;
    let when = failure["finished_at"]
        .as_i64()
        .filter(|at| *at > 0)
        .map(|at| format!(", {}", super::server_panel::ago(at, now)))
        .unwrap_or_default();
    Some(format!(
        "The last run did not finish{when}: {error}. The table shows the run before it."
    ))
}

/// What the last run did to the stacks, and when: which stacks it built,
/// or that it left every stack as it was.
pub(super) fn last_run_line(outcome: &serde_json::Value, now: i64) -> Option<String> {
    let channels = outcome["channels"].as_array()?;
    if channels.is_empty() {
        return None;
    }
    let when = outcome["finished_at"]
        .as_i64()
        .filter(|at| *at > 0)
        .map(|at| format!(" Last run {}.", super::server_panel::ago(at, now)))
        .unwrap_or_default();
    let what = last_run_words(channels);
    Some(format!("{what}{when}"))
}

fn last_run_words(channels: &[serde_json::Value]) -> String {
    let built: Vec<&str> = channels
        .iter()
        .filter(|channel| channel["built"].as_bool().unwrap_or(false))
        .map(|channel| channel["filter"].as_str().unwrap_or("No filter"))
        .collect();
    if built.is_empty() {
        "The last run found no new or changed frames.".to_string()
    } else if built.len() == channels.len() {
        "The last run built every stack.".to_string()
    } else {
        format!("The last run built {}.", built.join(", "))
    }
}

/// A calibration warning cut down to what happened. The plan's warning
/// repeats itself for each session and lists every master's file name after
/// a dash; `studio_stacking` and `outcome.json` keep the whole text.
fn brief_warning(warning: &str) -> String {
    let mut clauses: Vec<&str> = Vec::new();
    for part in warning.split("Session ") {
        let part = match part.split_once(": ") {
            Some((number, rest))
                if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) =>
            {
                rest
            }
            _ => part,
        };
        let clause = part
            .split(" \u{2014} ")
            .next()
            .unwrap_or(part)
            .trim()
            .trim_end_matches('.');
        if !clause.is_empty() && !clauses.contains(&clause) {
            clauses.push(clause);
        }
    }
    clauses.join(". ")
}

/// The most reasons Setup lists for one stack's left-out frames.
const LEFT_OUT_REASONS: usize = 3;

/// The reasons Seiza gave for leaving frames out of a stack, the most
/// common first, each with the number of frames. Reasons that differ only
/// in their measurements count as one, shown with the first frame's
/// measurements.
fn left_out_reasons(rejected: &serde_json::Value) -> Vec<(usize, String)> {
    let mut reasons: Vec<(String, usize, String)> = Vec::new();
    for reason in rejected
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|frame| frame["reason"].as_str())
    {
        let kind: String = reason
            .chars()
            .filter(|character| !character.is_ascii_digit() && *character != '.')
            .collect();
        match reasons.iter_mut().find(|(known, _, _)| *known == kind) {
            Some((_, frames, _)) => *frames += 1,
            None => reasons.push((kind, 1, reason.to_string())),
        }
    }
    // Stable, so reasons with as many frames stay in the order met.
    reasons.sort_by_key(|(_, frames, _)| std::cmp::Reverse(*frames));
    reasons
        .into_iter()
        .map(|(_, frames, reason)| (frames, reason))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_selected_panels_and_filters_report_missing_calibration() {
        let found = found();
        let request = Request {
            panels: vec!["M42".into(), "M43".into()],
            leave_out: vec![NO_FILTER.into()],
            ..Default::default()
        };
        let lines = panel_calibration(&request, &found.targets);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("M42 · Ha") && line.contains("flats for 30 of 40")),
            "{lines:?}"
        );
        assert!(lines.iter().all(|line| !line.contains(NO_FILTER)));
        let corrected = Request {
            corrections: vec![FilterCorrection {
                input: "lights".into(),
                from: "L".into(),
                to: "Ha".into(),
            }],
            ..request.clone()
        };
        assert_ne!(picture_name(&request), picture_name(&corrected));
    }

    #[test]
    fn the_same_folders_and_target_are_the_same_picture() {
        let request = |inputs: &[&str], target: Option<&str>| Request {
            inputs: inputs.iter().map(PathBuf::from).collect(),
            target: target.map(str::to_string),
            ..Request::default()
        };
        let first = picture_name(&request(
            &["/frames/m42", "/frames/calibration"],
            Some("M42"),
        ));
        assert!(first.starts_with("M42-"), "{first}");
        // The order the folders were chosen in does not matter, nor the
        // case of the target's name.
        assert_eq!(
            first.split('-').next_back(),
            picture_name(&request(
                &["/frames/calibration", "/frames/m42"],
                Some("m42")
            ))
            .split('-')
            .next_back()
        );
        // Another target of the same folders is another picture.
        assert_ne!(
            first,
            picture_name(&request(
                &["/frames/m42", "/frames/calibration"],
                Some("M43")
            ))
        );
        assert!(picture_name(&request(&["/frames"], None)).starts_with("stack-"));
    }

    #[test]
    fn the_start_page_says_what_becomes_of_lights_from_several_telescopes() {
        use psf_stacking::telescopes::Telescopes;
        use psf_stacking::workspace::StackingChoices;
        let channel = |filter: &str, telescopes: &[&str]| ChannelSummary {
            filter: Some(filter.to_string()),
            frames: 10,
            exposure_seconds: 3000.0,
            one_shot_color: false,
            matched: None,
            telescopes: telescopes.iter().map(|name| name.to_string()).collect(),
        };
        let target = TargetSummary {
            name: "Field".to_string(),
            channels: vec![
                channel("Ha", &["Refractor", "Reflector"]),
                channel("O3", &["Reflector"]),
            ],
        };
        let request = Request::default();
        assert_eq!(
            telescopes_note(&target, &request, || true).as_deref(),
            Some(
                "Ha has lights from 2 telescopes or cameras (Refractor; Reflector). Each \
                 one's lights are stacked on their own, and the stacks are fused: each counts \
                 by how sharp and how clean it is."
            )
        );
        let missing = telescopes_note(&target, &request, || false).unwrap();
        assert!(
            missing.contains("needs the star catalog, which is not installed"),
            "{missing}"
        );
        let together = Request {
            stacking: StackingChoices {
                telescopes: Telescopes::Together,
                ..StackingChoices::default()
            },
            ..Request::default()
        };
        // The catalog is not asked about when nothing is fused.
        let said = telescopes_note(&target, &together, || panic!("not asked")).unwrap();
        assert!(said.contains("They are stacked as one stack"), "{said}");
        // A filter that is left out and lights of one telescope need no
        // sentence.
        let left_out = Request {
            leave_out: vec!["Ha".to_string()],
            ..Request::default()
        };
        assert_eq!(telescopes_note(&target, &left_out, || true), None);
        let mosaic = Request {
            panels: vec!["Field 1".to_string(), "Field 2".to_string()],
            ..Request::default()
        };
        // A mosaic's lights are stacked by telescope too.
        assert_eq!(
            telescopes_note(&target, &mosaic, || true),
            telescopes_note(&target, &request, || true)
        );

        // Filters that are each from one telescope, but not the same one,
        // are placed on the same pixels.
        let apart = TargetSummary {
            name: "Field".to_string(),
            channels: vec![channel("Ha", &["Refractor"]), channel("O3", &["Reflector"])],
        };
        assert_eq!(
            telescopes_note(&apart, &request, || true).as_deref(),
            Some(
                "The filters have lights from 2 telescopes or cameras (Refractor; Reflector). \
                 Every filter's stack is placed on the same pixels."
            )
        );
        let missing = telescopes_note(&apart, &request, || false).unwrap();
        assert!(missing.contains("may need the star catalog"), "{missing}");
        assert_eq!(
            telescopes_note(&apart, &together, || panic!("not asked")),
            None
        );
        assert_eq!(telescopes_note(&apart, &left_out, || true), None);
    }

    fn found() -> Found {
        let channel = |filter: Option<&str>, frames, flat| ChannelSummary {
            filter: filter.map(str::to_string),
            frames,
            exposure_seconds: frames as f64 * 300.0,
            one_shot_color: false,
            matched: Some(psf_stacking::workspace::MatchedLights {
                bias: frames,
                dark: 0,
                dark_flat: 0,
                flat,
            }),
            telescopes: Vec::new(),
        };
        Found {
            targets: vec![
                TargetSummary {
                    name: "M42".into(),
                    channels: vec![channel(Some("Ha"), 40, 30), channel(None, 2, 0)],
                },
                TargetSummary {
                    name: "M43".into(),
                    channels: vec![channel(Some("Ha"), 3, 3)],
                },
            ],
            inputs: vec![(45, 0)],
            correctable: Vec::new(),
            solved: None,
            unsolved: Vec::new(),
            unmatched: None,
            calibration: CalibrationCounts::default(),
            unreadable: 0,
            other: 0,
            set_aside: 0,
            stacked_lights: false,
            stacks_set_aside: 0,
        }
    }

    /// The start page counts stacked images that were left out apart from
    /// the other files, and shows why.
    #[test]
    fn stacked_images_left_out_beside_lights_are_counted_apart() {
        assert!(left_out(&found()).is_empty());
        let some = Found {
            unreadable: 1,
            set_aside: 2,
            other: 7,
            stacks_set_aside: 4,
            ..found()
        };
        assert_eq!(
            left_out(&some),
            [
                "1 file could not be read and is left out.",
                "Left out 2 frames in reject folders. Add a reject folder itself to stack its frames.",
                "Left out 4 stacked images: these folders also have light frames. To make a picture from stacked images, add only them.",
                "Left out 3 files: not light or calibration frames.",
            ]
        );
        let stacks_only = Found {
            other: 1,
            stacks_set_aside: 1,
            ..found()
        };
        assert_eq!(left_out(&stacks_only).len(), 1);
    }

    /// The run's page shows a row for each filter: waiting, what the run
    /// is doing to its stack, then how the stack ended.
    #[test]
    fn a_runs_reports_fill_its_filters_rows() {
        let mut steps = RunSteps::default();
        steps.hear(Progress::Reading(
            "Reading frame headers: 3 of 7".to_string(),
        ));
        assert_eq!(steps.reading, "Reading frame headers: 3 of 7");
        assert_eq!(steps.filters, None);
        let plan = |filter: &str, frames| FilterPlan {
            filter: filter.to_string(),
            frames,
            exposure_seconds: 300.0 * frames as f64,
        };
        steps.hear(Progress::Filters(vec![plan("Ha", 4), plan("O3", 3)]));
        let rows = |steps: &RunSteps| -> Vec<(String, bool)> {
            steps
                .filters
                .as_ref()
                .unwrap()
                .iter()
                .map(|step| step.progress(steps.ended.is_some()))
                .collect()
        };
        let row = |text: &str, working| (text.to_string(), working);
        assert_eq!(rows(&steps), [row("Waiting", false), row("Waiting", false)]);
        steps.hear(Progress::Filter {
            filter: "Ha".to_string(),
            doing: "stacking frame 2 of 4".to_string(),
        });
        assert_eq!(
            rows(&steps),
            [row("Stacking frame 2 of 4", true), row("Waiting", false)]
        );
        steps.hear(Progress::Ended {
            filter: "Ha".to_string(),
            result: FilterResult::Built {
                accepted: 3,
                frames: 4,
            },
        });
        steps.hear(Progress::Ended {
            filter: "O3".to_string(),
            result: FilterResult::Failed("no frame could be aligned".to_string()),
        });
        assert_eq!(
            rows(&steps),
            [
                row("Stacked 3 of 4 frames", false),
                row("Not stacked: no frame could be aligned", false)
            ]
        );
        // Each report draws the window again.
        assert_eq!(steps.reports, 5);
        // A stack that needed no work is not reported as built.
        steps.hear(Progress::Ended {
            filter: "O3".to_string(),
            result: FilterResult::UpToDate {
                accepted: 3,
                frames: 3,
            },
        });
        assert_eq!(rows(&steps)[1], row("Up to date: 3 of 3 frames", false));
        // When the run has ended, it works on no filter.
        steps.hear(Progress::Filters(vec![plan("Ha", 4), plan("O3", 3)]));
        steps.hear(Progress::Filter {
            filter: "Ha".to_string(),
            doing: "stacking frame 2 of 4".to_string(),
        });
        steps.ended = Some(Err("the disk is full".to_string()));
        assert_eq!(
            rows(&steps),
            [row("Not finished", false), row("Not started", false)]
        );
        assert!(was_stopped(psf_stacking::workspace::STOPPED));
        assert!(was_stopped(psf_studio_core::tools::host::STOPPED));
        assert!(!was_stopped("No light frames were found"));
    }

    #[test]
    fn the_choices_on_the_start_page_make_the_request() {
        let found = found();
        let inputs = [PathBuf::from("/frames")];
        // With nothing chosen, the target with the most frames is stacked.
        let (request, stacked) =
            request_of(&inputs, &found, None, None, &[], CalibrationMode::Auto).unwrap();
        assert_eq!(request.target.as_deref(), Some("M42"));
        assert_eq!(stacked, found.targets[0]);
        assert!(request.leave_out.is_empty());

        // A filter left out is one of the chosen target's, under the name
        // the request knows it by. Another target's is not carried over.
        let left_out = ["ha".to_string(), "no filter".to_string(), "SII".to_string()];
        let (request, _) = request_of(
            &inputs,
            &found,
            Some("m42"),
            None,
            &left_out,
            CalibrationMode::Off,
        )
        .unwrap();
        assert_eq!(request.leave_out, ["Ha", NO_FILTER]);
        assert_eq!(request.calibration, CalibrationMode::Off);
        assert!(found.targets[0]
            .channels
            .iter()
            .all(|channel| request.leaves_out(channel)));
        let (other, stacked) = request_of(
            &inputs,
            &found,
            Some("M43"),
            None,
            &[],
            CalibrationMode::Auto,
        )
        .unwrap();
        assert_eq!(other.target.as_deref(), Some("M43"));
        assert_eq!(stacked, found.targets[1]);

        // A picture without one of the filters is another picture.
        let whole = request_of(
            &inputs,
            &found,
            Some("M42"),
            None,
            &[],
            CalibrationMode::Auto,
        )
        .unwrap()
        .0;
        assert_ne!(picture_name(&whole), picture_name(&request));

        assert_eq!(request_line(&whole), None);
        assert_eq!(
            request_line(&request).as_deref(),
            Some("Left out: Ha, No filter. Calibration: off.")
        );

        // A mosaic stacks the chosen targets as panels of one picture:
        // each filter with the lights of every panel.
        let panels = ["m43".to_string(), "M42".to_string(), "M1".to_string()];
        let (mosaic, stacked) = request_of(
            &inputs,
            &found,
            None,
            Some(&panels),
            &["no filter".to_string()],
            CalibrationMode::Auto,
        )
        .unwrap();
        assert_eq!(mosaic.target, None);
        assert_eq!(mosaic.panels, ["M42", "M43"]);
        assert_eq!(mosaic.leave_out, [NO_FILTER]);
        assert_eq!(
            stacked
                .channels
                .iter()
                .map(|channel| (channel.filter.as_deref(), channel.frames))
                .collect::<Vec<_>>(),
            [(None, 2), (Some("Ha"), 43)]
        );
        assert_eq!(
            stacked.channels[1].matched.map(|matched| matched.flat),
            Some(33)
        );
        assert_ne!(picture_name(&mosaic), picture_name(&whole));
        assert!(
            picture_name(&mosaic).starts_with("Mosaic-"),
            "{}",
            picture_name(&mosaic)
        );
        assert_eq!(
            request_line(&mosaic).as_deref(),
            Some("Mosaic of 2 panels: M42, M43. Left out: No filter.")
        );
        // Setup shows the panel a run laid the canvas out around.
        let laid_out = Request {
            anchor: Some("M43".to_string()),
            ..mosaic.clone()
        };
        assert_eq!(
            request_line(&laid_out).as_deref(),
            Some(
                "Mosaic of 2 panels: M42, M43. The canvas is laid out around M43. Left out: No filter."
            )
        );
        // Targets named as panels are the ones a mosaic starts with.
        let named = |names: &[&str]| -> Vec<TargetSummary> {
            names
                .iter()
                .map(|name| TargetSummary {
                    name: name.to_string(),
                    channels: Vec::new(),
                })
                .collect()
        };
        assert_eq!(
            likely_panels(&named(&["IC 1805", "IC 1805 Panel 1", "IC 1805 Panel 2"])),
            ["IC 1805 Panel 1", "IC 1805 Panel 2"]
        );
        assert_eq!(likely_panels(&named(&["M42", "M43"])), ["M42", "M43"]);

        let none = Found {
            targets: Vec::new(),
            ..found
        };
        assert!(request_of(&inputs, &none, None, None, &[], CalibrationMode::Auto).is_none());
    }

    #[test]
    fn matched_calibration_is_counted_against_a_filters_lights() {
        assert_eq!(matched_words(Some(40), 40), "All");
        assert_eq!(matched_words(Some(30), 40), "30 of 40");
        assert_eq!(matched_words(Some(0), 40), "None");
        assert_eq!(matched_words(None, 40), "Not known");
    }

    #[test]
    fn calibration_frames_are_counted_by_kind_and_their_absence_is_said() {
        assert!(calibration_line(&CalibrationCounts::default()).starts_with("No calibration"));
        let line = calibration_line(&CalibrationCounts {
            bias: 30,
            dark: 1,
            dark_flat: 0,
            flat: 20,
        });
        assert_eq!(line, "Found 30 bias frames, 1 dark, 20 flats.");
    }

    #[test]
    fn a_run_is_described_one_line_a_filter() {
        let outcome = serde_json::json!({
            "channels": [{
                "filter": "Ha",
                "frames": 42,
                "accepted": 40,
                "exposure_seconds": 12_000.0,
                "calibration": {
                    "dark_master": "dark.fits",
                    "flat_master": "flat.fits",
                    "sessions": 1,
                    "warning": null,
                },
            }, {
                "filter": null,
                "frames": 3,
                "accepted": 3,
                "exposure_seconds": 180.0,
                "calibration": { "sessions": 1, "warning": "Stacked without calibration" },
            }],
            "failed": [{ "filter": "OIII", "error": "No frame has enough stars" }],
        });
        let rows = outcome_rows(&outcome);
        let cells: Vec<_> = rows.iter().map(StackRow::cells).collect();
        assert_eq!(
            cells,
            [
                ["Ha", "40 of 42 frames", "3 h 20 min", "Dark, flat", "None"],
                [
                    "No filter",
                    "3 of 3 frames",
                    "3 min 0 s",
                    "Not calibrated",
                    "None"
                ],
                ["OIII", "Not stacked", "", "", ""],
            ]
        );
        assert_eq!(rows[0].details, []);
        assert_eq!(
            rows[1].details,
            [("Calibration", "Stacked without calibration".to_string())]
        );
        assert_eq!(
            rows[2].details,
            [("Error", "No frame has enough stars".to_string())]
        );
    }

    #[test]
    fn the_last_run_is_described_by_the_stacks_it_built() {
        let run = |built: [bool; 2]| {
            serde_json::json!({ "channels": [
                { "filter": "Ha", "built": built[0] },
                { "filter": "OIII", "built": built[1] },
            ]})
        };
        assert_eq!(
            last_run_line(&run([true, true]), 0).unwrap(),
            "The last run built every stack."
        );
        assert_eq!(
            last_run_line(&run([false, true]), 0).unwrap(),
            "The last run built OIII."
        );
        assert!(last_run_line(&run([false, false]), 0)
            .unwrap()
            .starts_with("The last run found no new or changed frames"));
        assert_eq!(
            last_run_line(&serde_json::json!({ "channels": [] }), 0),
            None
        );
        // A run that recorded when it ended says how long ago that was.
        let mut timed = run([true, true]);
        timed["finished_at"] = 1_000.into();
        assert_eq!(
            last_run_line(&timed, 1_000 + 7_200).unwrap(),
            "The last run built every stack. Last run 2 hours ago."
        );
        assert_eq!(
            failure_line(
                &serde_json::json!({ "error": "No light frames were found", "finished_at": 1_000 }),
                1_060
            )
            .unwrap(),
            "The last run did not finish, 1 minute ago: No light frames were found. The table shows the run before it."
        );
    }

    #[test]
    fn setup_tells_whether_the_folders_changed_since_the_last_run() {
        let request = Request {
            inputs: vec![PathBuf::from("/frames")],
            target: Some("M42".into()),
            ..Request::default()
        };
        let seen = |files: usize, digest: &str| InputsSeen {
            files,
            digest: digest.to_string(),
            missing: Vec::new(),
        };
        let outcome = serde_json::json!({
            "request": request,
            "inputs": seen(84, "abc"),
            "channels": [],
        });
        // Until the folders have been looked at, nothing is claimed.
        let (line, wants) = folders_line(&request, Some(&outcome), None);
        assert!(
            line.starts_with("Looking at the folders") && !wants,
            "{line}"
        );
        let (line, wants) = folders_line(&request, Some(&outcome), Some(&seen(84, "abc")));
        assert!(
            line.starts_with("Up to date: 84 frame files") && !wants,
            "{line}"
        );
        // New frames, and frames written again.
        let (line, wants) = folders_line(&request, Some(&outcome), Some(&seen(87, "def")));
        assert!(
            line.starts_with("87 frame files now, 84 in the last run") && wants,
            "{line}"
        );
        let (line, wants) = folders_line(&request, Some(&outcome), Some(&seen(84, "def")));
        assert!(line.starts_with("Frame files changed") && wants, "{line}");
        // The folders were changed in Setup since the run.
        let moved = Request {
            inputs: vec![PathBuf::from("/frames"), PathBuf::from("/more")],
            ..request.clone()
        };
        let (line, wants) = folders_line(&moved, Some(&outcome), Some(&seen(84, "abc")));
        assert!(
            line.starts_with("The folders or choices changed") && wants,
            "{line}"
        );
        // A folder of another computer, as after a workspace is imported.
        let elsewhere = InputsSeen {
            missing: vec![PathBuf::from("/frames")],
            ..seen(0, "")
        };
        let (line, wants) = folders_line(&request, Some(&outcome), Some(&elsewhere));
        assert!(
            line.starts_with("/frames was not found") && !wants,
            "{line}"
        );
        // Folders that were never stacked here.
        let (line, wants) = folders_line(&request, None, Some(&seen(84, "abc")));
        assert!(line.starts_with("Not stacked yet") && wants, "{line}");
    }

    #[test]
    fn a_run_with_frame_selection_limits_is_up_to_date_once_its_record_is_read_back() {
        let request = Request {
            inputs: vec![PathBuf::from("/frames")],
            stacking: psf_stacking::workspace::StackingChoices {
                selection: psf_stacking::workspace::FrameSelection::levels()[1].1,
                ..Default::default()
            },
            ..Request::default()
        };
        let seen = InputsSeen {
            files: 12,
            digest: "abc".to_string(),
            missing: Vec::new(),
        };
        // As the record is written to disk and read back: a limit of 0.3
        // comes back as the f64 0.3.
        let written = serde_json::to_string(&serde_json::json!({
            "request": request,
            "inputs": seen,
            "channels": [],
        }))
        .unwrap();
        let outcome: serde_json::Value = serde_json::from_str(&written).unwrap();
        let (line, wants) = folders_line(&request, Some(&outcome), Some(&seen));
        assert!(line.starts_with("Up to date") && !wants, "{line}");
    }

    #[test]
    fn a_calibration_warning_is_cut_down_to_what_happened() {
        assert_eq!(
            brief_warning(
                "Session 1: Used masters built by other software \u{2014} bias: bias-a2.fits; \
                 dark: dark-91.fits. Session 2: Used masters built by other software \u{2014} \
                 bias: bias-ea.fits. Session 3: Left out darks that caught stray light \u{2014} \
                 dark: 1 frame(s), e.g. /frames/dark.fits. Their lights use the next match."
            ),
            "Used masters built by other software. Left out darks that caught stray light"
        );
        assert_eq!(
            brief_warning("Hot pixels suppressed in each light (no dark master to subtract them)"),
            "Hot pixels suppressed in each light (no dark master to subtract them)"
        );
    }

    #[test]
    fn a_finished_stack_explains_what_it_left_out() {
        let outcome = serde_json::json!({
            "channels": [{
                "filter": "OIII",
                "frames": 5,
                "accepted": 2,
                "rejected": [
                    { "path": "a.fits", "reason": "rotation deviation 19.9deg exceeds 10.0deg" },
                    { "path": "b.fits", "reason": "too few stars" },
                    { "path": "c.fits", "reason": "rotation deviation 58.1deg exceeds 10.0deg" },
                ],
                "exposure_seconds": 600.0,
                "calibration": { "sessions": 0, "warning": null },
                "notes": ["Every frame was stacked again: calibration changed"],
            }, {
                "filter": "Ha",
                "frames": 2,
                "accepted": 1,
                "rejected": [{ "path": "d.fits", "reason": "too few stars" }],
                "exposure_seconds": 300.0,
                "calibration": {
                    "sessions": 3,
                    "masters_signature": "bias=b1.fits;dark=none;dark_flat=none;flat=f1.fits||\
                                          bias=b1.fits;dark=d2.fits;dark_flat=none;flat=f2.fits",
                    "warning": null,
                },
            }],
            "failed": [],
            "calibration_frames": { "bias": 0, "dark": 20, "dark_flat": 0, "flat": 30 },
        });
        let rows = outcome_rows(&outcome);
        assert_eq!(
            rows[0].cells(),
            [
                "OIII",
                "2 of 5 frames",
                "10 min 0 s",
                "Not calibrated",
                "3 frames"
            ]
        );
        assert_eq!(
            rows[0].details,
            [
                (
                    "Calibration",
                    "The calibration frames in the chosen folders do not make a set that \
                     matches these lights"
                        .to_string()
                ),
                (
                    "Left out",
                    "2 frames: rotation deviation 19.9deg exceeds 10.0deg".to_string()
                ),
                ("Left out", "1 frame: too few stars".to_string()),
                (
                    "Note",
                    "Every frame was stacked again: calibration changed".to_string()
                ),
            ]
        );
        assert_eq!(
            rows[1].cells(),
            [
                "Ha",
                "1 of 2 frames",
                "5 min 0 s",
                "Bias, dark, flat, 3 sets of masters",
                "1 frame"
            ]
        );
        assert_eq!(
            rows[1].details,
            [("Left out", "1 frame: too few stars".to_string())]
        );
    }
}
