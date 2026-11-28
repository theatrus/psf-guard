//! The round trip to another editor: the picture written out for an
//! editor such as Photoshop, and the file it saves read back in.
//!
//! **Open in external editor** exports Studio's final picture as a 16-bit
//! TIFF beside the document, records the Finish stage's junction as
//! exported, and opens the file in its default app. A file there that may
//! hold a person's edit is never written over: the export takes the next
//! free name, such as `Iris.edit-2.tif`. Studio looks at the file about
//! once a second. When the editor saves a change, the junction is edited,
//! Studio reads the file, and the canvas and the export draw it in place of
//! Studio's picture, until **Use Studio's result** goes back.

use super::tools::PictureId;
use super::Studio;
use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
use crate::studio_model::{open_in_editor_command, Document, FileStamp, JunctionStatus, StageKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often the file out with an editor is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// How many numbered names the file for an editor tries before it takes a
/// name no other file can have.
const NUMBERED_NAMES: usize = 100;

/// The edited file's planes, or why it could not be read.
type Read = Result<Vec<DerivedPlane>, String>;

/// What is done with the file out with an editor on a thread of its own.
enum Work {
    /// The file stamped again, as its size or time changed: hashing tells
    /// an edit from a file saved unchanged. With the junction as it was
    /// when the stamping started: a stamp that comes back after the
    /// picture was exported again describes the file before that export.
    Stamping(
        Arc<Mutex<Option<Result<FileStamp, String>>>>,
        crate::studio_model::Junction,
    ),
    /// The edited file read as planes.
    Reading(Arc<Mutex<Option<Read>>>),
}

/// The file out with an editor as it is stamped or read on a thread of its
/// own, for the picture open when the work started.
pub(super) struct EditorReading {
    path: PathBuf,
    picture: PictureId,
    work: Work,
}

/// A key for everything before the Finish stage's junction: the document
/// with the junction set back, so the junction's own state does not count.
pub(super) fn editor_upstream(document: &Document) -> String {
    let mut document = document.clone();
    document.junction_mut(StageKind::Finish).use_computed();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&document.to_json(), &mut hasher);
    format!("{:016x}", std::hash::Hasher::finish(&hasher))
}

/// The file the picture is written to for an editor: beside the document,
/// or beside the store when the document has not been saved. The first of
/// `<name>.edit.tif`, `<name>.edit-2.tif`, … that `may_overwrite` allows,
/// so a file a person edited is never written over.
pub(super) fn editor_file(
    document: Option<&Path>,
    store: &Path,
    name: &str,
    may_overwrite: impl Fn(&Path) -> bool,
) -> PathBuf {
    let folder = document
        .and_then(Path::parent)
        .or_else(|| store.parent())
        .unwrap_or_else(|| Path::new("."));
    let stem = document.and_then(Path::file_stem).map_or_else(
        || name.to_string(),
        |stem| stem.to_string_lossy().to_string(),
    );
    (1..=NUMBERED_NAMES)
        .map(|number| match number {
            1 => folder.join(format!("{stem}.edit.tif")),
            number => folder.join(format!("{stem}.edit-{number}.tif")),
        })
        .find(|path| may_overwrite(path))
        .unwrap_or_else(|| {
            folder.join(format!("{stem}.edit-{}.tif", uuid::Uuid::new_v4().simple()))
        })
}

/// The edited file's channels as planes, one per channel of red, green and
/// blue, with the store's pyramid levels.
fn read_edited(path: &Path, levels: usize) -> Result<Vec<DerivedPlane>, String> {
    let image = seiza_image_io::open(path).map_err(|error| error.to_string())?;
    let channels = image.channels.max(1);
    let pixels = image.width * image.height;
    Ok((0..channels.min(3))
        .map(|channel| {
            let samples = (0..pixels)
                .map(|at| {
                    image
                        .samples
                        .get(at * channels + channel)
                        .copied()
                        .unwrap_or(0.0)
                })
                .collect();
            DerivedPlane::of_samples(
                DerivedKey {
                    kind: DerivedKind::Edited {
                        channel: channel as u8,
                    },
                    bands: Vec::new(),
                    states: Vec::new(),
                    range: (0.0, 1.0),
                },
                image.width,
                image.height,
                samples,
                levels,
            )
        })
        .collect())
}

/// Whether `path` is one of the files in `written`, which Studio wrote for
/// an editor, with its size and time still as Studio wrote it: a file no
/// editor saved over.
fn still_as_written(written: &[(PathBuf, FileStamp)], path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    let modified_nanos = metadata
        .modified()
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        });
    written.iter().any(|(at, stamp)| {
        at == path && (stamp.bytes, stamp.modified_nanos) == (metadata.len(), modified_nanos)
    })
}

impl Studio {
    /// Exports Studio's final picture for an editor, then opens it there.
    /// The file goes over the file out with an editor, or another file
    /// Studio wrote for an editor, while no editor has saved over it.
    pub(super) fn open_in_editor(&mut self) {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return;
        };
        let junction = &self.document.stage(StageKind::Finish).junction;
        let written = &self.editor_written;
        let path = editor_file(self.document_path(), &store, &self.document.name, |path| {
            junction.may_overwrite(path) || still_as_written(written, path)
        });
        self.start_export_for(path, Some(editor_upstream(&self.document)));
    }

    /// Goes back to Studio's own picture; the edited file is left where it
    /// is.
    pub(super) fn use_studio_result(&mut self) {
        self.document.junction_mut(StageKind::Finish).use_computed();
        self.editor_reading = None;
        self.drop_edited_planes();
        self.refresh_canvas();
    }

    /// What the Finish stage's junction means now.
    pub(super) fn editor_status(&self) -> JunctionStatus {
        self.document
            .stage(StageKind::Finish)
            .junction
            .status(&editor_upstream(&self.document))
    }

    /// Records the file an export wrote for an editor, with the stamp the
    /// export made of it, and opens it there. Recording it is not an edit
    /// to undo.
    pub(super) fn exported_for_editor(
        &mut self,
        path: &Path,
        upstream: &str,
        stamp: FileStamp,
    ) -> Result<(), String> {
        self.editor_written.retain(|(written, _)| written != path);
        self.editor_written
            .push((path.to_path_buf(), stamp.clone()));
        self.studio_change(|this| {
            this.document
                .junction_mut(StageKind::Finish)
                .exported_as(path, upstream, stamp)
        });
        // A file an editor saved before is no longer what the canvas draws.
        self.editor_reading = None;
        self.drop_edited_planes();
        let mut child = open_in_editor_command(None, path)
            .spawn()
            .map_err(|error| format!("it could not be opened: {error}"))?;
        // `open` and its kin end once the editor has the file; waiting for
        // them on a thread of their own leaves no finished process behind.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn drop_edited_planes(&mut self) {
        let before = self.derived.len();
        self.derived
            .retain(|plane| !matches!(plane.key.kind, DerivedKind::Edited { .. }));
        if self.derived.len() != before {
            self.show_derived_planes();
        }
    }

    /// Looks at the file out with an editor, stamps it again when its size
    /// or time changed, reads it when it has been edited, and takes in what
    /// was read. The stamping and the reading run on threads of their own.
    pub(super) fn follow_editor(&mut self) {
        let mut edited = false;
        if let Some(reading) = self.editor_reading.take() {
            // Work for a picture no longer open is dropped.
            if reading.picture != self.picture_id() {
                return;
            }
            match &reading.work {
                Work::Reading(done) => {
                    let Some(done) = done.lock().expect("edited file").take() else {
                        self.editor_reading = Some(reading);
                        return;
                    };
                    let still_out = self
                        .document
                        .stage(StageKind::Finish)
                        .junction
                        .edited_file()
                        == Some(reading.path.as_path());
                    match done {
                        Ok(planes) if still_out => {
                            self.drop_edited_planes();
                            self.derived.extend(planes.into_iter().map(Arc::new));
                            self.show_derived_planes();
                            self.tell_export("The edited file is in. The canvas shows it.");
                        }
                        Ok(_) => {}
                        Err(reason) => {
                            self.tell_export(&format!("The edited file was not read: {reason}"))
                        }
                    }
                    self.refresh_canvas();
                    return;
                }
                Work::Stamping(done, since) => {
                    let Some(done) = done.lock().expect("editor file stamp").take() else {
                        self.editor_reading = Some(reading);
                        return;
                    };
                    // Exported again since: the next look stamps the new file.
                    if self.document.stage(StageKind::Finish).junction != *since {
                        return;
                    }
                    match done {
                        // The editor's save is not an edit to undo.
                        Ok(stamp) => self.studio_change(|this| {
                            edited = this
                                .document
                                .junction_mut(StageKind::Finish)
                                .take_stamp(&reading.path, stamp);
                        }),
                        Err(reason) => {
                            self.tell_export(&format!(
                                "The file out with the editor was not read: {reason}"
                            ));
                            return;
                        }
                    }
                }
            }
        } else {
            let junction = &self.document.stage(StageKind::Finish).junction;
            if junction.state == Default::default() {
                return;
            }
            if self
                .editor_looked
                .is_some_and(|last| last.elapsed() < LOOK_EVERY)
            {
                return;
            }
            self.editor_looked = Some(Instant::now());
            // Only the file's size and time are read here.
            if let Ok(Some(path)) = junction.file_to_stamp() {
                let done = Arc::new(Mutex::new(None));
                let (stamped, at) = (done.clone(), path.clone());
                std::thread::spawn(move || {
                    let stamp = FileStamp::of(&at).map_err(|error| error.to_string());
                    *stamped.lock().expect("editor file stamp") = Some(stamp);
                });
                self.editor_reading = Some(EditorReading {
                    path,
                    picture: self.picture_id(),
                    work: Work::Stamping(done, junction.clone()),
                });
                return;
            }
        }
        // An edit, or an edited file not read since the document opened.
        let unread = self
            .document
            .stage(StageKind::Finish)
            .junction
            .edited_file()
            .is_some()
            && !self
                .derived
                .iter()
                .any(|plane| matches!(plane.key.kind, DerivedKind::Edited { .. }));
        if !(edited || unread) {
            return;
        }
        let Some(path) = self
            .document
            .stage(StageKind::Finish)
            .junction
            .edited_file()
            .map(Path::to_path_buf)
        else {
            return;
        };
        let done = Arc::new(Mutex::new(None));
        let levels = usize::from(self.levels).max(1);
        let (read, at) = (done.clone(), path.clone());
        std::thread::spawn(move || {
            let planes = read_edited(&at, levels);
            *read.lock().expect("edited file") = Some(planes);
        });
        self.tell_export(&format!(
            "Reading {}…",
            path.file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().to_string())
        ));
        self.editor_reading = Some(EditorReading {
            path,
            picture: self.picture_id(),
            work: Work::Reading(done),
        });
    }

    /// Forgets the file out with an editor being stamped or read, and when
    /// it was last looked at: another picture is open.
    pub(super) fn forget_editor_work(&mut self) {
        self.editor_reading = None;
        self.editor_looked = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_studio_wrote_and_no_editor_saved_over_may_be_written_again() {
        let folder = tempfile::tempdir().unwrap();
        let first = folder.path().join("Iris.edit.tif");
        std::fs::write(&first, b"Studio's picture").unwrap();
        let stamp = FileStamp::of(&first).unwrap();
        let written = vec![(first.clone(), stamp.clone())];
        assert!(still_as_written(&written, &first));
        // A file Studio did not write, or one not there.
        let other = folder.path().join("Iris.edit-2.tif");
        std::fs::write(&other, b"Studio's picture").unwrap();
        assert!(!still_as_written(&written, &other));
        assert!(!still_as_written(
            &written,
            &folder.path().join("Iris.edit-3.tif")
        ));
        // An editor saved over it: its size changed.
        std::fs::write(&first, b"Studio's picture, retouched").unwrap();
        assert!(!still_as_written(&written, &first));
    }

    #[test]
    fn the_file_for_an_editor_sits_beside_the_document() {
        let store = Path::new("/data/iris.pgtiles");
        assert_eq!(
            editor_file(Some(Path::new("/work/Iris v2.json")), store, "Iris", |_| {
                true
            }),
            Path::new("/work/Iris v2.edit.tif")
        );
        assert_eq!(
            editor_file(None, store, "Iris", |_| true),
            Path::new("/data/Iris.edit.tif")
        );
    }

    #[test]
    fn a_file_that_may_hold_an_edit_is_never_written_over() {
        let store = Path::new("/data/iris.pgtiles");
        let document = Some(Path::new("/work/Iris.json"));
        // The first file holds a person's edit, so the next name is taken.
        let taken = [Path::new("/work/Iris.edit.tif")];
        assert_eq!(
            editor_file(document, store, "Iris", |path| !taken.contains(&path)),
            Path::new("/work/Iris.edit-2.tif")
        );
        let taken = [
            Path::new("/work/Iris.edit.tif"),
            Path::new("/work/Iris.edit-2.tif"),
        ];
        assert_eq!(
            editor_file(document, store, "Iris", |path| !taken.contains(&path)),
            Path::new("/work/Iris.edit-3.tif")
        );
        // With every numbered name taken, a name no file has.
        let fallback = editor_file(document, store, "Iris", |_| false);
        let name = fallback.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            name.starts_with("Iris.edit-") && name.ends_with(".tif"),
            "{name}"
        );
        assert_eq!(fallback.parent(), Some(Path::new("/work")));
    }
}
