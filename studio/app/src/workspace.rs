//! A picture as one file: exporting and importing a stand-alone workspace.
//!
//! **Export workspace…** writes the open picture's document, history, the
//! files its file layers show and the channel stacks it was made from to
//! one `.psfstudio` file. **Import workspace…** opens such a file as a new
//! picture in the pictures folder, then prepares its store from the stacks
//! the workspace brought, as opening stack files does. The format and its
//! checks are `psf_studio_core::workspace`.
//!
//! Both copy on a thread of their own. The status line shows how far the
//! copy has got, and **Stop** ends it: a stopped or failed export leaves
//! no file, and a stopped or failed import leaves no picture.

use super::open::pictures_folder;
use super::Studio;
use gpui::{Context, PathPromptOptions};
use psf_studio_core::workspace::{self, Imported, Manifest, Watch, EXTENSION};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// What a workspace task came to.
enum Outcome {
    Exported(Manifest),
    Imported(Imported),
}

/// A workspace being written or read, on a thread of its own.
pub(super) struct WorkspaceTask {
    /// The workspace file.
    path: PathBuf,
    /// Whether the task reads the workspace.
    import: bool,
    /// What the task is doing, for the status line.
    line: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    done: Arc<Mutex<Option<Result<Outcome, String>>>>,
    /// Set when the task's thread has ended, with its temporary files
    /// removed.
    ended: Arc<AtomicBool>,
    started: Instant,
}

impl WorkspaceTask {
    /// What the task is doing.
    pub(super) fn describe(&self) -> String {
        self.line.lock().expect("workspace line").clone()
    }

    /// Whether the task's thread has ended: its result is set, or was
    /// taken in.
    fn ended(&self) -> bool {
        self.ended.load(Ordering::Relaxed)
    }
}

/// The imported pictures that wait for a run to end before they are
/// prepared, oldest first.
#[derive(Default)]
pub(super) struct ImportedWaiting(Vec<Imported>);

impl ImportedWaiting {
    /// Adds a picture to prepare after those that wait already.
    fn push(&mut self, imported: Imported) {
        self.0.push(imported);
    }

    /// The picture to prepare next, when a run `may_start`. A picture
    /// stays in the line until a run can start, so an import that ends
    /// during a run is prepared when the run ends.
    fn next(&mut self, may_start: bool) -> Option<Imported> {
        (may_start && !self.0.is_empty()).then(|| self.0.remove(0))
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A size in bytes, for a person to read.
pub(super) fn size_words(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let megabytes = bytes as f64 / MB;
    if megabytes >= 1024.0 {
        format!("{:.2} GB", megabytes / 1024.0)
    } else if megabytes >= 1.0 {
        format!("{megabytes:.0} MB")
    } else {
        format!("{:.0} KB", (bytes as f64 / 1024.0).max(1.0))
    }
}

/// `path` with a workspace's extension, when the save panel returned a
/// name without it.
fn with_extension(path: PathBuf) -> PathBuf {
    if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
    {
        return path;
    }
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(format!(".{EXTENSION}"));
    path.with_file_name(name)
}

/// A name for the workspace file of the picture `name`.
fn workspace_name(name: &str) -> String {
    let name: String = crate::studio_model::shown_name(name)
        .chars()
        .map(|letter| match letter {
            '/' | ':' | '\\' => '-',
            letter => letter,
        })
        .collect();
    format!("{name}.{EXTENSION}")
}

impl Studio {
    /// The workspace task under way, if any.
    pub(super) fn workspace_task(&self) -> Option<&WorkspaceTask> {
        self.workspace_task.as_ref()
    }

    /// Stops the workspace being written or read.
    pub(super) fn stop_workspace(&mut self) {
        if let Some(task) = &self.workspace_task {
            task.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Whether a workspace is still being written or read. A task that was
    /// stopped has ended once it has removed its temporary file or folder.
    pub(super) fn workspace_running(&self) -> bool {
        self.workspace_task
            .as_ref()
            .is_some_and(|task| !task.ended())
    }

    fn start_workspace_task(
        &mut self,
        path: PathBuf,
        import: bool,
        work: impl FnOnce(&Watch) -> Result<Outcome, String> + Send + 'static,
    ) {
        let line = Arc::new(Mutex::new(format!(
            "{} {}…",
            if import { "Reading" } else { "Writing" },
            super::file_layers::file_name(&path)
        )));
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(Mutex::new(None));
        let ended = Arc::new(AtomicBool::new(false));
        let (said, stopped, outcome, finished) =
            (line.clone(), stop.clone(), done.clone(), ended.clone());
        let name = super::file_layers::file_name(&path);
        std::thread::Builder::new()
            .name("workspace".into())
            .spawn(move || {
                let verb = if import { "Reading" } else { "Writing" };
                let progress = |_: &str, copied: u64, total: Option<u64>| {
                    let share = total
                        .filter(|total| *total > 0)
                        .map_or(0.0, |total| copied as f64 / total as f64 * 100.0);
                    *said.lock().expect("workspace line") =
                        format!("{verb} {name} ({:.0}%)", share.min(100.0));
                };
                let result = work(&Watch {
                    progress: &progress,
                    stopped: &|| stopped.load(Ordering::Relaxed),
                });
                *outcome.lock().expect("workspace result") = Some(result);
                finished.store(true, Ordering::Relaxed);
            })
            .expect("spawning a task");
        self.workspace_task = Some(WorkspaceTask {
            path,
            import,
            line,
            stop,
            done,
            ended,
            started: Instant::now(),
        });
    }

    /// Why a workspace cannot be written or read now, if it cannot.
    fn workspace_ready(&self) -> Result<(), String> {
        if self.workspace_task.is_some() {
            return Err("A workspace is being written or read. Wait for it to end.".to_string());
        }
        Ok(())
    }

    /// Writes the open picture's workspace to `to`, on a thread of its
    /// own. Returns the file, or why nothing started.
    pub(super) fn export_workspace(&mut self, to: PathBuf) -> Result<PathBuf, String> {
        self.workspace_ready()?;
        let (Some(document), Some(store)) = (
            self.document_path().map(Path::to_path_buf),
            self.store_path().map(Path::to_path_buf),
        ) else {
            return Err("Open a picture first: a workspace is a picture as one file.".to_string());
        };
        // The workspace holds the picture as it is now.
        self.save_document_now()
            .map_err(|error| format!("The document could not be saved: {error}"))?;
        self.keep_history_now();
        let to = with_extension(to);
        let path = to.clone();
        self.start_workspace_task(to.clone(), false, move |watch| {
            workspace::export_picture(&document, &store, &path, watch)
                .map(Outcome::Exported)
                .map_err(|error| format!("{error:#}"))
        });
        Ok(to)
    }

    /// Opens the workspace at `from` as a new picture: copies and checks
    /// its files on a thread of its own, then prepares the picture's store
    /// from its stacks. Returns why nothing started, if nothing did.
    pub(super) fn import_workspace(&mut self, from: PathBuf) -> Result<(), String> {
        self.workspace_ready()?;
        if !self.may_start_run() {
            return Err(self.run_status().to_string());
        }
        let pictures = pictures_folder();
        let path = from.clone();
        self.start_workspace_task(from, true, move |watch| {
            workspace::import_picture(&path, &pictures, watch)
                .map(Outcome::Imported)
                .map_err(|error| format!("{error:#}"))
        });
        Ok(())
    }

    /// Shows how far the workspace task has got, and takes in its result:
    /// a workspace that was written is reported, and one that was read is
    /// prepared and opened.
    pub(super) fn follow_workspace(&mut self) {
        // An imported picture that waited for a run is prepared once the
        // run has ended.
        let may_start = !self.run_under_way();
        if let Some(imported) = self.imported_waiting.next(may_start) {
            self.prepare_imported(imported);
        }
        let Some(task) = &self.workspace_task else {
            return;
        };
        let done = task.done.lock().expect("workspace result").take();
        let Some(done) = done else {
            let line = task.describe();
            self.say(&line);
            return;
        };
        let task = self.workspace_task.take().expect("a workspace task");
        let name = super::file_layers::file_name(&task.path);
        let seconds = task.started.elapsed().as_secs_f64();
        match done {
            Ok(Outcome::Exported(manifest)) => self.say(&format!(
                "Exported the workspace {name}: {} in {} files, in {seconds:.1} s.",
                size_words(manifest.bytes()),
                manifest.entries.len()
            )),
            Ok(Outcome::Imported(imported)) => {
                self.say(&format!(
                    "Read the workspace {name} in {seconds:.1} s. Preparing the picture…"
                ));
                self.prepare_imported(imported);
            }
            Err(reason) if task.import => self.say(&format!("{name} was not imported: {reason}")),
            Err(reason) => self.say(&format!("{name} was not exported: {reason}")),
        }
    }

    /// Prepares an imported picture's store from the stacks its workspace
    /// brought, and opens the picture when it is ready. A tool this
    /// computer lacks is left to run later: the picture still opens.
    ///
    /// A run may have started while the workspace was copied. The picture
    /// then waits, and [`Self::follow_workspace`] prepares it when the run
    /// has ended: an imported picture has no store, so the start page does
    /// not list it, and nothing else would open it.
    fn prepare_imported(&mut self, imported: Imported) {
        let (store, document) = (imported.store.clone(), imported.document.clone());
        let host = self.tool_host();
        let opens = Some((store.clone(), document.clone()));
        let started = self.start_job(opens, move |run| {
            super::local_tools::prepare_from_sources(
                &host,
                &store,
                &document,
                super::local_tools::MissingTool::LeavesTools,
                run,
            )
        });
        if !started {
            self.imported_waiting.push(imported);
            self.say(
                "The workspace was imported. PSF Studio prepares and opens the picture when the run under way has ended.",
            );
        }
    }

    /// Asks where to save the open picture's workspace, then writes it.
    pub(super) fn pick_export_workspace(&mut self, cx: &mut Context<Self>) {
        if let Err(reason) = self.workspace_ready() {
            self.say(&reason);
            return;
        }
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            self.say("Open a picture first: a workspace is a picture as one file.");
            return;
        };
        // Beside a person's files, not in Studio's own folder.
        let directory = dirs::document_dir()
            .or_else(dirs::home_dir)
            .or_else(|| store.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        let name = workspace_name(&self.document.name);
        let picked = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(reason) = this.export_workspace(path) {
                    this.say(&reason);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks which workspace to open, then imports it.
    pub(super) fn pick_import_workspace(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = picked.await else {
                return;
            };
            let Some(file) = files.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(reason) = this.import_workspace(file) {
                    this.say(&reason);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_imported_picture_waits_for_the_run_and_is_prepared_when_it_ends() {
        let imported = |name: &str| Imported {
            document: PathBuf::from(format!("/pictures/{name}.json")),
            store: PathBuf::from(format!("/pictures/{name}.pgtiles")),
            manifest: Manifest {
                format: String::new(),
                version: 1,
                name: name.to_string(),
                entries: Vec::new(),
            },
        };
        let mut waiting = ImportedWaiting::default();
        assert!(waiting.next(true).is_none());
        // Two imports ended while a run was under way.
        waiting.push(imported("iris"));
        waiting.push(imported("m27"));
        // The run is still under way: both stay.
        assert!(waiting.next(false).is_none());
        assert!(!waiting.is_empty());
        // The run ended: the first is prepared, and the second after it.
        let first = waiting.next(true).unwrap();
        assert_eq!(first.store, Path::new("/pictures/iris.pgtiles"));
        let second = waiting.next(true).unwrap();
        assert_eq!(second.document, Path::new("/pictures/m27.json"));
        assert!(waiting.is_empty());
    }

    #[test]
    fn a_workspace_file_has_its_extension_and_a_name_a_file_can_have() {
        assert_eq!(
            with_extension(PathBuf::from("/out/Iris")),
            Path::new("/out/Iris.psfstudio")
        );
        assert_eq!(
            with_extension(PathBuf::from("/out/Iris.PSFSTUDIO")),
            Path::new("/out/Iris.PSFSTUDIO")
        );
        // A name with a dot keeps what follows it.
        assert_eq!(
            with_extension(PathBuf::from("/out/M 27 v1.2")),
            Path::new("/out/M 27 v1.2.psfstudio")
        );
        assert_eq!(workspace_name("M 27: RGB/Ha"), "M 27- RGB-Ha.psfstudio");
        assert_eq!(size_words(512), "1 KB");
        assert_eq!(size_words(150 * 1024 * 1024), "150 MB");
        assert_eq!(size_words(3 * 1024 * 1024 * 1024 / 2), "1.50 GB");
    }
}
