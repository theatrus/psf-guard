//! The round trip to another editor, such as Photoshop.
//!
//! **Open in external editor** exports the picture a row shows as a 16-bit
//! TIFF beside the document, adds a layer on top of every layer that shows
//! the file, and opens the file in its default app. The file is the whole
//! frame, not the crop, so it lines up with the picture. When the editor
//! saves, the layer shows the edit: a file layer follows its file (see
//! [`super::file_layers`]). The layer is hidden, masked, blended or removed
//! like any layer, and **Open in external editor** on the layer opens its
//! file again.
//!
//! A file that is there is never written over: each export takes the next
//! free name, such as `Iris.edit-2.tif`.

use super::file_layers::{file_name, Then};
use super::Studio;
use crate::studio_model::{open_in_editor_command, LayerSource, Place};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// How many numbered names the file for an editor tries before it takes a
/// name no other file can have.
const NUMBERED_NAMES: usize = 100;

/// The file a picture is written to for an editor: beside the document,
/// or beside the store when the document has not been saved. The first of
/// `<name>.edit.tif`, `<name>.edit-2.tif`, … that `free` allows, so a file
/// that is there, which may hold a person's edit, is never written over.
pub(super) fn editor_file(
    document: Option<&Path>,
    store: &Path,
    name: &str,
    free: impl Fn(&Path) -> bool,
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
        .find(|path| free(path))
        .unwrap_or_else(|| {
            folder.join(format!("{stem}.edit-{}.tif", uuid::Uuid::new_v4().simple()))
        })
}

impl Studio {
    /// Exports the picture at `place` for an editor. Once the file is
    /// written, a layer that shows it is added on top of every layer, and
    /// with `launch` the file opens in its default app. Returns the file,
    /// or why the export did not start.
    pub(super) fn open_in_editor(&mut self, place: Place, launch: bool) -> Result<PathBuf, String> {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return Err(
                "Only a picture opened from a store can be opened in an editor.".to_string(),
            );
        };
        let path = editor_file(self.document_path(), &store, &self.document.name, |path| {
            !path.exists()
        });
        self.start_export_of(
            path.clone(),
            Some(super::export::ForEditor { launch }),
            place,
        )?;
        Ok(path)
    }

    /// Adds the layer that shows the file an export wrote for an editor,
    /// and with `launch` opens the file there once the layer is added.
    pub(super) fn exported_for_editor(&mut self, path: &Path, launch: bool) -> Result<(), String> {
        self.add_file_layer(path.to_path_buf(), None, Then::ForEditor { launch })
    }

    /// Opens `path` in its default app.
    pub(super) fn launch_editor(&self, path: &Path) -> Result<(), String> {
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

    /// Opens the file a file layer follows in its default app, with
    /// `launch`. When that file is gone, as on another computer, the
    /// picture's own copy is written beside the document first, and the
    /// layer follows the new file. Returns the file.
    pub(super) fn open_layer_in_editor(
        &mut self,
        layer: Uuid,
        launch: bool,
    ) -> Result<PathBuf, String> {
        let Some(file) = self
            .layer(layer)
            .and_then(|record| record.source.file())
            .cloned()
        else {
            return Err("The layer does not show a file.".to_string());
        };
        let path = match file.follows.as_ref().filter(|path| path.is_file()) {
            Some(path) => path.clone(),
            None => {
                let (Some(store), Some(folder)) = (
                    self.store_path().map(Path::to_path_buf),
                    self.layer_files_folder(),
                ) else {
                    return Err("The picture has no folder to write the file to.".to_string());
                };
                let extension = Path::new(&file.name).extension().map_or_else(
                    || "tif".to_string(),
                    |extension| extension.to_string_lossy().to_string(),
                );
                let path = editor_file(self.document_path(), &store, &self.document.name, |path| {
                    !path.with_extension(&extension).exists()
                })
                .with_extension(&extension);
                std::fs::copy(folder.join(file.stored_name()), &path)
                    .map_err(|error| format!("{} could not be written: {error}", path.display()))?;
                // Which file the layer follows is Studio's record, not an
                // edit to undo.
                let follows = path.clone();
                self.studio_change(move |this| {
                    if let Some(LayerSource::File { file }) = this
                        .document
                        .layer_mut(layer)
                        .map(|record| &mut record.source)
                    {
                        file.follows = Some(follows);
                    }
                });
                path
            }
        };
        if launch {
            self.launch_editor(&path)?;
            self.say(&format!(
                "Opened {} in its default app. Save it there and its layer shows the edit.",
                file_name(&path)
            ));
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_file_that_is_there_is_never_written_over() {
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
