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

use super::panes::{CONTROL, QUIET, TEXT};
use super::Studio;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, PathPromptOptions, SharedString};
use psf_stacking::calibration::CalibrationMode;
use psf_stacking::concurrency::Stop;
use psf_stacking::workspace::{
    display_target, CalibrationCounts, ChannelSummary, InputsSeen, Request, RunOptions,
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
    /// Why the calibration frames could not be matched to the lights.
    pub unmatched: Option<String>,
    pub calibration: CalibrationCounts,
    /// Frame files whose header could not be read.
    pub unreadable: usize,
    /// Frame files that are neither lights nor calibration frames.
    pub other: usize,
    /// Frame files in folders named for rejects, which are not read.
    pub set_aside: usize,
}

/// A scan of the chosen folders, on a thread of its own.
struct Scanning {
    /// Headers read, of how many.
    read: (usize, usize),
    found: Option<Found>,
}

/// The start page's state for a picture from light frames.
#[derive(Default)]
pub struct Stacking {
    /// The folders and files a person chose.
    inputs: Vec<PathBuf>,
    scan: Option<(Arc<Mutex<Scanning>>, Stop)>,
    /// The target a person chose among those the scan found. Without one,
    /// the target with the most frames is stacked.
    target: Option<String>,
    /// The chosen target's filters a person left out
    /// ([`Request::leave_out`]).
    leave_out: Vec<String>,
    /// How the lights are calibrated.
    calibration: CalibrationMode,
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
fn exposure_words(seconds: f64) -> String {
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
        CalibrationMode::Auto => "Automatic: Studio applies every master it can build from the matching frames. It leaves a flat out when there is no bias or dark master to apply with it, because a flat applied alone damages the stack.",
        CalibrationMode::On => "Every master: Studio applies every master it can build, including a flat with no bias or dark master. A filter whose calibration cannot be built is not stacked.",
        CalibrationMode::Off => "Off: Studio stacks the lights as they are and applies no calibration frames.",
    }
}

/// What a picture's request chose besides its folders, for Setup: the
/// filters left out and a calibration other than automatic. `None` when
/// it chose neither.
pub(super) fn request_line(request: &Request) -> Option<String> {
    let mut chosen = Vec::new();
    if !request.leave_out.is_empty() {
        chosen.push(format!(
            "Filters left out of this picture: {}.",
            request.leave_out.join(", ")
        ));
    }
    match request.calibration {
        CalibrationMode::Auto => {}
        CalibrationMode::On => chosen.push("Calibration: every master.".to_string()),
        CalibrationMode::Off => chosen.push("Calibration: off.".to_string()),
    }
    (!chosen.is_empty()).then(|| chosen.join(" "))
}

/// The request the start page's choices make for the scan's `found`
/// frames: `target`, or the target with the most frames, without the
/// filters in `leave_out` that the target has. `None` when the scan found
/// no lights.
pub(super) fn request_of(
    inputs: &[PathBuf],
    found: &Found,
    target: Option<&str>,
    leave_out: &[String],
    calibration: CalibrationMode,
) -> Option<(Request, usize)> {
    let at = target
        .and_then(|wanted| {
            found
                .targets
                .iter()
                .position(|target| target.name.eq_ignore_ascii_case(wanted))
        })
        .unwrap_or(0);
    let chosen = found.targets.get(at)?;
    let mut request = Request {
        inputs: inputs.to_vec(),
        target: Some(chosen.name.clone()),
        calibration,
        leave_out: Vec::new(),
    };
    request.leave_out = chosen
        .channels
        .iter()
        .map(filter_label)
        .filter(|label| {
            leave_out
                .iter()
                .any(|left_out| left_out.eq_ignore_ascii_case(label))
        })
        .map(str::to_string)
        .collect();
    Some((request, at))
}

/// The calibration frames a scan found, as a sentence.
pub(super) fn calibration_line(counts: &CalibrationCounts) -> String {
    if counts.total() == 0 {
        return "No calibration frames were found: the lights are stacked without calibration."
            .to_string();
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
    format!(
        "Calibration frames: {}. Studio matches them to each light by camera, gain, offset, temperature, exposure and filter.",
        kinds.join(", ")
    )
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
    let identity: String = hash
        .finalize()
        .iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let stem = if target.is_empty() { "stack" } else { target };
    format!("{stem}-{identity}")
}

/// Stacks `request` in the workspace at `root`, then prepares the picture
/// from the stacks. A run that changes no stack leaves a picture that is
/// already prepared as it is. `run` shows what is being done, and stops the
/// work when a person asks.
fn stack_and_prepare(
    host: &psf_studio_core::tools::host::LocalHost,
    request: &Request,
    options: RunOptions,
    root: &Path,
    store: &Path,
    document: &Path,
    run: &Arc<Mutex<super::tools::Run>>,
) -> Result<(), String> {
    let done = stack_and_prepare_once(host, request, options, root, store, document, run);
    // Setup shows a run that did not finish until one does. A run a
    // person stopped is not a failure.
    let failure = root.join(FAILURE_FILE);
    match &done {
        Err(error) if error != psf_stacking::workspace::STOPPED && root.is_dir() => {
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
    root: &Path,
    store: &Path,
    document: &Path,
    run: &Arc<Mutex<super::tools::Run>>,
) -> Result<(), String> {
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
        let outcome = Workspace::at(root).run(request, options, &stop, &mut |line| {
            super::tools::set_line(run, &line)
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
    let files = outcome.stack_files();
    let splits: Vec<_> = files
        .iter()
        .map(|file| super::open::split_of_file(file, &BTreeMap::new()))
        .collect();
    // The stack files are named for the target and a filter; the picture
    // is named for the target. Lights with no OBJECT header leave the
    // picture the title a stack file gives it.
    let title = (!outcome.target.is_empty()).then_some(outcome.target.as_str());
    let choices = super::open::FileChoices {
        splits: &splits,
        marks: &psf_studio_core::prepare::FileMarks::default(),
        roles: &BTreeMap::new(),
        title,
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
        let outcome = self.stacking.outcome_reads + self.stacking.choices + usize::from(checked);
        match &self.stacking.scan {
            Some((scan, _)) => {
                let scan = scan.lock().expect("frame scan");
                (scan.read.0, scan.read.1, scan.found.is_some(), outcome)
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
        self.stacking.leave_out.clear();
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

    /// The request the start page's choices make, once the scan has found
    /// lights.
    pub(super) fn frames_request(&self) -> Option<Request> {
        let (scan, _) = self.stacking.scan.as_ref()?;
        let scan = scan.lock().expect("frame scan");
        request_of(
            &self.stacking.inputs,
            scan.found.as_ref()?,
            self.stacking.target.as_deref(),
            &self.stacking.leave_out,
            self.stacking.calibration,
        )
        .map(|(request, _)| request)
    }

    /// Reads the headers of the frames in `inputs` on a thread of its own,
    /// and matches the calibration frames to the lights. The start page
    /// shows what is found. A scan under way is stopped.
    pub(super) fn scan_frames(&mut self, inputs: Vec<PathBuf>) {
        if let Some((_, stop)) = self.stacking.scan.take() {
            stop.request();
        }
        self.stacking.inputs = inputs.clone();
        self.stacking.choices += 1;
        if inputs.is_empty() {
            return;
        }
        let scanning = Arc::new(Mutex::new(Scanning {
            read: (0, 0),
            found: None,
        }));
        let stop = Stop::new();
        self.stacking.scan = Some((scanning.clone(), stop.clone()));
        std::thread::spawn(move || {
            let scan = psf_stacking::workspace::scan(&inputs, &stop, &mut |read, total| {
                scanning.lock().expect("frame scan").read = (read, total);
            });
            if stop.requested() {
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
                inputs: (0..inputs.len())
                    .map(|input| scan.frames_in(input))
                    .collect(),
                unmatched,
                calibration: scan.calibration_counts(),
                unreadable: scan.unreadable.len(),
                other: scan.other,
                set_aside: scan.set_aside,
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
        self.start_stacking(request, RunOptions::default(), store, document)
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
            ..RunOptions::default()
        };
        self.start_stacking(request, options, store, document)
    }

    fn start_stacking(
        &mut self,
        request: Request,
        options: RunOptions,
        store: PathBuf,
        document: PathBuf,
    ) -> bool {
        let root = workspace_folder(&store);
        let host = self.tool_host();
        let opens = Some((store.clone(), document.clone()));
        self.stacking.outcome_stale = true;
        self.start_job(opens, move |run| {
            stack_and_prepare(&host, &request, options, &root, &store, &document, run)
        })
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
            "request": scan.found.as_ref().and_then(|found| request_of(
                &self.stacking.inputs,
                found,
                self.stacking.target.as_deref(),
                &self.stacking.leave_out,
                self.stacking.calibration,
            )).map(|(request, _)| request),
            "found": scan.found.as_ref().map(|found| serde_json::json!({
                "targets": found.targets,
                "frames_in_inputs": found.inputs,
                "unmatched": found.unmatched,
                "calibration": found.calibration,
                "unreadable": found.unreadable,
                "other": found.other,
                "set_aside": found.set_aside,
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
            div()
                .flex()
                .gap_2()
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
                "Add the folders with one target's light frames and its bias frames, darks and flats, as FITS or XISF files. Studio sorts the frames by their headers and shows what it found. You choose the target, the filters and the calibration, and Studio stacks each filter and opens the stacks as a new picture. The frames are read where they are and are not changed.",
            )
            .into_any_element(),
        );
        if self.stacking.inputs.is_empty() {
            return rows;
        }
        let (read, found) = match &self.stacking.scan {
            Some((scan, _)) => {
                let scan = scan.lock().expect("frame scan");
                (scan.read, scan.found.clone())
            }
            None => ((0, 0), None),
        };
        for (index, input) in self.stacking.inputs.iter().enumerate() {
            let frames = found
                .as_ref()
                .and_then(|found| found.inputs.get(index))
                .map(|(lights, calibration)| {
                    format!(
                        "{} · {}",
                        count(*lights, "light frame", "light frames"),
                        count(*calibration, "calibration frame", "calibration frames")
                    )
                });
            let path = input.clone();
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(CONTROL))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(SharedString::from(input.display().to_string()))
                            .children(frames.map(|frames| Self::note(SharedString::from(frames)))),
                    )
                    .child(div().flex_none().text_xs().child(Self::act(
                        "Remove",
                        ("start-frames-remove", index),
                        false,
                        cx,
                        move |this| this.remove_frame_input(&path),
                    )))
                    .into_any_element(),
            );
        }
        let Some(found) = found else {
            rows.push(
                div()
                    .child(SharedString::from(if read.1 > 0 && read.0 >= read.1 {
                        "Matching the calibration frames to the lights".to_string()
                    } else {
                        format!("Reading frame headers: {} of {}", read.0, read.1)
                    }))
                    .into_any_element(),
            );
            return rows;
        };
        let chosen = request_of(
            &self.stacking.inputs,
            &found,
            self.stacking.target.as_deref(),
            &self.stacking.leave_out,
            self.stacking.calibration,
        );
        let Some((request, at)) = chosen else {
            rows.push(
                div()
                    .child("No light frames were found in these folders.")
                    .into_any_element(),
            );
            rows.extend(Self::scan_notes(&found));
            return rows;
        };
        let target = &found.targets[at];
        let choice = |label: &'static str, controls: gpui::Div| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .pt_1()
                .child(
                    div()
                        .w(px(80.0))
                        .flex_none()
                        .text_xs()
                        .text_color(rgb(QUIET))
                        .child(label),
                )
                .child(controls.flex().flex_wrap().gap_1().text_xs())
        };
        if found.targets.len() > 1 {
            let buttons = found.targets.iter().enumerate().map(|(index, other)| {
                let name = other.name.clone();
                Self::act(
                    SharedString::from(format!(
                        "{} · {}",
                        capitalized(display_target(&other.name)),
                        count(other.frames(), "frame", "frames")
                    )),
                    ("start-target", index),
                    index == at,
                    cx,
                    move |this| this.choose_frames_target(&name),
                )
            });
            rows.push(choice("Target", div().children(buttons)).into_any_element());
        }
        rows.push(
            div()
                .pt_1()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(SharedString::from(format!(
                    "{}: {}, {}",
                    capitalized(display_target(&target.name)),
                    count(target.frames(), "light frame", "light frames"),
                    exposure_words(target.exposure_seconds())
                )))
                .into_any_element(),
        );

        // A row for each filter: its lights, the lights each kind of
        // calibration frame matches, and whether it is stacked.
        let cell = |text: SharedString, width: f32| div().w(px(width)).flex_none().child(text);
        let header = div()
            .flex()
            .gap_3()
            .pb_1()
            .text_color(rgb(QUIET))
            .border_b_1()
            .border_color(rgb(CONTROL))
            .children(
                FILTER_COLUMNS
                    .into_iter()
                    .zip(FILTER_COLUMN_WIDTHS)
                    .map(|(name, width)| cell(name.into(), width)),
            );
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
            let buttons = [("Stack", false), ("Leave out", true)]
                .into_iter()
                .enumerate()
                .map(|(side, (words, leaves))| {
                    let label = label.clone();
                    Self::act(
                        words,
                        ("start-filter", index * 2 + side),
                        out == leaves,
                        cx,
                        move |this| this.leave_filter_out(&label, leaves),
                    )
                })
                .collect::<Vec<_>>();
            let mut line = div()
                .flex()
                .items_center()
                .gap_3()
                .py_1()
                .border_b_1()
                .border_color(rgb(CONTROL));
            if out {
                line = line.text_color(rgb(QUIET));
            }
            line.children(
                cells
                    .into_iter()
                    .zip(FILTER_COLUMN_WIDTHS)
                    .map(|(text, width)| cell(text.into(), width)),
            )
            // The buttons keep their own color in a row that is left out.
            .child(
                div()
                    .flex()
                    .gap_1()
                    .text_xs()
                    .text_color(rgb(TEXT))
                    .children(buttons),
            )
        });
        let filters: Vec<_> = filters.collect();
        rows.push(
            div()
                .flex()
                .flex_col()
                .child(header)
                .children(filters)
                .into_any_element(),
        );
        rows.push(
            Self::note(match &found.unmatched {
                Some(why) => SharedString::from(format!(
                    "The calibration frames could not be matched to the lights before stacking: {why}"
                )),
                None => SharedString::from(format!(
                    "Bias, Darks and Flats show how many of a filter's lights have matching calibration frames. {}",
                    calibration_line(&found.calibration)
                )),
            })
            .into_any_element(),
        );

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
        rows.push(choice("Calibration", div().children(modes)).into_any_element());
        rows.push(Self::note(calibration_help(self.stacking.calibration)).into_any_element());

        let ready = stacked.0 > 0;
        let name = super::open::file_name(&picture_name(&request));
        let exists = super::open::pictures_folder()
            .join(format!("{name}.pgtiles"))
            .is_file();
        let summary = if !ready {
            "Every filter is left out. Choose at least one filter to stack.".to_string()
        } else {
            format!(
                "Stacks {} of {}, {}.{}",
                count(stacked.1, "light frame", "light frames"),
                count(stacked.0, "filter", "filters"),
                exposure_words(stacked.2),
                if exists {
                    " You stacked these folders before: Studio updates that picture's stacks and keeps its edits."
                } else {
                    ""
                }
            )
        };
        let stack = Self::button("Stack and open", "start-stack", false);
        rows.push(Self::note(SharedString::from(summary)).into_any_element());
        rows.push(
            div()
                .flex()
                .child(if ready {
                    stack
                        .flex_none()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // When a run is under way the top bar gives the
                            // reason this one did not start.
                            this.stack_frames(request.clone());
                            cx.notify();
                        }))
                } else {
                    // Disabled until a filter is stacked.
                    stack.flex_none().cursor_default().opacity(0.45)
                })
                .into_any_element(),
        );
        rows.extend(Self::scan_notes(&found));
        rows
    }

    /// Notes on the frame files a scan left out.
    fn scan_notes(found: &Found) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if found.unreadable > 0 {
            rows.push(
                Self::note(SharedString::from(format!(
                    "{} could not be read and {} left out.",
                    count(found.unreadable, "file", "files"),
                    if found.unreadable == 1 { "is" } else { "are" }
                )))
                .into_any_element(),
            );
        }
        if found.set_aside > 0 {
            rows.push(
                Self::note(SharedString::from(format!(
                    "{} in folders named for rejects, such as LIGHT_REJECT, {} left out. To stack them, add that folder too.",
                    count(found.set_aside, "frame", "frames"),
                    if found.set_aside == 1 { "is" } else { "are" }
                )))
                .into_any_element(),
            );
        }
        if found.other > 0 {
            rows.push(
                Self::note(SharedString::from(format!(
                    "{} neither light frames nor calibration frames, such as stacks, and {} left out.",
                    if found.other == 1 {
                        "1 file is".to_string()
                    } else {
                        format!("{} files are", found.other)
                    },
                    if found.other == 1 { "is" } else { "are" }
                )))
                .into_any_element(),
            );
        }
        rows
    }

    /// Setup's block for a picture stacked here: the folders it reads, how
    /// each filter's stack was built, and **Update stacks**. `None` for any
    /// other picture.
    pub(super) fn setup_stacking_block(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let request = self.stacking_request()?;
        let folders: Vec<AnyElement> = request
            .inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let path = input.clone();
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .child(SharedString::from(input.display().to_string())),
                    )
                    .child(div().flex_none().text_xs().child(Self::act(
                        "Remove",
                        ("setup-stacking-remove", index),
                        false,
                        cx,
                        move |this| {
                            if let Err(why) = this
                                .change_stacking_folders(Vec::new(), std::slice::from_ref(&path))
                            {
                                this.say(&why);
                            }
                        },
                    )))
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
        let failure = self
            .stacking
            .failure
            .as_ref()
            .and_then(|failure| failure_line(failure, now))
            .map(|line| div().child(SharedString::from(line)));
        let seen = self.stacking_folders_seen();
        let (folders_line, wants_run) = folders_line(&request, outcome, seen.as_ref());
        let add = |label: &'static str, id: &'static str, folders: bool| {
            Self::button(label, id, false).on_click(cx.listener(move |this, _, _, cx| {
                this.pick_stacking_folders(folders, cx);
                cx.notify();
            }))
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::heading("Light frames: the folders this picture is stacked from"))
                .children(folders)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .py_1()
                        .text_xs()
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
                .children(request_line(&request).map(|line| Self::note(SharedString::from(line))))
                .child(div().child(SharedString::from(folders_line)))
                .children(failure)
                .children(table)
                .children(last_run)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .pt_1()
                        .child(Self::act(
                            "Update stacks",
                            "setup-update-stacks",
                            wants_run,
                            cx,
                            |this| {
                                this.update_stacks(false);
                            },
                        ))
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
                    "Update stacks reads the folders again. New light frames are added to the stack of their filter, a stack whose frames or calibration frames changed is built again, and the picture is prepared again with its edits kept. A stack with nothing new is left as it is. Stack everything again builds every stack from every frame, and keeps the masters whose calibration frames did not change.",
                ))
                .into_any_element(),
        )
    }
}

/// The widths of the columns of Setup's table of stacks.
const STACK_COLUMN_WIDTHS: [f32; 5] = [90.0, 130.0, 110.0, 260.0, 90.0];

/// The start page's table of a target's filters, before the buttons that
/// stack a filter or leave it out.
const FILTER_COLUMNS: [&str; 6] = ["Filter", "Lights", "Exposure", "Bias", "Darks", "Flats"];
const FILTER_COLUMN_WIDTHS: [f32; 6] = [100.0, 50.0, 90.0, 65.0, 65.0, 65.0];

impl Studio {
    /// Setup's table of a picture's stacks: a row for each filter, and
    /// under a row what needs saying about it.
    fn stacks_table(rows: &[StackRow]) -> AnyElement {
        let cells = |cells: [&str; 5], muted: bool| {
            let mut line = div().flex().gap_3();
            if muted {
                line = line.text_color(rgb(QUIET));
            }
            line.children(
                cells
                    .into_iter()
                    .zip(STACK_COLUMN_WIDTHS)
                    .map(|(cell, width)| {
                        div()
                            .w(px(width))
                            .flex_none()
                            .child(SharedString::from(cell.to_string()))
                    }),
            )
        };
        div()
            .flex()
            .flex_col()
            .py_1()
            .child(
                cells(STACK_COLUMNS, true)
                    .pb_1()
                    .border_b_1()
                    .border_color(rgb(CONTROL)),
            )
            .children(rows.iter().map(|row| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(CONTROL))
                    .child(cells(row.cells(), false))
                    .children(row.details.iter().map(|(about, detail)| {
                        div()
                            .flex()
                            .gap_3()
                            .text_color(rgb(QUIET))
                            .child(
                                div()
                                    .w(px(STACK_COLUMN_WIDTHS[0]))
                                    .flex_none()
                                    .child(SharedString::from(*about)),
                            )
                            .child(div().child(SharedString::from(detail.clone())))
                    }))
            }))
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
                "{} is not on this computer, so the stacks cannot be updated. Connect the disk it is on, or add the folder where its frames are now and remove this one.",
                missing.display()
            ),
            false,
        );
    }
    let Some(outcome) = outcome else {
        return (
            "These folders have not been stacked yet. Click Update stacks to stack them."
                .to_string(),
            true,
        );
    };
    // A record written before runs kept their request has none.
    let ran_with = &outcome["request"];
    if !ran_with.is_null() && serde_json::to_value(request).ok().as_ref() != Some(ran_with) {
        return (
            "The folders or the choices changed since the last run. Click Update stacks to stack from them as they are now."
                .to_string(),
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
                "The folders have the {} the last run read: the stacks are up to date.",
                count(seen.files, "frame file", "frame files")
            ),
            false,
        );
    }
    let now = seen.files as u64;
    (
        if now == then {
            "Frame files in the folders changed since the last run. Click Update stacks to stack them."
                .to_string()
        } else {
            format!(
                "The folders have {} now, and the last run read {then}. Click Update stacks to stack from the folders as they are now.",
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
        "The last run left every stack as it was: no frames were added, removed or changed."
            .to_string()
    } else if built.len() == channels.len() {
        "The last run built every stack.".to_string()
    } else {
        format!(
            "The last run built {} and left the other stacks as they were.",
            built.join(", ")
        )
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
            unmatched: None,
            calibration: CalibrationCounts::default(),
            unreadable: 0,
            other: 0,
            set_aside: 0,
        }
    }

    #[test]
    fn the_choices_on_the_start_page_make_the_request() {
        let found = found();
        let inputs = [PathBuf::from("/frames")];
        // With nothing chosen, the target with the most frames is stacked.
        let (request, at) = request_of(&inputs, &found, None, &[], CalibrationMode::Auto).unwrap();
        assert_eq!((request.target.as_deref(), at), (Some("M42"), 0));
        assert!(request.leave_out.is_empty());

        // A filter left out is one of the chosen target's, under the name
        // the request knows it by. Another target's is not carried over.
        let left_out = ["ha".to_string(), "no filter".to_string(), "SII".to_string()];
        let (request, _) = request_of(
            &inputs,
            &found,
            Some("m42"),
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
        let (other, at) =
            request_of(&inputs, &found, Some("M43"), &[], CalibrationMode::Auto).unwrap();
        assert_eq!((other.target.as_deref(), at), (Some("M43"), 1));

        // A picture without one of the filters is another picture.
        let whole = request_of(&inputs, &found, Some("M42"), &[], CalibrationMode::Auto)
            .unwrap()
            .0;
        assert_ne!(picture_name(&whole), picture_name(&request));

        assert_eq!(request_line(&whole), None);
        assert_eq!(
            request_line(&request).as_deref(),
            Some("Filters left out of this picture: Ha, No filter. Calibration: off.")
        );

        let none = Found {
            targets: Vec::new(),
            ..found
        };
        assert!(request_of(&inputs, &none, None, &[], CalibrationMode::Auto).is_none());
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
        assert!(
            line.starts_with("Calibration frames: 30 bias frames, 1 dark, 20 flats."),
            "{line}"
        );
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
            "The last run built OIII and left the other stacks as they were."
        );
        assert!(last_run_line(&run([false, false]), 0)
            .unwrap()
            .starts_with("The last run left every stack as it was"));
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
            line.contains("the 84 frame files the last run read") && !wants,
            "{line}"
        );
        // New frames, and frames written again.
        let (line, wants) = folders_line(&request, Some(&outcome), Some(&seen(87, "def")));
        assert!(
            line.contains("87 frame files now") && line.contains("read 84") && wants,
            "{line}"
        );
        let (line, wants) = folders_line(&request, Some(&outcome), Some(&seen(84, "def")));
        assert!(
            line.starts_with("Frame files in the folders changed") && wants,
            "{line}"
        );
        // The folders were changed in Setup since the run.
        let moved = Request {
            inputs: vec![PathBuf::from("/frames"), PathBuf::from("/more")],
            ..request.clone()
        };
        let (line, wants) = folders_line(&moved, Some(&outcome), Some(&seen(84, "abc")));
        assert!(
            line.starts_with("The folders or the choices changed") && wants,
            "{line}"
        );
        // A folder of another computer, as after a workspace is imported.
        let elsewhere = InputsSeen {
            missing: vec![PathBuf::from("/frames")],
            ..seen(0, "")
        };
        let (line, wants) = folders_line(&request, Some(&outcome), Some(&elsewhere));
        assert!(
            line.starts_with("/frames is not on this computer") && !wants,
            "{line}"
        );
        // Folders that were never stacked here.
        let (line, wants) = folders_line(&request, None, Some(&seen(84, "abc")));
        assert!(
            line.contains("have not been stacked yet") && wants,
            "{line}"
        );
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
