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
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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

/// A store file's size and modification time, which change when the store
/// is prepared again. `None` when the file cannot be looked at.
type Stamp = Option<(u64, std::time::SystemTime)>;

fn stamp_of(store: &Path) -> Stamp {
    let metadata = std::fs::metadata(store).ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

/// The key a store was written with, kept with the file it was read from
/// as that file then was. Late tool steps are named from the key, and are
/// listed several times a second: the store's file is opened for its key
/// once, and again only when the file has changed.
#[derive(Default)]
struct KeptStoreKey(RefCell<Option<(PathBuf, Stamp, String)>>);

impl KeptStoreKey {
    /// The key of `store`, whose file is as `stamp` says. `open` reads the
    /// key from the file, and is called only when no key is kept for this
    /// file as it is now.
    fn key(&self, store: &Path, stamp: Stamp, open: impl FnOnce() -> String) -> String {
        let mut kept = self.0.borrow_mut();
        if let Some((path, at, key)) = kept.as_ref()
            && path == store
            && *at == stamp
            && stamp.is_some()
        {
            return key.clone();
        }
        let key = open();
        *kept = Some((store.to_path_buf(), stamp, key.clone()));
        key
    }

    /// The key of `store`: empty when the store cannot be opened.
    fn of(&self, store: &Path) -> String {
        self.key(store, stamp_of(store), || {
            crate::studio_model::TileStore::open(store)
                .map(|store| store.key().to_string())
                .unwrap_or_default()
        })
    }
}

/// The late tool steps' results the canvas has, and the one being read.
#[derive(Default)]
pub(super) struct Late {
    /// The open store's key.
    store_key: KeptStoreKey,
    /// Each step whose result the canvas draws, with the result's identity.
    shown: HashMap<Uuid, String>,
    reading: Option<Reading>,
    /// The late tool steps last listed, with the document, the store and
    /// the store's key they were listed for. The window asks for them
    /// several times each time it is drawn, and naming each step's result
    /// writes the document out to hash it.
    listed: std::cell::RefCell<Option<Listed>>,
}

/// What [`Late::listed`] keeps.
struct Listed {
    document: crate::studio_model::Document,
    store: std::path::PathBuf,
    key: String,
    steps: Vec<LateStep>,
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
        self.late_steps(store).iter().any(|step| {
            step.enabled && !self.late.has(step.id) && found_result(store, step).is_some()
        })
    }

    /// The document's late tool steps for the open store, named from the
    /// store's kept key, so the store's file is not opened at every call.
    fn late_steps(&self, store: &Path) -> Vec<LateStep> {
        let key = self.late.store_key.of(store);
        let mut listed = self.late.listed.borrow_mut();
        if let Some(known) = &*listed
            && known.store == store
            && known.key == key
            && known.document == self.document
        {
            return known.steps.clone();
        }
        let steps = late_steps_with_key(&self.document, store, &key);
        *listed = Some(Listed {
            document: self.document.clone(),
            store: store.to_path_buf(),
            key,
            steps: steps.clone(),
        });
        steps
    }

    /// The open store's key, as kept: empty when the store cannot be
    /// opened.
    pub(super) fn late_store_key(&self, store: &Path) -> String {
        self.late.store_key.of(store)
    }

    /// The late tool steps whose result is missing or out of date, which
    /// Run tools would run.
    pub(super) fn late_to_run(&self) -> Vec<LateStep> {
        let Some(store) = self.store_path() else {
            return Vec::new();
        };
        // As `to_run` lists them, from the kept key.
        self.late_steps(store)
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
        let steps = self.late_steps(&store);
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
            use psf_studio_scene::render::{FilesFolder, LayerFiles, NoFiles};
            let files: Box<dyn LayerFiles> = match files {
                Some(folder) => Box::new(FilesFolder(folder)),
                None => Box::new(NoFiles),
            };
            let cancel = super::local_tools::cancel_of(run);
            for step in &pending {
                if super::tools::is_stopped(run) {
                    return Err(psf_studio_core::tools::host::STOPPED.to_string());
                }
                // The shared crate renders the image the tool takes, as
                // the steps before it leave it, and runs the tool on it:
                // what PSF Guard's server does for the same step.
                run_step(
                    host.as_ref(),
                    &document,
                    &store,
                    files.as_ref(),
                    step,
                    Some(&cancel),
                    &|running| {
                        let line = match running {
                            Running::Rendering => format!("{}: rendering its image", step.words),
                            Running::Without(not_drawn) => format!(
                                "{}: its image is without {}",
                                step.words,
                                not_drawn.join(", ")
                            ),
                            Running::Tool(tool, fraction) => {
                                super::local_tools::progress_line("picture", tool, fraction)
                            }
                        };
                        super::tools::set_line(run, &line);
                    },
                )
                // A tool that did not run says why: a person stopped it,
                // or its image lacks a tool's result or a layer's file.
                .map_err(|not_run| match not_run {
                    NotRun::Stopped => not_run.to_string(),
                    _ => format!("{}: {not_run}", step.words),
                })?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::{Duration, SystemTime};

    /// The store's file is opened for its key once, not at every look, and
    /// again when the file has changed or another store is open.
    #[test]
    fn a_store_s_file_is_opened_for_its_key_only_when_it_has_changed() {
        let kept = KeptStoreKey::default();
        let opened = Cell::new(0);
        let key = |store: &str, stamp: Stamp, key: &str| {
            kept.key(Path::new(store), stamp, || {
                opened.set(opened.get() + 1);
                key.to_string()
            })
        };
        let written = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let first = Some((4096, written));
        for _ in 0..8 {
            assert_eq!(
                key("/pictures/iris.pgtiles", first, "channels:a"),
                "channels:a"
            );
        }
        assert_eq!(opened.get(), 1);
        // Prepared again: the file's time changed, and so may its key.
        let again = Some((4096, written + Duration::from_secs(60)));
        assert_eq!(
            key("/pictures/iris.pgtiles", again, "channels:b"),
            "channels:b"
        );
        assert_eq!(
            key("/pictures/iris.pgtiles", again, "channels:c"),
            "channels:b"
        );
        assert_eq!(opened.get(), 2);
        // Another store with the same size and time.
        assert_eq!(
            key("/pictures/veil.pgtiles", again, "channels:v"),
            "channels:v"
        );
        assert_eq!(opened.get(), 3);
        // A file that cannot be looked at keeps no key for a later look.
        assert_eq!(key("/pictures/veil.pgtiles", None, ""), "");
        assert_eq!(key("/pictures/veil.pgtiles", None, ""), "");
        assert_eq!(opened.get(), 5);
    }
}
