//! Processing tools on a layer or on the picture: tool steps among a
//! layer's own steps and in the Finish stage.
//!
//! A tool step in the Linear stage runs on its input when the store is
//! prepared. One after it runs on what Studio draws there: the layer alone,
//! after its stretch and its own steps before the tool, or the picture
//! after the Finish steps before it. Run tools renders that image at full
//! resolution with Seiza's CPU render, runs the tool on it on this
//! computer, and keeps the result in a folder beside the store, named by
//! everything it depends on. The canvas then draws the result in place of
//! what came before the step, and a step whose result is missing or out of
//! date is listed as left out until the tools run again.
//!
//! The stars a star removal takes out of a layer or of the picture are
//! added back right after the step, screened over its result, unless the
//! step's `stars_shown` setting is false.

use super::Studio;
use crate::derived::{DerivedKind, DerivedPlane};
pub(super) use psf_studio_scene::late_tools::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// The planes read from a result's files, once they are read.
type ReadPlanes = Arc<Mutex<Option<Result<Vec<DerivedPlane>, String>>>>;

/// A result being read from its file.
struct Reading {
    step: Uuid,
    identity: String,
    done: ReadPlanes,
}

/// The late tool steps' results the canvas has, and the one being read.
#[derive(Default)]
pub(super) struct Late {
    /// Each step whose result the canvas draws, with the result's identity.
    shown: HashMap<Uuid, String>,
    reading: Option<Reading>,
}

impl Late {
    /// Whether the canvas draws a step's result.
    pub(super) fn has(&self, step: Uuid) -> bool {
        self.shown.contains_key(&step)
    }
}

impl Studio {
    /// Whether a tool's result is being read, or one the document has is
    /// waiting to be.
    pub(super) fn late_reading(&self) -> bool {
        if self.late.reading.is_some() {
            return true;
        }
        let Some(store) = self.store_path() else {
            return false;
        };
        late_steps(&self.document, store).iter().any(|step| {
            step.enabled && !self.late.has(step.id) && found_result(store, step).is_some()
        })
    }

    /// The late tool steps whose result is missing or out of date, which
    /// Run tools would run.
    pub(super) fn late_to_run(&self) -> Vec<LateStep> {
        let Some(store) = self.store_path() else {
            return Vec::new();
        };
        late_steps(&self.document, store)
            .into_iter()
            .filter(|step| step.enabled && found_result(store, step).is_none())
            .collect()
    }

    /// Keeps the canvas's late results those of the document as it is:
    /// drops one whose step changed or went, and reads one whose file is
    /// there.
    pub(super) fn follow_late(&mut self) {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return;
        };
        let steps = late_steps(&self.document, &store);
        let current = |id: Uuid| {
            steps
                .iter()
                .find(|step| step.id == id && step.enabled)
                .map(|step| step.identity.clone())
        };
        let mut changed = false;
        let gone: Vec<Uuid> = self
            .late
            .shown
            .iter()
            .filter(|(id, identity)| current(**id).as_ref() != Some(*identity))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.late.shown.remove(&id);
            self.derived.retain(
                |plane| !matches!(plane.key.kind, DerivedKind::Tool { step, .. } if step == id),
            );
            changed = true;
        }
        let read = self
            .late
            .reading
            .as_ref()
            .and_then(|reading| reading.done.lock().expect("late result").take());
        if let Some(result) = read {
            let reading = self.late.reading.take().expect("a reading");
            match result {
                Ok(planes) if current(reading.step) == Some(reading.identity.clone()) => {
                    self.derived.retain(|plane| {
                        !matches!(plane.key.kind, DerivedKind::Tool { step, .. } if step == reading.step)
                    });
                    self.derived.extend(planes.into_iter().map(Arc::new));
                    self.late.shown.insert(reading.step, reading.identity);
                    changed = true;
                }
                Ok(_) => {}
                Err(error) => self.say(&format!("A tool's result was not read: {error}")),
            }
        }
        if self.late.reading.is_none()
            && let Some(step) = steps.iter().find(|step| {
                step.enabled
                    && self.late.shown.get(&step.id) != Some(&step.identity)
                    && found_result(&store, step).is_some()
            })
        {
            let done = Arc::new(Mutex::new(None));
            let (task, path, step_record, levels) = (
                done.clone(),
                store.clone(),
                step.clone(),
                usize::from(self.levels),
            );
            std::thread::Builder::new()
                .name("read tool result".into())
                .spawn(move || {
                    let result = read_result(&path, &step_record, levels);
                    *task.lock().expect("late result") = Some(result);
                })
                .expect("spawning a task");
            self.late.reading = Some(Reading {
                step: step.id,
                identity: step.identity.clone(),
                done,
            });
        }
        if changed {
            self.show_late_planes();
        }
    }

    /// Runs the late tool steps whose result is missing, one after another
    /// in the order they run, each on the image the steps before it leave.
    /// Shares the progress bar and Stop of a run of the tools.
    pub(super) fn run_late_tools(&mut self) {
        let pending = self.late_to_run();
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return;
        };
        let host = self.tool_host();
        if pending.is_empty() || self.is_running() {
            return;
        }
        let document = self.document.clone();
        let files = self.layer_files_folder();
        self.start_job(None, move |run| {
            use psf_studio_scene::render::{FilesFolder, LayerFiles, NoFiles, ResultsBeside};
            let files: Box<dyn LayerFiles> = match files {
                Some(folder) => Box::new(FilesFolder(folder)),
                None => Box::new(NoFiles),
            };
            // Each tool's image is rendered from the store and the results
            // of the tools before it, which are beside the store by then.
            let results = ResultsBeside(store.clone());
            let folder = folder(&store);
            std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
            let stopped = || super::tools::is_stopped(run);
            for step in &pending {
                if stopped() {
                    return Err("stopped".to_string());
                }
                // The image the tool takes, as the steps before it leave it.
                super::tools::set_line(run, &format!("{}: rendering its image", step.words));
                let (image, not_drawn) = render_input(
                    &document,
                    &store,
                    files.as_ref(),
                    &results,
                    step,
                    Some(super::local_tools::cancel_of(run)),
                )
                .map_err(|error| format!("{}: {error}", step.words))?;
                if !not_drawn.is_empty() {
                    super::tools::set_line(
                        run,
                        &format!(
                            "{}: its image is without {}",
                            step.words,
                            not_drawn.join(", ")
                        ),
                    );
                }
                if stopped() {
                    return Err("stopped".to_string());
                }
                let input = folder.join(format!("{}.input.fits", step.identity));
                write_fits(&input, &image)?;
                let ran = run_step(&host, step, &input, &store, &folder, run);
                if std::env::var_os("PSF_STUDIO_KEEP_TOOL_INPUTS").is_none() {
                    let _ = std::fs::remove_file(&input);
                }
                ran.map_err(|error| format!("{}: {error}", step.words))?;
            }
            Ok(())
        });
    }

    /// Draws the store with the planes worked out from it and the late
    /// tools' results.
    fn show_late_planes(&mut self) {
        self.show_derived_planes();
    }
}

/// Runs one late step's tool on the image at `input`, on this computer,
/// and writes its result, and the stars a star removal took out, beside
/// the store. The run's line shows the tool and how far it has got.
fn run_step(
    host: &psf_studio_core::tools::host::LocalHost,
    step: &LateStep,
    input: &Path,
    store: &Path,
    folder: &Path,
    run: &Arc<Mutex<super::tools::Run>>,
) -> Result<(), String> {
    use psf_studio_core::tools::host::{run_tool, ToolRun};
    let tool = serde_json::from_value(step.tool.clone())
        .map_err(|error| format!("the tool is not a step of a tool chain: {error}"))?;
    let output = result_path(store, &step.identity);
    let stars = step
        .removes_stars()
        .then(|| stars_path(store, &step.identity));
    let cancel = super::local_tools::cancel_of(run);
    run_tool(
        host,
        &ToolRun {
            input,
            tool,
            output: &output,
            stars: stars.as_deref(),
            cache: &folder.join("cache"),
            shifted: step.shifted(),
        },
        &|tool, fraction| {
            super::tools::set_line(
                run,
                &super::local_tools::progress_line("picture", tool, fraction),
            )
        },
        Some(&cancel),
    )
    .map(|_| ())
    .map_err(|error| format!("{error:#}"))
}
