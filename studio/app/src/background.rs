//! A Background extraction step's method: the multiscale model's settings,
//! its reference image, and GraXpert's settings.
//!
//! The settings are PSF Guard's, read and written through
//! [`psf_studio_core::background_method`]. A change runs when the tools
//! run, as a change of a protected region does: the store is prepared again
//! with the new model, the reference image is placed on the picture, and
//! GraXpert runs on each input.
//!
//! A reference image is a file a person chooses. The picture keeps its own
//! copy in the folder beside its document, named by its content, as a file
//! layer's file is kept, so the picture does not depend on where the file
//! was, and the copy goes into a workspace file and to a server with the
//! layers' files. A file whose header has no plate solution is plate
//! solved from its stars when it is chosen, and the step's settings keep
//! the solution with the file.

use gpui::{div, prelude::*, Context, PathPromptOptions};
use psf_studio_core::background_method::{self, Method, GRAXPERT_SMOOTHING, SETTINGS};
use psf_studio_core::tools::graxpert;
use serde_json::Value;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use super::file_layers::{file_name, take_in};
use super::{SliderId, Studio};
use crate::studio_model::{stored_file_name, LayerFile, StepKind};

/// The slider of GraXpert's Smoothing, after the multiscale model's.
const GRAXPERT_SMOOTHING_SLIDER: usize = SETTINGS.len();

/// The extensions of the files a reference image can be.
const REFERENCE_EXTENSIONS: [&str; 6] = ["fits", "fit", "fts", "xisf", "tif", "tiff"];

/// Whether the file at `path` can be a reference image, by its extension.
fn is_reference_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            REFERENCE_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(extension))
        })
}

/// A reference image as a step's settings record it: the picture's copy of
/// the file, and the plate solution made of it when its header has none.
struct Reference {
    file: LayerFile,
    solution: Option<Value>,
    /// Whether the picture's folder did not have the file's content before
    /// this copy was made.
    new: bool,
}

/// Why the copy of a reference image cannot be read as an image, if it
/// cannot: a FITS or XISF file by its header, a TIFF by reading it.
fn unreadable(copy: &Path) -> Option<String> {
    if psf_studio_core::image_io::is_image_path(copy) {
        seiza_image_io::read_astronomy(copy)
            .err()
            .map(|error| error.to_string())
    } else {
        seiza_image_io::open(copy)
            .err()
            .map(|error| error.to_string())
    }
}

/// Why a reference image was not recorded in a step's settings, if it was
/// not. `settings` is the step's settings after the change, or `None` for
/// a step the document no longer has, and `wanted` the file that was to be
/// recorded, or `None` to remove the step's reference image.
fn not_recorded(settings: Option<&Value>, wanted: Option<&LayerFile>) -> Option<&'static str> {
    let Some(settings) = settings else {
        return Some("the Background extraction step is no longer in the document");
    };
    if wanted.is_some() && background_method::method(settings) != Method::Multiscale {
        return Some("the Background extraction step no longer uses the Multiscale method");
    }
    (background_method::reference(settings).as_ref() != wanted)
        .then_some("the Background extraction step's settings could not be changed")
}

/// Copies the file at `file` into `folder`, a picture's files folder, under
/// the name its content gives it, and plate solves the copy from its stars
/// when its header has no plate solution. `catalogs` is the folder the
/// solve reads the star catalog and the blind index from, or `None` for
/// Seiza's standard places.
///
/// Refuses a file that is not a FITS, XISF or TIFF file, one that cannot
/// be read, and one that has no plate solution and cannot be solved:
/// without a plate solution the reference cannot be placed on the picture.
/// The error tells a file that could not be read from one that could not
/// be plate solved. A refused file leaves no copy, unless the picture had
/// that content already.
fn copy_reference(
    file: &Path,
    folder: &Path,
    catalogs: Option<&Path>,
) -> Result<Reference, String> {
    let name = file_name(file);
    if !is_reference_file(file) {
        return Err(format!("{name} is not a FITS, XISF or TIFF file."));
    }
    let (stamp, new) = take_in(file, folder, &name)?;
    let copy = folder.join(stored_file_name(&stamp.sha256, &name));
    let refused = |why: String| {
        if new {
            let _ = std::fs::remove_file(&copy);
        }
        why
    };
    if let Some(why) = unreadable(&copy) {
        return Err(refused(format!("the file could not be read: {why}")));
    }
    let solution =
        psf_studio_core::background_reference::solve(&copy, catalogs).map_err(|why| {
            refused(format!(
                "its header has no plate solution, and it could not be plate solved from its \
                 stars: {why}"
            ))
        })?;
    Ok(Reference {
        file: LayerFile {
            name,
            stamp,
            follows: None,
            origin: None,
        },
        solution,
        new,
    })
}

const SURFACE_HELP: &str = "Surface fits a plane or a gentle curve through quiet patches of sky, and chooses between them. It suits an even gradient across the frame.";

const MULTISCALE_HELP: &str = "Multiscale models the background from the whole frame down to Scale, a share of the frame's longer side, so it follows a glow from one corner that a curve cannot. Stars, and objects smaller than about half of Scale, stay out of the model; draw a protected region over a larger object, or raise Scale. Smoothness evens each scale across its neighbours. Object protection sets how far a region the size of Scale is held to its surroundings: lower it if a real gradient that size is left in.";

const REFERENCE_HELP: &str = "A reference image is another picture of the same sky that does not have this picture's gradient: a wider field, or a survey image. With one, the model is fitted to what this picture has and the reference has not. An object of any size then stays in the picture, and Scale can be much smaller. The reference must be linear, as stacked and not stretched, and have no gradient of its own: a gradient in the reference is added to this picture. Choose a FITS, XISF or TIFF file. PSF Studio copies the file into the picture's folder and reads the plate solution in its header. When the header has none, PSF Studio plate solves the file from its stars, which can take a minute, and keeps the solution with the picture. When the tools run, the reference is placed on this picture. Red, green and blue are each fitted against the same channel of a color reference, and every other input against the mean of its three channels; a mono reference is used for every input. Where the reference does not cover this picture, the model continues from the sky the reference does cover, so a gradient there is corrected less well.";

const GRAXPERT_HELP: &str = "GraXpert finds the background with its AI model. It runs on each input when the tools run, and PSF Studio keeps the result, so the same settings do not run it again. Smoothing sets how smooth the model is: 0 follows the sky most closely, and 1 is the smoothest. Correction subtracts the model from the input, or divides the input by it, which suits a gradient that scales with the signal, such as vignetting. Protected regions do not apply to GraXpert.";

impl Studio {
    /// A Background extraction step's settings, as stored.
    fn background_settings(&self, step: Uuid) -> Option<Value> {
        let (_, record) = self.document.step(step)?;
        match &record.kind {
            StepKind::Operation { settings, .. } => Some(settings.clone()),
            StepKind::Heal { .. } => None,
        }
    }

    /// Changes a Background extraction step's settings.
    fn change_background(&mut self, step: Uuid, change: impl FnOnce(&mut Value)) {
        let Some(mut settings) = self.background_settings(step) else {
            return;
        };
        change(&mut settings);
        self.document.set_step_settings(step, settings);
    }

    /// Applies a slider's new position, from 0 to 1, to one setting of the
    /// selected Background extraction step: a setting of the multiscale
    /// model, or GraXpert's Smoothing.
    pub(super) fn background_slider_moved(&mut self, index: usize, position: f32) {
        let Some(step) = self.selected_background_step() else {
            return;
        };
        let position = f64::from(position);
        self.change_background(step, |settings| {
            if index == GRAXPERT_SMOOTHING_SLIDER {
                background_method::set_smoothing(settings, GRAXPERT_SMOOTHING.at(position));
            } else if let Some(setting) = SETTINGS.get(index) {
                background_method::set_value(settings, setting, setting.at(position));
            }
        });
    }

    /// The folder the open picture keeps a reference image in, or why it
    /// cannot keep one.
    fn reference_folder(&self) -> Result<PathBuf, String> {
        let store = self
            .store_path()
            .ok_or("Open a picture first: a reference image belongs to a picture.")?;
        let files = self.layer_files_folder().ok_or(
            "The picture has no document to keep the file beside. Open it from the start page.",
        )?;
        // The tools read the file from the folder beside the picture's
        // sources, which is this folder for every picture Studio makes.
        let sources = psf_studio_core::tools::host::sources_folder(store);
        if files != psf_studio_core::background_reference::files_folder(&sources) {
            return Err(
                "This picture's document and its store have different names, so the tools \
                 would not find a reference image kept beside the document."
                    .to_string(),
            );
        }
        Ok(files)
    }

    /// Asks which file is the reference image of the Background extraction
    /// step `step`, copies it into the picture's folder, and records it in
    /// the step's settings.
    pub(super) fn pick_background_reference(&mut self, step: Uuid, cx: &mut Context<Self>) {
        let folder = match self.reference_folder() {
            Ok(folder) => folder,
            Err(reason) => {
                self.say(&reason);
                return;
            }
        };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Use as the reference image".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = picked.await else {
                return;
            };
            let Some(file) = files.into_iter().next() else {
                return;
            };
            // The file is copied and, when its header has no plate
            // solution, plate solved on a thread of its own: a reference
            // can be hundreds of megabytes, and a solve can take a minute.
            let Ok((picture, name)) = this.update(cx, |this, cx| {
                let name = file_name(&file);
                this.say(&format!(
                    "Reading {name}: copying it into the picture's folder, and plate solving \
                     it if its header has no plate solution…"
                ));
                cx.notify();
                (this.picture_id(), name)
            }) else {
                return;
            };
            let catalogs = super::settings::solve_folder();
            let copied = cx
                .background_executor()
                .spawn(async move { copy_reference(&file, &folder, catalogs.as_deref()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // The copy belongs to the picture that was open when the
                // file was chosen.
                if this.picture_id() != picture {
                    return;
                }
                match copied {
                    Ok(reference) => {
                        if let Err(why) = this.set_background_reference(step, Some(&reference)) {
                            this.say(&why);
                        }
                    }
                    Err(why) => this.say(&format!(
                        "{name} was not used as the reference image: {why}"
                    )),
                }
                this.refresh_canvas();
                cx.notify();
            });
        })
        .detach();
    }

    /// Copies the file at `path` into the picture's folder and makes it
    /// the reference image of the Background extraction step `step`, or
    /// with no path removes the step's reference image. The copy, and the
    /// plate solve of a file whose header has no plate solution, are made
    /// before this returns: the control socket's way, which has no file
    /// prompt to wait for.
    #[cfg(target_os = "macos")]
    pub(super) fn background_reference_from(
        &mut self,
        step: Uuid,
        path: Option<&Path>,
    ) -> Result<(), String> {
        let settings = self
            .background_settings(step)
            .ok_or("no step has that id")?;
        if background_method::method(&settings) != Method::Multiscale {
            return Err("a reference image belongs to the Multiscale method".to_string());
        }
        match path {
            None => self.set_background_reference(step, None),
            Some(path) => {
                let folder = self.reference_folder()?;
                let catalogs = super::settings::solve_folder();
                let reference =
                    copy_reference(path, &folder, catalogs.as_deref()).map_err(|why| {
                        format!(
                            "{} was not used as the reference image: {why}",
                            file_name(path)
                        )
                    })?;
                self.set_background_reference(step, Some(&reference))
            }
        }
    }

    /// Records `reference` as the reference image of the step `step`, or
    /// removes the one it has, and reports the change in the status line.
    ///
    /// The step may have been removed, or given another method, while the
    /// file was copied and plate solved. Nothing is recorded then: the
    /// error explains why, and the copy made for this reference is removed
    /// unless the document, or an edit to undo or redo, keeps that content.
    fn set_background_reference(
        &mut self,
        step: Uuid,
        reference: Option<&Reference>,
    ) -> Result<(), String> {
        let wanted = reference.map(|reference| &reference.file);
        self.change_background(step, |settings| {
            background_method::set_reference(
                settings,
                wanted,
                reference.and_then(|reference| reference.solution.as_ref()),
            );
        });
        let settings = self.background_settings(step);
        if let Some(why) = not_recorded(settings.as_ref(), wanted) {
            return Err(match reference {
                Some(reference) => {
                    self.remove_unrecorded_reference(reference);
                    format!(
                        "{} was not recorded as the reference image: {why}.",
                        reference.file.name
                    )
                }
                None => format!("The reference image was not removed: {why}."),
            });
        }
        match reference {
            Some(reference) => {
                let solved = match &reference.solution {
                    Some(solution) => format!(
                        " It was plate solved from {} stars.",
                        solution["matched_stars"].as_u64().unwrap_or(0)
                    ),
                    None => String::new(),
                };
                self.say(&format!(
                    "{} is the reference image.{solved} It is used when the tools run.",
                    reference.file.name
                ));
            }
            None => self.say("The reference image is removed."),
        }
        Ok(())
    }

    /// Removes the copy made for a reference image that was not recorded,
    /// when this copy brought the content to the picture's folder and
    /// nothing keeps it: no layer, no Background extraction step, and no
    /// edit to undo or redo.
    fn remove_unrecorded_reference(&mut self, reference: &Reference) {
        if !reference.new {
            return;
        }
        let stored = reference.file.stored_name();
        let kept = self
            .document
            .kept_files()
            .iter()
            .any(|(_, file)| file.stored_name() == stored);
        if kept || self.history_mentions(&reference.file.stamp.sha256) {
            return;
        }
        if let Some(folder) = self.layer_files_folder() {
            let _ = std::fs::remove_file(folder.join(stored));
        }
    }

    /// The reference image of a multiscale Background extraction step: the
    /// file's name with buttons to change and remove it, or a button to
    /// choose one.
    fn background_reference_block(
        &self,
        step: Uuid,
        settings: &Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let choose = |label: &'static str, cx: &mut Context<Self>| {
            Self::button(label, ("background-reference-choose", 0usize), false).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.open_menu = None;
                    this.pick_background_reference(step, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        };
        let control = match background_method::reference(settings) {
            None => div().flex().gap_1().child(choose("Choose…", cx)),
            Some(file) => div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(Self::note(file.name))
                .child(choose("Change…", cx))
                .child(Self::act(
                    "Remove",
                    ("background-reference-remove", 0usize),
                    false,
                    cx,
                    move |this| {
                        if let Err(why) = this.set_background_reference(step, None) {
                            this.say(&why);
                        }
                    },
                )),
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::field("Reference image", control))
            .children(Self::help(REFERENCE_HELP))
    }

    /// GraXpert's settings on a Background extraction step: Smoothing and
    /// Correction, and why GraXpert cannot run here when it cannot.
    fn background_graxpert_block(
        &self,
        step: Uuid,
        settings: &Value,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let smoothing = background_method::smoothing(settings);
        let division = background_method::division(settings);
        let correction = [("Subtraction", false), ("Division", true)]
            .into_iter()
            .enumerate()
            .fold(Self::segmented(), |row, (index, (label, divides))| {
                row.child(Self::act(
                    label,
                    ("background-correction", index),
                    divides == division,
                    cx,
                    move |this| {
                        this.change_background(step, |settings| {
                            background_method::set_division(settings, divides);
                        });
                    },
                ))
            });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(
                self.tool_problem(graxpert::KEY)
                    .map(|why| Self::note(format!("GraXpert cannot run on this computer. {why}"))),
            )
            .child(self.labelled_slider(
                GRAXPERT_SMOOTHING.words(smoothing),
                SliderId::BackgroundParam(GRAXPERT_SMOOTHING_SLIDER),
                GRAXPERT_SMOOTHING.position(smoothing) as f32,
                cx,
            ))
            .child(Self::field("Correction", correction))
    }

    /// The selected Background extraction step's method, with the settings
    /// of the method it has.
    pub(super) fn background_method_block(&self, step: Uuid, cx: &mut Context<Self>) -> gpui::Div {
        let settings = self.background_settings(step).unwrap_or(Value::Null);
        let method = background_method::method(&settings);
        let choices =
            Method::ALL
                .iter()
                .enumerate()
                .fold(Self::segmented(), |row, (index, &choice)| {
                    row.child(Self::act(
                        choice.label(),
                        ("background-method", index),
                        choice == method,
                        cx,
                        move |this| {
                            this.change_background(step, |settings| {
                                background_method::set_method(settings, choice);
                            });
                        },
                    ))
                });
        let block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::field("Method", choices));
        let block = match method {
            Method::Surface => block.children(Self::help(SURFACE_HELP)),
            Method::Multiscale => block
                .children(SETTINGS.iter().enumerate().map(|(index, setting)| {
                    let value = background_method::value(&settings, setting);
                    self.labelled_slider(
                        setting.words(value),
                        SliderId::BackgroundParam(index),
                        setting.position(value) as f32,
                        cx,
                    )
                }))
                .children(Self::help(MULTISCALE_HELP))
                .child(self.background_reference_block(step, &settings, cx)),
            Method::GraXpert => block
                .child(self.background_graxpert_block(step, &settings, cx))
                .children(Self::help(GRAXPERT_HELP)),
        };
        block.children(Self::help(
            "A change of method or of its settings takes effect when the tools run.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_model::FileStamp;

    #[test]
    fn a_file_that_cannot_be_read_is_not_reported_as_unsolved() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("wide.fits");
        std::fs::write(&source, b"not a FITS file").unwrap();
        let files = folder.path().join("Iris.files");
        let why = copy_reference(&source, &files, None).err().unwrap();
        assert!(why.starts_with("the file could not be read: "), "{why}");
        assert!(!why.contains("plate sol"), "{why}");
        // The refused file leaves no copy.
        assert_eq!(std::fs::read_dir(&files).unwrap().count(), 0);
        // A file that is gone is a copy error that shows the file.
        let gone = copy_reference(&folder.path().join("gone.fits"), &files, None)
            .err()
            .unwrap();
        assert!(gone.contains("gone.fits"), "{gone}");
        assert!(!gone.contains("plate sol"), "{gone}");
    }

    #[test]
    fn a_reference_is_reported_only_when_the_step_records_it() {
        let file = LayerFile {
            name: "wide.fits".to_string(),
            stamp: FileStamp {
                bytes: 3,
                modified_nanos: 1,
                sha256: "abc".to_string(),
            },
            follows: None,
            origin: None,
        };
        let mut multiscale = Value::Null;
        background_method::set_method(&mut multiscale, Method::Multiscale);
        // The step took the file.
        let mut recorded = multiscale.clone();
        background_method::set_reference(&mut recorded, Some(&file), None);
        assert_eq!(not_recorded(Some(&recorded), Some(&file)), None);
        // The step was removed while the file was copied.
        assert_eq!(
            not_recorded(None, Some(&file)),
            Some("the Background extraction step is no longer in the document")
        );
        // The step was given another method meanwhile, which keeps no
        // reference image.
        let mut surface = Value::Null;
        background_method::set_method(&mut surface, Method::Surface);
        background_method::set_reference(&mut surface, Some(&file), None);
        assert_eq!(
            not_recorded(Some(&surface), Some(&file)),
            Some("the Background extraction step no longer uses the Multiscale method")
        );
        // Removing a reference image: done once the step has none.
        assert_eq!(not_recorded(Some(&multiscale), None), None);
        assert!(not_recorded(Some(&recorded), None).is_some());
        assert!(not_recorded(None, None).is_some());
    }

    #[test]
    fn a_reference_image_is_a_fits_xisf_or_tiff_file() {
        for name in [
            "wide.fits",
            "wide.FIT",
            "survey.xisf",
            "dss.tif",
            "dss.TIFF",
        ] {
            assert!(is_reference_file(Path::new(name)), "{name}");
        }
        for name in ["wide.png", "wide.jpg", "wide", "notes.txt"] {
            assert!(!is_reference_file(Path::new(name)), "{name}");
        }
    }
}
