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

use super::panes::{CONTROL, QUIET};
use super::Studio;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, PathPromptOptions, SharedString};
use psf_stacking::concurrency::Stop;
use psf_stacking::workspace::{
    display_target, CalibrationCounts, Request, RunOptions, TargetSummary, Workspace,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The file in a stacking workspace that records how its last run went.
const OUTCOME_FILE: &str = "outcome.json";

/// The stacking workspace of the picture whose store is `store`.
pub(super) fn workspace_folder(store: &Path) -> PathBuf {
    store.with_extension("stacking")
}

/// Whether the picture whose store is `store` was stacked by Studio.
pub(super) fn is_stacked_here(store: &Path) -> bool {
    Workspace::at(workspace_folder(store)).request().is_some()
}

/// What the scan of the chosen folders found.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Found {
    pub targets: Vec<TargetSummary>,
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
    /// How the last run of each picture's workspace went, read from its
    /// folder for Setup.
    outcome: Option<(PathBuf, Option<serde_json::Value>)>,
    /// How many times `outcome` was read, so the window is drawn again
    /// when a run replaces it.
    outcome_reads: usize,
    /// A run was started since `outcome` was read: it is read again when
    /// the run ends.
    outcome_stale: bool,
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

/// A target's lights, one filter after another: `Ha 40 frames, 3 h 20 min`.
pub(super) fn channels_line(target: &TargetSummary) -> String {
    target
        .channels
        .iter()
        .map(|channel| {
            format!(
                "{} {}, {}",
                channel
                    .filter
                    .as_deref()
                    .unwrap_or(if channel.one_shot_color {
                        "One-shot color"
                    } else {
                        "No filter"
                    }),
                count(channel.frames, "frame", "frames"),
                exposure_words(channel.exposure_seconds)
            )
        })
        .collect::<Vec<_>>()
        .join(" · ")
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
/// characters that tell this choice of folders from another.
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
        let outcome = Workspace::at(root).run(request, RunOptions::default(), &stop, &mut |line| {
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
    super::open::prepare_files_titled(host, &files, &splits, &[], title, store, document, run)
        .map_err(|error| {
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
        let outcome = self.stacking.outcome_reads;
        match &self.stacking.scan {
            Some((scan, _)) => {
                let scan = scan.lock().expect("frame scan");
                (scan.read.0, scan.read.1, scan.found.is_some(), outcome)
            }
            None => (0, 0, false, outcome),
        }
    }

    /// Asks which folders hold the frames, then reads their headers.
    pub(super) fn pick_frames(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(folders))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.scan_frames(folders);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the headers of the frames in `inputs` on a thread of its own.
    /// The start page shows what is found. A scan under way is stopped.
    pub(super) fn scan_frames(&mut self, inputs: Vec<PathBuf>) {
        if let Some((_, stop)) = self.stacking.scan.take() {
            stop.request();
        }
        self.stacking.inputs = inputs.clone();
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
            scanning.lock().expect("frame scan").found = Some(Found {
                targets: scan.targets(),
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
        self.start_stacking(request, store, document)
    }

    /// Reads the open picture's folders again, adds the new frames to its
    /// stacks and prepares the picture again. Returns whether the run
    /// started; a picture that was not stacked here starts none.
    pub(super) fn update_stacks(&mut self) -> bool {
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
        self.start_stacking(request, store, document)
    }

    fn start_stacking(&mut self, request: Request, store: PathBuf, document: PathBuf) -> bool {
        let root = workspace_folder(&store);
        let host = self.tool_host();
        let opens = Some((store.clone(), document.clone()));
        self.stacking.outcome_stale = true;
        self.start_job(opens, move |run| {
            stack_and_prepare(&host, &request, &root, &store, &document, run)
        })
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
        }
        if self.setup_open {
            self.read_stacking_outcome();
        }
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
        let outcome = std::fs::read(workspace_folder(&store).join(OUTCOME_FILE))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok());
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
            "found": scan.found.as_ref().map(|found| serde_json::json!({
                "targets": found.targets,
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
        serde_json::json!({
            "inputs": request.inputs,
            "target": request.target,
            "calibration": request.calibration,
            "last_run": self.stacking.outcome.as_ref().and_then(|(_, outcome)| outcome.clone()),
        })
    }

    /// The start page's block for a picture from light frames: the button
    /// that chooses the folders, and what the scan of them found, with a
    /// button for each target.
    pub(super) fn stacking_block(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            div()
                .flex()
                .child(Self::act(
                    "Choose folders of frames…",
                    "start-frames",
                    false,
                    cx,
                    |_| {},
                ))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.pick_frames(cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
        rows.push(
            Self::note(
                "Choose the folders with one target's light frames and its bias frames, darks and flats, as FITS or XISF files. Studio sorts the frames by their headers, calibrates the lights with the calibration frames that match them, stacks each filter and opens the stacks as a new picture. The frames are read where they are and are not changed.",
            )
            .into_any_element(),
        );
        let Some((scan, _)) = &self.stacking.scan else {
            return rows;
        };
        let (read, found) = {
            let scan = scan.lock().expect("frame scan");
            (scan.read, scan.found.clone())
        };
        let folders = self
            .stacking
            .inputs
            .iter()
            .map(|input| input.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        rows.push(Self::note(SharedString::from(format!("Chosen: {folders}"))).into_any_element());
        let Some(found) = found else {
            rows.push(
                div()
                    .child(SharedString::from(format!(
                        "Reading frame headers: {} of {}",
                        read.0, read.1
                    )))
                    .into_any_element(),
            );
            return rows;
        };
        if found.targets.is_empty() {
            rows.push(
                div()
                    .child("No light frames were found in these folders.")
                    .into_any_element(),
            );
        }
        for (index, target) in found.targets.iter().enumerate() {
            let request = Request {
                inputs: self.stacking.inputs.clone(),
                target: Some(target.name.clone()),
                ..Request::default()
            };
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(CONTROL))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(
                                SharedString::from(format!(
                                    "{}: {}, {}",
                                    capitalized(display_target(&target.name)),
                                    count(target.frames(), "light frame", "light frames"),
                                    exposure_words(target.exposure_seconds())
                                )),
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(QUIET))
                                    .child(SharedString::from(channels_line(target))),
                            ),
                    )
                    .child(Self::act(
                        "Stack and open",
                        ("start-stack", index),
                        false,
                        cx,
                        move |this| {
                            // When a run is under way the top bar says this
                            // one did not start.
                            this.stack_frames(request.clone());
                        },
                    ))
                    .into_any_element(),
            );
        }
        rows.push(
            Self::note(SharedString::from(calibration_line(&found.calibration))).into_any_element(),
        );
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
                    "{} in folders named for rejects, such as LIGHT_REJECT, {} left out. To stack them, choose that folder too.",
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
            .map(|input| {
                Self::note(SharedString::from(input.display().to_string())).into_any_element()
            })
            .collect();
        let rows = self
            .stacking
            .outcome
            .as_ref()
            .and_then(|(_, outcome)| outcome.as_ref())
            .map(outcome_rows)
            .unwrap_or_default();
        let table = (!rows.is_empty()).then(|| Self::stacks_table(&rows));
        let last_run = self
            .stacking
            .outcome
            .as_ref()
            .and_then(|(_, outcome)| outcome.as_ref())
            .and_then(last_run_line)
            .map(|line| Self::note(SharedString::from(line)));
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(Self::heading("Light frames: the folders this picture is stacked from"))
                .children(folders)
                .children(table)
                .children(last_run)
                .child(div().flex().pt_1().child(Self::act(
                    "Update stacks",
                    "setup-update-stacks",
                    false,
                    cx,
                    |this| {
                        this.update_stacks();
                    },
                )))
                .child(Self::note(
                    "Update stacks reads the folders again. New light frames are added to the stack of their filter, a stack whose frames or calibration frames changed is built again, and the picture is prepared again with its edits kept. A stack with nothing new is left as it is.",
                ))
                .into_any_element(),
        )
    }
}

/// The widths of the columns of Setup's table of stacks.
const STACK_COLUMN_WIDTHS: [f32; 5] = [90.0, 130.0, 110.0, 260.0, 90.0];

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

/// What the last run did to the stacks: which it built, or that it left
/// every stack as it was.
pub(super) fn last_run_line(outcome: &serde_json::Value) -> Option<String> {
    let channels = outcome["channels"].as_array()?;
    if channels.is_empty() {
        return None;
    }
    let built: Vec<&str> = channels
        .iter()
        .filter(|channel| channel["built"].as_bool().unwrap_or(false))
        .map(|channel| channel["filter"].as_str().unwrap_or("No filter"))
        .collect();
    Some(if built.is_empty() {
        "The last run left every stack as it was: no frames were added, removed or changed."
            .to_string()
    } else if built.len() == channels.len() {
        "The last run built every stack.".to_string()
    } else {
        format!(
            "The last run built {} and left the other stacks as they were.",
            built.join(", ")
        )
    })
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
    use psf_stacking::workspace::ChannelSummary;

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
    fn a_target_is_described_one_filter_after_another() {
        let target = TargetSummary {
            name: "M42".into(),
            channels: vec![
                ChannelSummary {
                    filter: Some("Ha".into()),
                    frames: 40,
                    exposure_seconds: 12_000.0,
                    one_shot_color: false,
                },
                ChannelSummary {
                    filter: None,
                    frames: 1,
                    exposure_seconds: 90.0,
                    one_shot_color: true,
                },
            ],
        };
        assert_eq!(
            channels_line(&target),
            "Ha 40 frames, 3 h 20 min · One-shot color 1 frame, 1 min 30 s"
        );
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
            last_run_line(&run([true, true])).unwrap(),
            "The last run built every stack."
        );
        assert_eq!(
            last_run_line(&run([false, true])).unwrap(),
            "The last run built OIII and left the other stacks as they were."
        );
        assert!(last_run_line(&run([false, false]))
            .unwrap()
            .starts_with("The last run left every stack as it was"));
        assert_eq!(last_run_line(&serde_json::json!({ "channels": [] })), None);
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
