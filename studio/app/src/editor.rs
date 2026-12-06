//! The round trip to another editor, such as Photoshop.
//!
//! **Open in external editor** exports the picture a row shows beside the
//! document, adds a layer on top of every layer that shows the file, and
//! opens the file. The file is the whole frame, not the crop, so it lines
//! up with the picture. When the editor saves, the layer shows the edit: a
//! file layer follows its file (see [`super::file_layers`]). The layer is
//! hidden, masked, blended or removed like any layer, and **Open in
//! external editor** on the layer opens its file again.
//!
//! Settings › External editor chooses the file's format (a 16-bit TIFF
//! unless changed) and the app that opens it (the file's default app
//! unless changed). Both are kept in `canvas.json` with Studio's other
//! settings.
//!
//! A file that is there is never written over: each export takes the next
//! free name, such as `Iris.edit-2.tif`.

use super::file_layers::{file_name, Then};
use super::Studio;
use crate::studio_model::{open_in_editor_command, Place};
use gpui::{div, prelude::*, rgb, Context, PathPromptOptions};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// The format a picture is written in for an editor. Each is a format a
/// file layer reads back, and each holds the picture in Studio's working
/// space, so the layer shows the saved file as the editor left it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum EditorFormat {
    /// A TIFF at 16 bits: what most editors open. Values brighter than
    /// SDR white are clipped.
    #[default]
    #[serde(rename = "tiff-16")]
    Tiff16,
    /// A TIFF of 32-bit floats, which keeps every value, an HDR picture's
    /// above SDR white included.
    #[serde(rename = "tiff-32")]
    Tiff32,
    /// XISF, PixInsight's own format, as 32-bit floats.
    #[serde(rename = "xisf")]
    Xisf,
    /// FITS as 32-bit floats.
    #[serde(rename = "fits")]
    Fits,
}

impl EditorFormat {
    pub(super) const ALL: [Self; 4] = [Self::Tiff16, Self::Tiff32, Self::Xisf, Self::Fits];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Tiff16 => "16-bit TIFF",
            Self::Tiff32 => "32-bit TIFF",
            Self::Xisf => "XISF",
            Self::Fits => "FITS",
        }
    }

    /// The file's extension, which the export writes the format by.
    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Tiff16 | Self::Tiff32 => "tif",
            Self::Xisf => "xisf",
            Self::Fits => "fits",
        }
    }

    /// Whether a TIFF holds 32-bit floats.
    pub(super) fn tiff_float(self) -> bool {
        self == Self::Tiff32
    }

    /// The format with this key, as the control commands give it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn from_key(key: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(key.to_string())).ok()
    }
}

/// The name an app goes by in Studio's messages: `Adobe Photoshop 2026`
/// for `/Applications/Adobe Photoshop 2026/Adobe Photoshop 2026.app`, and
/// `PixInsight` for `C:\Program Files\PixInsight\bin\PixInsight.exe`.
pub(super) fn app_name(app: &Path) -> String {
    app.file_stem().map_or_else(
        || app.display().to_string(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

/// Why `app` cannot open a file for an editor, if it cannot: on macOS it
/// must be an application's `.app`, and elsewhere a program's file.
pub(super) fn app_refused(app: &Path) -> Option<String> {
    let name = app_name(app);
    if cfg!(target_os = "macos") {
        let bundle = app
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("app"));
        if !bundle {
            return Some(format!(
                "{name} is not an application. Choose an app that ends in .app."
            ));
        }
        if !app.is_dir() {
            return Some(format!(
                "{name} is no longer at {}. Choose the app again under Settings › External editor.",
                app.display()
            ));
        }
    } else if !app.is_file() {
        return Some(format!(
            "{name} is no longer at {}. Choose the program again under Settings › External editor.",
            app.display()
        ));
    }
    None
}

/// How many numbered names the file for an editor tries before it takes a
/// name no other file can have.
const NUMBERED_NAMES: usize = 100;

/// The file a picture is written to for an editor: beside the document,
/// or beside the store when the document has not been saved. The first of
/// `<name>.edit.<extension>`, `<name>.edit-2.<extension>`, … that `free`
/// allows, so a file that is there, which may hold a person's edit, is
/// never written over.
pub(super) fn editor_file(
    document: Option<&Path>,
    store: &Path,
    name: &str,
    extension: &str,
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
            1 => folder.join(format!("{stem}.edit.{extension}")),
            number => folder.join(format!("{stem}.edit-{number}.{extension}")),
        })
        .find(|path| free(path))
        .unwrap_or_else(|| {
            folder.join(format!(
                "{stem}.edit-{}.{extension}",
                uuid::Uuid::new_v4().simple()
            ))
        })
}

impl Studio {
    /// Exports the picture at `place` for an editor, in the format chosen
    /// in Settings. Once the file is written, a layer that shows it is
    /// added on top of every layer, and with `launch` the file opens in the
    /// app chosen in Settings. Returns the file, or why the export did not
    /// start.
    pub(super) fn open_in_editor(&mut self, place: Place, launch: bool) -> Result<PathBuf, String> {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return Err(
                "Only a picture opened from a store can be opened in an editor.".to_string(),
            );
        };
        // The export's file becomes a layer: when it could not, nothing is
        // exported.
        self.file_layer_ready()?;
        let format = self.canvas_settings.editor_format;
        let path = editor_file(
            self.document_path(),
            &store,
            &self.document.name,
            format.extension(),
            |path| !path.exists(),
        );
        self.start_export_of(
            path.clone(),
            Some(super::export::ForEditor {
                launch,
                tiff_float: format.tiff_float(),
            }),
            place,
        )?;
        Ok(path)
    }

    /// Adds the layer that shows the file an export wrote for an editor,
    /// and with `launch` opens the file there once the layer is added.
    pub(super) fn exported_for_editor(&mut self, path: &Path, launch: bool) -> Result<(), String> {
        self.add_file_layer(path.to_path_buf(), None, Then::ForEditor { launch })
    }

    /// The app a file for an editor opens in, as the messages call it.
    pub(super) fn editor_app_name(&self) -> String {
        self.canvas_settings
            .editor_app
            .as_deref()
            .map_or_else(|| "its default app".to_string(), app_name)
    }

    /// The line that says the file `name` opened in the editor.
    pub(super) fn opened_in_editor(&self, name: &str) -> String {
        format!(
            "Opened {name} in {}. When you save the file there, its layer shows the edit.",
            self.editor_app_name()
        )
    }

    /// Opens `path` in the app chosen in Settings, or in its default app.
    pub(super) fn launch_editor(&self, path: &Path) -> Result<(), String> {
        let app = self.canvas_settings.editor_app.as_deref();
        if let Some(reason) = app.and_then(app_refused) {
            return Err(reason);
        }
        let mut child = open_in_editor_command(app.map(Path::as_os_str), path)
            .spawn()
            .map_err(|error| format!("it could not be opened: {error}"))?;
        // `open`, `start` and `xdg-open` end once the editor has the file;
        // a program chosen on Windows or Linux is the editor itself and ends
        // when it quits. Waiting on a thread of its own leaves no finished
        // process behind either way.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    /// Opens the file a file layer follows in the editor, with `launch`.
    /// The file keeps its own format. When that file is gone, as on
    /// another computer, the picture's own copy is written beside the
    /// document first, on a thread of its own, and the layer follows the
    /// new file once it is written. Returns the file.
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
                let path = editor_file(
                    self.document_path(),
                    &store,
                    &self.document.name,
                    &extension,
                    |path| !path.exists(),
                );
                // The copy can be as large as the picture, so it is
                // written on a thread of its own. The layer follows the
                // file, and the file opens, once it is written.
                self.restore_layer_file(
                    layer,
                    folder.join(file.stored_name()),
                    path.clone(),
                    launch,
                )?;
                return Ok(path);
            }
        };
        if launch {
            self.launch_editor(&path)?;
            self.say(&self.opened_in_editor(&file_name(&path)));
        }
        Ok(path)
    }

    /// Keeps the format a picture is written in for an editor.
    pub(super) fn choose_editor_format(&mut self, format: EditorFormat) {
        self.canvas_settings.editor_format = format;
        self.keep_canvas_settings("The external editor setting");
    }

    /// Keeps the app a file for an editor opens in: `None` for the file's
    /// default app. Returns why the app was not kept, if it was not.
    pub(super) fn choose_editor_app(&mut self, app: Option<PathBuf>) -> Result<(), String> {
        if let Some(reason) = app.as_deref().and_then(app_refused) {
            return Err(reason);
        }
        self.canvas_settings.editor_app = app;
        self.keep_canvas_settings("The external editor setting");
        Ok(())
    }

    /// Asks which app opens a file for an editor, then keeps it.
    fn pick_editor_app(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use this app".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(apps))) = picked.await else {
                return;
            };
            let Some(app) = apps.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.editor_line = this.choose_editor_app(Some(app)).err();
                cx.notify();
            });
        })
        .detach();
    }

    /// The Settings page's External editor block: the format a picture is
    /// written in for an editor, and the app that opens it.
    pub(super) fn editor_settings_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let chosen = self.canvas_settings.editor_format;
        let mut formats = Self::segmented();
        for (index, format) in EditorFormat::ALL.into_iter().enumerate() {
            formats = formats.child(Self::act(
                format.label(),
                ("editor-format", index),
                format == chosen,
                cx,
                move |this| this.choose_editor_format(format),
            ));
        }
        let app = self.canvas_settings.editor_app.clone();
        let apps = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_sm().child(match &app {
                Some(app) => app_name(app),
                None => "The file's default app".to_string(),
            }))
            .children(
                app.as_ref()
                    .map(|app| Self::note(app.display().to_string())),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Self::button("Choose app…", "editor-app-choose", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.pick_editor_app(cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                    )
                    .children(app.is_some().then(|| {
                        Self::act("Use default app", "editor-app-default", false, cx, |this| {
                            this.editor_line = this.choose_editor_app(None).err();
                        })
                    })),
            )
            .children(self.editor_line.clone().map(Self::note));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_md()
            .bg(rgb(super::panes::PANE))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("External editor"),
            )
            .child(Self::field("File format", formats))
            .child(Self::note(
                "Open in external editor writes the picture in this format. A 16-bit TIFF opens in almost any editor, such as Photoshop or Affinity Photo, but clips values brighter than white. A 32-bit TIFF keeps every value, for an HDR picture. XISF is PixInsight's own format, and FITS opens in most astronomy programs; both hold 32-bit floats. Save the file in the same format so its layer can show the edit.",
            ))
            .child(Self::field("Open with", apps))
            .child(Self::note(if cfg!(target_os = "macos") {
                "The app that opens the file, such as PixInsight or Adobe Photoshop. With none chosen, the file opens in the app macOS uses for its format."
            } else {
                "The program that opens the file, such as PixInsight or Photoshop. With none chosen, the file opens in the program the system uses for its format."
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_for_an_editor_sits_beside_the_document() {
        let store = Path::new("/data/iris.pgtiles");
        assert_eq!(
            editor_file(
                Some(Path::new("/work/Iris v2.json")),
                store,
                "Iris",
                "tif",
                |_| { true }
            ),
            Path::new("/work/Iris v2.edit.tif")
        );
        assert_eq!(
            editor_file(None, store, "Iris", "tif", |_| true),
            Path::new("/data/Iris.edit.tif")
        );
        // The format chosen in Settings names the file's extension.
        assert_eq!(
            editor_file(None, store, "Iris", EditorFormat::Xisf.extension(), |_| {
                true
            }),
            Path::new("/data/Iris.edit.xisf")
        );
    }

    #[test]
    fn each_editor_format_is_written_and_read_back_by_its_name() {
        // Settings kept before the choice existed write a 16-bit TIFF.
        assert_eq!(EditorFormat::default(), EditorFormat::Tiff16);
        assert_eq!(
            serde_json::to_string(&EditorFormat::ALL).unwrap(),
            r#"["tiff-16","tiff-32","xisf","fits"]"#
        );
        for format in EditorFormat::ALL {
            let key = serde_json::to_value(format).unwrap();
            assert_eq!(EditorFormat::from_key(key.as_str().unwrap()), Some(format));
            // Every format is one a file layer reads back.
            let file = PathBuf::from(format!("Iris.edit.{}", format.extension()));
            assert!(super::super::file_layers::is_layer_file(&file), "{file:?}");
        }
        assert_eq!(EditorFormat::from_key("png"), None);
        assert!(EditorFormat::Tiff32.tiff_float());
        assert!(!EditorFormat::Tiff16.tiff_float());
    }

    #[test]
    fn an_app_goes_by_its_name_and_must_be_there() {
        assert_eq!(
            app_name(Path::new(
                "/Applications/Adobe Photoshop 2026/Adobe Photoshop 2026.app"
            )),
            "Adobe Photoshop 2026"
        );
        assert_eq!(
            app_name(Path::new("/opt/PixInsight/bin/PixInsight")),
            "PixInsight"
        );
        let folder = tempfile::tempdir().unwrap();
        let gone = folder.path().join("Gone.app");
        let reason = app_refused(&gone).unwrap();
        assert!(reason.starts_with("Gone is no longer at"), "{reason}");
        let here = if cfg!(target_os = "macos") {
            let bundle = folder.path().join("Editor.app");
            std::fs::create_dir(&bundle).unwrap();
            // A file that is not an application is refused on macOS.
            let file = folder.path().join("notes.txt");
            std::fs::write(&file, "").unwrap();
            let reason = app_refused(&file).unwrap();
            assert!(reason.contains("not an application"), "{reason}");
            bundle
        } else {
            let program = folder.path().join("editor");
            std::fs::write(&program, "").unwrap();
            program
        };
        assert_eq!(app_refused(&here), None);
    }

    #[test]
    fn a_file_that_is_there_is_never_written_over() {
        let store = Path::new("/data/iris.pgtiles");
        let document = Some(Path::new("/work/Iris.json"));
        // The first file holds a person's edit, so the next name is taken.
        let taken = [Path::new("/work/Iris.edit.tif")];
        assert_eq!(
            editor_file(document, store, "Iris", "tif", |path| !taken
                .contains(&path)),
            Path::new("/work/Iris.edit-2.tif")
        );
        let taken = [
            Path::new("/work/Iris.edit.tif"),
            Path::new("/work/Iris.edit-2.tif"),
        ];
        assert_eq!(
            editor_file(document, store, "Iris", "tif", |path| !taken
                .contains(&path)),
            Path::new("/work/Iris.edit-3.tif")
        );
        // With every numbered name taken, a name no file has.
        let fallback = editor_file(document, store, "Iris", "tif", |_| false);
        let name = fallback.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            name.starts_with("Iris.edit-") && name.ends_with(".tif"),
            "{name}"
        );
        assert_eq!(fallback.parent(), Some(Path::new("/work")));
    }
}
