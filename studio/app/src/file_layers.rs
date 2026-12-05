//! Layers that show an image file.
//!
//! A file layer shows a TIFF, PNG, FITS or XISF file: a picture retouched
//! in another editor, or any image a person adds. The file is the size of
//! the picture's whole frame, or of its crop, as an export is; a file of
//! the crop's size is placed at the crop's corner and keeps that place.
//!
//! The picture keeps its own copy of the file in the folder beside its
//! document (`Iris.json` has `Iris.files`), named by the SHA-256 of its
//! content, so the picture does not depend on where the file was.
//!
//! While the file the copy was made from is still there, the layer follows
//! it. Studio looks at that file's size and time about once a second. When
//! they change, Studio copies the file again, records the new content in
//! the layer, and the layer shows it.
//!
//! The canvas and the CPU renderer draw a file layer from planes read from
//! the picture's copy, one per channel, as they draw what a processing tool
//! made ([`crate::derived::DerivedKind::File`]). The file's samples are
//! taken as display values in the working space: 0 is black and 1 is SDR
//! white, and a float file's values above 1 are brighter than white, for
//! an HDR picture. An ICC profile in the file is not read.

use super::tools::PictureId;
use super::Studio;
// Reading a layer's file into planes is in `psf-studio-scene`.
use crate::derived::{DerivedKind, DerivedPlane};
use crate::studio_model::{
    layer_files_folder, size_and_time, stored_file_name, FileStamp, LayerFile, Row,
};
use gpui::{Context, PathPromptOptions};
pub(super) use psf_studio_scene::file_layers::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How often the files the layers follow are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// What is done once a file has been taken in as a new layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Then {
    /// Nothing more.
    Nothing,
    /// The file was written for an editor: the line under Export says the
    /// layer is added, and with `launch` the file opens in its default app.
    ForEditor { launch: bool },
}

/// A file taken in as a new layer: its record, and its planes.
struct Added {
    file: LayerFile,
    planes: Vec<DerivedPlane>,
}

/// The result of work on a thread of its own, once it has ended.
pub(super) type Done<T> = Arc<Mutex<Option<Result<T, String>>>>;

/// A file being taken in as a new layer, on a thread of its own.
struct Adding {
    picture: PictureId,
    /// The layer's name.
    name: String,
    path: PathBuf,
    then: Then,
    done: Done<Added>,
}

/// A layer's file being read as planes, with where it is placed.
struct Reading {
    picture: PictureId,
    layer: Uuid,
    sha256: String,
    done: Done<(Vec<DerivedPlane>, Option<[u32; 2]>)>,
}

/// A followed file being copied into the picture's folder again.
struct Taking {
    picture: PictureId,
    layer: Uuid,
    /// The followed file's size and time when the copy started.
    seen: (u64, u64),
    done: Done<FileStamp>,
}

/// The picture's copy of a layer's file being written beside the document
/// for an editor, when the file the layer followed is gone.
struct Restoring {
    picture: PictureId,
    layer: Uuid,
    /// The file being written, which the layer then follows.
    path: PathBuf,
    /// Whether the file opens in its default app once it is written.
    launch: bool,
    done: Done<()>,
}

/// The file layers' planes the canvas has, and the work under way for them.
#[derive(Default)]
pub(super) struct FileLayers {
    /// The content each layer's planes on the canvas were read from.
    shown: HashMap<Uuid, String>,
    /// The content of a layer that could not be read, with why. It is not
    /// read again until the layer shows other content.
    failed: HashMap<Uuid, (String, String)>,
    adding: Option<Adding>,
    reading: Option<Reading>,
    taking: Option<Taking>,
    restoring: Option<Restoring>,
    /// When the followed files were last looked at.
    looked: Option<Instant>,
    /// Whether the file each layer follows was there when the followed
    /// files were last looked at.
    followed: HashMap<Uuid, bool>,
    /// The size and time of a followed file that could not be copied. The
    /// file is copied again when its size or time change.
    not_copied: HashMap<Uuid, (u64, u64)>,
    /// Files whose content a layer showed before its followed file
    /// changed. The picture keeps its copy of each while the document, or
    /// an edit to undo or redo, still shows that content.
    superseded: Vec<LayerFile>,
    /// How many times the history had changed when the superseded copies
    /// were last checked.
    superseded_checked: u64,
}

impl FileLayers {
    /// Whether a file is being added, copied or read.
    pub(super) fn working(&self) -> bool {
        self.adding.is_some()
            || self.reading.is_some()
            || self.taking.is_some()
            || self.restoring.is_some()
    }
}

/// Whether a followed file is copied into the picture's folder again.
/// `seen` is the file's size and time now, `has_copy` whether the folder
/// has the content the layer shows, and `not_copied` the size and time the
/// file had when a copy of it last failed. The file is copied when its size
/// or time differ from what the layer shows, or the folder lacks the copy.
/// A file whose copy failed is left until its size or time change, so one
/// failure is reported once.
fn copy_again(
    file: &LayerFile,
    seen: (u64, u64),
    has_copy: bool,
    not_copied: Option<(u64, u64)>,
) -> bool {
    not_copied != Some(seen) && (seen != (file.stamp.bytes, file.stamp.modified_nanos) || !has_copy)
}

/// Whether the picture still needs its copy of `file`, whose content a
/// layer showed before. `kept` is every file the document keeps now, a
/// layer's or a Background extraction's reference image, and `in_history`
/// tells whether an edit to undo or redo contains a SHA-256.
fn copy_is_needed(
    file: &LayerFile,
    kept: &[(String, LayerFile)],
    in_history: impl Fn(&str) -> bool,
) -> bool {
    let stored = file.stored_name();
    kept.iter().any(|(_, kept)| kept.stored_name() == stored) || in_history(&file.stamp.sha256)
}

/// Copies `source` into `folder` under the name its content gives it, and
/// returns the stamp of the copy with the time of `source`, and whether
/// the folder did not have that content before.
///
/// The file is copied first and the copy is hashed, so the name is the
/// hash of the bytes the picture has, even when an editor writes `source`
/// again meanwhile. The copy is written under a temporary name and renamed
/// into place.
pub(super) fn take_in(
    source: &Path,
    folder: &Path,
    name: &str,
) -> Result<(FileStamp, bool), String> {
    let said = |error: std::io::Error| format!("{}: {error}", source.display());
    let (_, modified_nanos) = size_and_time(source).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let temporary = folder.join(format!(".{}.copying", Uuid::new_v4().simple()));
    let copied = std::fs::copy(source, &temporary)
        .map_err(said)
        .and_then(|_| FileStamp::of(&temporary).map_err(|error| error.to_string()))
        .and_then(|stamp| {
            let kept = folder.join(stored_file_name(&stamp.sha256, name));
            let new = !kept.is_file();
            if new {
                std::fs::rename(&temporary, &kept)
                    .map_err(|error| format!("{}: {error}", kept.display()))?;
            } else {
                // The picture has this content already.
                let _ = std::fs::remove_file(&temporary);
            }
            Ok((
                FileStamp {
                    modified_nanos,
                    ..stamp
                },
                new,
            ))
        });
    if copied.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    copied
}

/// Runs `work` on a thread named `name`, and returns where its result is
/// put when it ends.
pub(super) fn spawn<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Done<T> {
    let done: Done<T> = Arc::new(Mutex::new(None));
    let task = done.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let result = work();
            *task.lock().expect("file layer work") = Some(result);
        })
        .expect("spawning a task");
    done
}

impl Studio {
    /// The open picture as a file is read for it: its frame, its crop, and
    /// where a layer's file was placed before.
    fn file_frame(&self, origin: Option<[u32; 2]>) -> Frame {
        let size = self.canvas.read(|shared| shared.canvas.document_size);
        psf_studio_scene::render::file_frame(
            self.document.crop,
            self.band_info.automatic_crop,
            size,
            origin,
            usize::from(self.levels),
        )
    }

    /// The folder the open picture keeps its layers' files in.
    pub(super) fn layer_files_folder(&self) -> Option<PathBuf> {
        self.document_path().map(layer_files_folder)
    }

    /// Why a file cannot be added as a layer now, if it cannot.
    pub(super) fn file_layer_ready(&self) -> Result<PathBuf, String> {
        if self.file_layers.adding.is_some() {
            return Err("A file is being added as a layer. Wait for it to end.".to_string());
        }
        if self.store_path().is_none() {
            return Err("Open a picture first: a layer shows a file over a picture.".to_string());
        }
        self.layer_files_folder().ok_or_else(|| {
            "The picture has no document to keep the file beside. Open it from the start page."
                .to_string()
        })
    }

    /// Adds a layer on top of every layer that shows the file at `path`,
    /// named `name`. The file is copied into the picture's folder and read
    /// on a thread of its own; the layer is added once it is read. Returns
    /// why nothing started, if nothing did.
    pub(super) fn add_file_layer(
        &mut self,
        path: PathBuf,
        name: Option<String>,
        then: Then,
    ) -> Result<(), String> {
        let folder = self.file_layer_ready()?;
        if !is_layer_file(&path) {
            return Err(format!(
                "{} is not a TIFF, PNG, FITS or XISF file.",
                file_name(&path)
            ));
        }
        let name = name.unwrap_or_else(|| {
            path.file_stem().map_or_else(
                || "File".to_string(),
                |stem| stem.to_string_lossy().into_owned(),
            )
        });
        let frame = self.file_frame(None);
        let at = path.clone();
        let done = spawn("add file layer", move || {
            let shown = file_name(&at);
            let (stamp, new) = take_in(&at, &folder, &shown)?;
            let copy = folder.join(stored_file_name(&stamp.sha256, &shown));
            // The id the layer will have, so its planes are its own.
            let layer = Uuid::new_v4();
            let (planes, origin) = read_planes(&copy, &shown, layer, frame).inspect_err(|_| {
                // A file that is refused leaves no copy, unless a layer
                // showed the same content already.
                if new {
                    let _ = std::fs::remove_file(&copy);
                }
            })?;
            Ok(Added {
                file: LayerFile {
                    name: shown,
                    stamp,
                    follows: Some(at),
                    origin,
                },
                planes,
            })
        });
        self.say(&format!("Reading {}…", file_name(&path)));
        self.file_layers.adding = Some(Adding {
            picture: self.picture_id(),
            name,
            path,
            then,
            done,
        });
        Ok(())
    }

    /// Asks which file to show, then adds a layer that shows it.
    pub(super) fn pick_layer_file(&mut self, cx: &mut Context<Self>) {
        if let Err(reason) = self.file_layer_ready() {
            self.say(&reason);
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Add as a layer".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = picked.await else {
                return;
            };
            let Some(file) = files.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(reason) = this.add_file_layer(file, None, Then::Nothing) {
                    this.say(&reason);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What a file layer's row says about its file: that it is being read,
    /// or why it is not shown. `None` while the canvas shows it.
    pub(super) fn file_layer_state(&self, layer: Uuid) -> Option<String> {
        let (_, file) = self
            .document
            .file_layers()
            .find(|(record, _)| record.id == layer)?;
        if self.file_layers.shown.get(&layer) == Some(&file.stamp.sha256) {
            return None;
        }
        match self.file_layers.failed.get(&layer) {
            Some((sha256, why)) if *sha256 == file.stamp.sha256 => Some(why.clone()),
            _ => Some(format!("Reading {}…", file.name)),
        }
    }

    /// The file layers whose file could not be read, each with the
    /// layer's name and why.
    pub(super) fn file_layer_failures(&self) -> Vec<(String, String)> {
        self.document
            .file_layers()
            .filter_map(
                |(layer, file)| match self.file_layers.failed.get(&layer.id) {
                    Some((sha256, why)) if *sha256 == file.stamp.sha256 => {
                        Some((layer.name.clone(), why.clone()))
                    }
                    _ => None,
                },
            )
            .collect()
    }

    /// Whether a file layer's file is being added, copied or read, or
    /// waits to be read.
    pub(super) fn file_layers_working(&self) -> bool {
        self.file_layers.working()
            || self.document.file_layers().any(|(layer, file)| {
                self.file_layers.shown.get(&layer.id) != Some(&file.stamp.sha256)
                    && self
                        .file_layers
                        .failed
                        .get(&layer.id)
                        .is_none_or(|(sha256, _)| *sha256 != file.stamp.sha256)
            })
    }

    /// Forgets the work started for the picture open before another. The
    /// planes go with the store's other planes.
    pub(super) fn forget_file_layer_work(&mut self) {
        self.file_layers = FileLayers::default();
    }

    /// The planes of the file layers the canvas had are gone with the
    /// store's other planes: they are read again.
    pub(super) fn file_layer_planes_dropped(&mut self) {
        self.file_layers.shown.clear();
    }

    /// Keeps the canvas's file layers those of the document: takes in a
    /// file that was added, drops the planes of a layer that went or shows
    /// other content, copies a followed file that changed, and reads a
    /// layer's file whose planes the canvas lacks.
    pub(super) fn follow_file_layers(&mut self) {
        let picture = self.picture_id();
        let mut changed = self.take_added(&picture);
        // The content each file layer shows now.
        let current: HashMap<Uuid, LayerFile> = self
            .document
            .file_layers()
            .map(|(layer, file)| (layer.id, file.clone()))
            .collect();
        let gone: Vec<Uuid> = self
            .file_layers
            .shown
            .iter()
            .filter(|(id, sha256)| {
                current
                    .get(id)
                    .is_none_or(|file| file.stamp.sha256 != **sha256)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.file_layers.shown.remove(&id);
            self.derived.retain(
                |plane| !matches!(plane.key.kind, DerivedKind::File { layer, .. } if layer == id),
            );
            changed = true;
        }
        self.file_layers.failed.retain(|id, (sha256, _)| {
            current
                .get(id)
                .is_some_and(|file| file.stamp.sha256 == *sha256)
        });
        changed |= self.take_read(&picture, &current);
        self.take_copied(&picture);
        self.take_restored(&picture);
        self.file_layers
            .not_copied
            .retain(|id, _| current.contains_key(id));
        if self.file_layers.superseded_checked != self.history.changes() {
            self.remove_superseded_copies();
        }
        let Some(folder) = self.layer_files_folder() else {
            if changed {
                self.show_derived_planes();
            }
            return;
        };
        self.look_at_followed_files(&picture, &folder, &current);
        // One layer's file is read at a time.
        if self.file_layers.reading.is_none() {
            let unread = current.iter().find(|(id, file)| {
                self.file_layers.shown.get(*id) != Some(&file.stamp.sha256)
                    && !self.file_layers.failed.contains_key(*id)
                    && folder.join(file.stored_name()).is_file()
            });
            if let Some((id, file)) = unread {
                let (layer, name, copy) = (*id, file.name.clone(), folder.join(file.stored_name()));
                let frame = self.file_frame(file.origin);
                let done = spawn("read layer file", move || {
                    read_planes(&copy, &name, layer, frame)
                });
                self.file_layers.reading = Some(Reading {
                    picture: picture.clone(),
                    layer,
                    sha256: file.stamp.sha256.clone(),
                    done,
                });
            }
        }
        // A layer whose content the picture's folder lacks, and whose
        // followed file is gone too, has nothing to show.
        for (id, file) in &current {
            let missing = !folder.join(file.stored_name()).is_file()
                && file.follows.as_ref().is_none_or(|path| !path.is_file());
            if missing && !self.file_layers.failed.contains_key(id) {
                self.file_layers.failed.insert(
                    *id,
                    (
                        file.stamp.sha256.clone(),
                        format!(
                            "{} is not in the picture's folder, and the file it was added from is gone.",
                            file.name
                        ),
                    ),
                );
            }
        }
        if changed {
            self.show_derived_planes();
            self.refresh_canvas();
        }
    }

    /// Takes in a file that was read for a new layer: adds the layer, with
    /// its planes. Returns whether the canvas's planes changed.
    fn take_added(&mut self, picture: &PictureId) -> bool {
        let done = self
            .file_layers
            .adding
            .as_ref()
            .and_then(|adding| adding.done.lock().expect("file layer work").take());
        let Some(done) = done else {
            return false;
        };
        let adding = self.file_layers.adding.take().expect("a file being added");
        // Another picture opened meanwhile: the copy stays in the folder
        // of the picture it was for, and no layer is added here.
        if adding.picture != *picture {
            return false;
        }
        let added = match done {
            Ok(added) => added,
            Err(reason) => {
                let said = format!("Not added: {reason}");
                // A file written for an editor is reported where its
                // export was.
                if let Then::ForEditor { .. } = adding.then {
                    self.tell_export(&said);
                }
                self.say(&said);
                return false;
            }
        };
        let sha256 = added.file.stamp.sha256.clone();
        // The planes were read for an id made on the reading thread.
        let id = added.planes.first().and_then(|plane| match plane.key.kind {
            DerivedKind::File { layer, .. } => Some(layer),
            _ => None,
        });
        let layer = self.document.add_file_layer(&adding.name, added.file);
        if let (Some(id), Some(record)) = (id, self.document.layer_mut(layer)) {
            record.id = id;
        }
        let layer = id.unwrap_or(layer);
        self.note_edit();
        self.derived.extend(added.planes.into_iter().map(Arc::new));
        self.file_layers.shown.insert(layer, sha256);
        self.selected = Row::Layer(layer);
        let name = file_name(&adding.path);
        match adding.then {
            Then::Nothing => self.say(&format!("Added {name} as a layer.")),
            Then::ForEditor { launch: false } => self.tell_export(&format!(
                "{name} is written and its layer is added. When you save the file in another app, the layer shows the edit."
            )),
            Then::ForEditor { launch: true } => match self.launch_editor(&adding.path) {
                Ok(()) => self.tell_export(&format!(
                    "Opened {name} in its default app. When you save the file there, its layer shows the edit."
                )),
                Err(reason) => self.tell_export(&format!(
                    "{name} is written and its layer is added, but {reason}"
                )),
            },
        }
        true
    }

    /// Takes in a layer's planes that were read. Returns whether the
    /// canvas's planes changed.
    fn take_read(&mut self, picture: &PictureId, current: &HashMap<Uuid, LayerFile>) -> bool {
        let done = self
            .file_layers
            .reading
            .as_ref()
            .and_then(|reading| reading.done.lock().expect("file layer work").take());
        let Some(done) = done else {
            return false;
        };
        let reading = self.file_layers.reading.take().expect("a file being read");
        let still = reading.picture == *picture
            && current
                .get(&reading.layer)
                .is_some_and(|file| file.stamp.sha256 == reading.sha256);
        if !still {
            return false;
        }
        match done {
            Ok((planes, origin)) => {
                self.derived.retain(|plane| {
                    !matches!(plane.key.kind, DerivedKind::File { layer, .. } if layer == reading.layer)
                });
                self.derived.extend(planes.into_iter().map(Arc::new));
                self.file_layers.shown.insert(reading.layer, reading.sha256);
                // Where a file smaller than the frame was placed is kept,
                // so a crop changed later does not move it. This is
                // Studio's record, not an edit to undo.
                let layer = reading.layer;
                self.studio_change(|this| {
                    this.document.set_layer_file_origin(layer, origin);
                });
                true
            }
            Err(reason) => {
                self.say(&format!("A layer's file was not read: {reason}"));
                self.file_layers
                    .failed
                    .insert(reading.layer, (reading.sha256, reason));
                false
            }
        }
    }

    /// Records the content of a followed file that was copied again. The
    /// file's new content is Studio's change, not an edit to undo.
    fn take_copied(&mut self, picture: &PictureId) {
        let done = self
            .file_layers
            .taking
            .as_ref()
            .and_then(|taking| taking.done.lock().expect("file layer work").take());
        let Some(done) = done else {
            return;
        };
        let taking = self.file_layers.taking.take().expect("a file being copied");
        if taking.picture != *picture {
            return;
        }
        match done {
            Ok(stamp) => {
                self.file_layers.not_copied.remove(&taking.layer);
                let before = self
                    .document
                    .file_layers()
                    .find(|(layer, _)| layer.id == taking.layer)
                    .map(|(_, file)| file.clone());
                let mut edited = false;
                self.studio_change(|this| {
                    edited = this
                        .document
                        .set_layer_file_stamp(taking.layer, stamp.clone());
                });
                let Some(before) = before.filter(|before| before.stamp.sha256 != stamp.sha256)
                else {
                    return;
                };
                if edited {
                    self.say(&format!(
                        "{} changed. Its layer shows the new file.",
                        before.name
                    ));
                }
                // The copy of the content before is removed once nothing
                // shows it, so each save in an editor does not leave a
                // copy of the picture behind.
                let known = &mut self.file_layers.superseded;
                if known
                    .iter()
                    .all(|file| file.stamp.sha256 != before.stamp.sha256)
                {
                    known.push(before);
                }
                self.remove_superseded_copies();
            }
            // The file may be one an editor is still writing: it is copied
            // again when its size or time change, and until then this
            // failure is not reported again.
            Err(reason) => {
                self.file_layers
                    .not_copied
                    .insert(taking.layer, taking.seen);
                self.say(&format!("A layer's file was not copied: {reason}"));
            }
        }
    }

    /// Removes the picture's copy of each file a layer showed before its
    /// followed file changed, once nothing needs the copy. A copy is kept
    /// while the document keeps that content, for a layer or for a
    /// Background extraction's reference image, and while an edit to undo
    /// or redo shows it, so Undo never brings back a layer whose file is
    /// gone.
    fn remove_superseded_copies(&mut self) {
        self.file_layers.superseded_checked = self.history.changes();
        // A file being added may have the content of a copy to remove.
        if self.file_layers.superseded.is_empty() || self.file_layers.adding.is_some() {
            return;
        }
        let Some(folder) = self.layer_files_folder() else {
            return;
        };
        // An edit not recorded yet is part of the history that is asked.
        self.note_edit();
        self.file_layers.superseded_checked = self.history.changes();
        let kept = self.document.kept_files();
        let (history, snapshots) = (&self.history, &self.snapshots);
        self.file_layers.superseded.retain(|file| {
            // A snapshot goes back to its layers too.
            let shown = |sha256: &str| history.mentions(sha256) || snapshots.mentions(sha256);
            if copy_is_needed(file, &kept, shown) {
                return true;
            }
            let _ = std::fs::remove_file(folder.join(file.stored_name()));
            false
        });
    }

    /// Whether the file the layer `layer` follows was there when the
    /// followed files were last looked at.
    pub(super) fn follows_file(&self, layer: Uuid) -> bool {
        self.file_layers.followed.get(&layer) == Some(&true)
    }

    /// Writes the picture's copy of the file the layer `layer` shows to
    /// `path`, on a thread of its own, for an editor. Once the file is
    /// written the layer follows it, and with `launch` the file opens in
    /// its default app. Returns why nothing started, if nothing did.
    pub(super) fn restore_layer_file(
        &mut self,
        layer: Uuid,
        copy: PathBuf,
        path: PathBuf,
        launch: bool,
    ) -> Result<(), String> {
        if self.file_layers.restoring.is_some() {
            return Err(
                "A layer's file is being written for an editor. Wait until it is written."
                    .to_string(),
            );
        }
        let to = path.clone();
        let done = spawn("write layer file", move || {
            std::fs::copy(&copy, &to).map(|_| ()).map_err(|error| {
                let _ = std::fs::remove_file(&to);
                format!("{} could not be written: {error}", to.display())
            })
        });
        self.say(&format!("Writing {}…", file_name(&path)));
        self.file_layers.restoring = Some(Restoring {
            picture: self.picture_id(),
            layer,
            path,
            launch,
            done,
        });
        Ok(())
    }

    /// Takes in a layer's file that was written for an editor: the layer
    /// follows the file, and the file opens in its default app when that
    /// was asked for.
    fn take_restored(&mut self, picture: &PictureId) {
        let done = self
            .file_layers
            .restoring
            .as_ref()
            .and_then(|restoring| restoring.done.lock().expect("file layer work").take());
        let Some(done) = done else {
            return;
        };
        let restoring = self
            .file_layers
            .restoring
            .take()
            .expect("a file being written");
        // Another picture opened meanwhile: the file stays where it was
        // written, and nothing here follows it.
        if restoring.picture != *picture {
            return;
        }
        if let Err(reason) = done {
            self.say(&reason);
            return;
        }
        // Which file the layer follows is Studio's record, not an edit to
        // undo.
        let (layer, follows) = (restoring.layer, restoring.path.clone());
        let mut followed = false;
        self.studio_change(|this| {
            if let Some(crate::studio_model::LayerSource::File { file }) = this
                .document
                .layer_mut(layer)
                .map(|record| &mut record.source)
            {
                file.follows = Some(follows);
                followed = true;
            }
        });
        let name = file_name(&restoring.path);
        if !followed {
            self.say(&format!(
                "{name} is written, but its layer was removed meanwhile, so no layer follows the file."
            ));
            return;
        }
        self.file_layers.followed.insert(layer, true);
        if !restoring.launch {
            self.say(&format!("{name} is written. Its layer follows the file."));
            return;
        }
        match self.launch_editor(&restoring.path) {
            Ok(()) => self.say(&format!(
                "Opened {name} in its default app. When you save the file there, its layer shows the edit."
            )),
            Err(reason) => self.say(&format!("{name} is written, but {reason}")),
        }
    }

    /// Looks at the files the layers follow, about once a second, and
    /// starts copying the first one whose size or time differ from what
    /// its layer shows, or whose copy the picture's folder lacks. Only
    /// each file's size and time are read here.
    fn look_at_followed_files(
        &mut self,
        picture: &PictureId,
        folder: &Path,
        current: &HashMap<Uuid, LayerFile>,
    ) {
        if self.file_layers.taking.is_some()
            || self
                .file_layers
                .looked
                .is_some_and(|last| last.elapsed() < LOOK_EVERY)
        {
            return;
        }
        self.file_layers.looked = Some(Instant::now());
        // Whether each followed file is there is kept for the inspector,
        // which does not read the disk as it draws.
        let seen: Vec<_> = current
            .iter()
            .filter_map(|(id, file)| {
                let path = file.follows.as_ref()?;
                Some((*id, file, size_and_time(path).ok()))
            })
            .collect();
        self.file_layers.followed = seen
            .iter()
            .map(|(id, _, seen)| (*id, seen.is_some()))
            .collect();
        let not_copied = &self.file_layers.not_copied;
        let changed = seen.iter().find_map(|(id, file, seen)| {
            let seen = (*seen)?;
            let path = file.follows.as_ref()?;
            let has_copy = folder.join(file.stored_name()).is_file();
            copy_again(file, seen, has_copy, not_copied.get(id).copied())
                .then(|| (*id, path.clone(), file.name.clone(), seen))
        });
        let Some((layer, path, name, seen)) = changed else {
            return;
        };
        let folder = folder.to_path_buf();
        let done = spawn("copy layer file", move || {
            take_in(&path, &folder, &name).map(|(stamp, _)| stamp)
        });
        self.file_layers.taking = Some(Taking {
            picture: picture.clone(),
            layer,
            seen,
            done,
        });
    }
}

/// A file's name, for a person to read.
pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_copied_under_the_name_its_content_gives_it() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("Retouched.TIF");
        std::fs::write(&source, b"a retouched picture").unwrap();
        let files = folder.path().join("Iris.files");
        let (stamp, new) = take_in(&source, &files, "Retouched.TIF").unwrap();
        let direct = FileStamp::of(&source).unwrap();
        assert_eq!(stamp, direct);
        assert!(new);
        let copy = files.join(format!("{}.tif", stamp.sha256));
        assert_eq!(std::fs::read(&copy).unwrap(), b"a retouched picture");
        // The same content again leaves one copy and no temporary file.
        assert!(!take_in(&source, &files, "Retouched.TIF").unwrap().1);
        let kept: Vec<_> = std::fs::read_dir(&files)
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        assert_eq!(kept, [format!("{}.tif", stamp.sha256)]);
        // A new save is a new copy; the one before stays until its layer
        // has moved on.
        std::fs::write(&source, b"retouched again").unwrap();
        let (again, _) = take_in(&source, &files, "Retouched.TIF").unwrap();
        assert_ne!(again.sha256, stamp.sha256);
        assert!(copy.is_file());
        assert!(files.join(format!("{}.tif", again.sha256)).is_file());
        // A file that is gone is an error that says which.
        let gone = take_in(&folder.path().join("gone.tif"), &files, "gone.tif").unwrap_err();
        assert!(gone.contains("gone.tif"), "{gone}");
    }

    fn layer_file(sha256: &str, bytes: u64, modified_nanos: u64) -> LayerFile {
        LayerFile {
            name: "Retouched.tif".to_string(),
            stamp: FileStamp {
                bytes,
                modified_nanos,
                sha256: sha256.to_string(),
            },
            follows: None,
            origin: None,
        }
    }

    #[test]
    fn a_copy_is_kept_while_the_document_or_its_history_shows_it() {
        let before = layer_file("aaa", 10, 1);
        let now = layer_file("bbb", 12, 2);
        let nowhere = |_: &str| false;
        // Nothing shows the content before: its copy can go.
        let kept = vec![("the layer Retouched".to_string(), now.clone())];
        assert!(!copy_is_needed(&before, &kept, nowhere));
        // An edit to undo shows it: Undo must find the copy.
        assert!(copy_is_needed(&before, &kept, |sha256| sha256 == "aaa"));
        // Another layer, or a Background extraction's reference image,
        // keeps the same content.
        let kept = vec![
            ("the layer Retouched".to_string(), now),
            ("a background extraction".to_string(), before.clone()),
        ];
        assert!(copy_is_needed(&before, &kept, nowhere));
    }

    #[test]
    fn a_followed_file_whose_copy_failed_waits_until_it_changes() {
        let file = layer_file("aaa", 10, 1);
        // As the layer shows it, with its copy in the folder: nothing to do.
        assert!(!copy_again(&file, (10, 1), true, None));
        // Saved again, or its copy is gone: copied.
        assert!(copy_again(&file, (12, 2), true, None));
        assert!(copy_again(&file, (10, 1), false, None));
        // A copy of this size and time failed: not tried again, so the
        // failure is reported once.
        assert!(!copy_again(&file, (12, 2), true, Some((12, 2))));
        assert!(!copy_again(&file, (10, 1), false, Some((10, 1))));
        // The file changed since the failure: copied again.
        assert!(copy_again(&file, (14, 3), true, Some((12, 2))));
    }
}
