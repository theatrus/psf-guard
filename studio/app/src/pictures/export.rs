//! Exporting a picture: the document rendered from its store by
//! `psf_studio_scene::render::render_document`, at full resolution, and
//! written to a file. The render takes nothing from the canvas: every
//! stretch and measure is resolved from the whole image, so an export does
//! not depend on what the canvas shows or on how long the picture has been
//! open. A TIFF keeps the working space, Rec. 2020 on the sRGB curve, and
//! embeds its profile, at 16 bits or as 32-bit floats; a PNG is mapped to
//! Display P3 and embeds that profile; an AVIF is HDR in Rec. 2020 with PQ;
//! FITS and XISF hold the working space's values as 32-bit floats.

use super::Studio;
// What an export is made with apart from the render is in
// `psf-studio-scene`. It keeps its path here.
use crate::studio_model::Place;
use gpui::Context;
pub(super) use psf_studio_scene::export::*;
use psf_studio_scene::render::{
    render_document, FilesFolder, LayerFiles, NoFiles, Progress, RenderDocument, RenderRegion,
    Rendered, ResultsBeside,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// An export made for an external editor: the whole frame, in the format
/// chosen in Settings, which a new layer on top of every layer then shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ForEditor {
    /// Whether the file opens in the editor once its layer is added. A
    /// test that writes the file itself asks for no app.
    pub launch: bool,
    /// Whether a TIFF holds 32-bit floats. The Export block's TIFF depth
    /// is for exports only.
    pub tiff_float: bool,
}

/// An export under way.
pub(super) struct ExportRun {
    pub path: PathBuf,
    /// The share of the picture rendered, in thousandths.
    progress: AtomicU32,
    stop: AtomicBool,
    /// Set when the export has ended: the file written, with what the
    /// document asks for that the picture does not have, or why the file
    /// was not written.
    done: Mutex<Option<Result<Vec<String>, String>>>,
    /// Set for an export made for an external editor.
    for_editor: Option<ForEditor>,
    /// Where a small image of the picture is written, for a picture on a
    /// server: the preview its document's list shows.
    pub preview: Option<PathBuf>,
    /// Whether the export is of the final picture. An export of another
    /// row is a file only: it is not the picture's export on its server.
    of_final: bool,
    /// The picture the export was started for. When another picture is
    /// open by the time it ends, the file is kept but nothing is recorded
    /// in the open picture's document.
    picture: super::tools::PictureId,
    /// When the export started, for the time the top bar shows.
    started: std::time::Instant,
}

impl ExportRun {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Whether the export has ended.
    pub(super) fn ended(&self) -> bool {
        self.done.lock().map_or(true, |done| done.is_some())
    }

    /// The share of the picture rendered, from 0 to 1.
    pub(super) fn share(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }

    /// How long the export has run.
    pub(super) fn elapsed(&self) -> std::time::Duration {
        self.started.elapsed()
    }
}

impl Studio {
    /// Shows a line about the export under the Export button.
    pub(super) fn tell_export(&mut self, line: &str) {
        self.export_line = line.to_string();
    }

    /// Asks where to save the picture at `place`, then exports it there:
    /// the final picture, or what a row's pane shows, such as one input
    /// after a step or the layers up to a layer.
    pub(super) fn pick_export_of(&mut self, place: Place, cx: &mut Context<Self>) {
        if let Err(reason) = self.export_ready() {
            self.tell_export(&reason);
            return;
        }
        // The folder a person last exported to, not the picture's own in
        // Studio's data folder.
        let directory = super::export_folder::folder(super::export_folder::Export::Picture);
        let format = self.export_format();
        let name = if place == Place::Final {
            format!("{}.{format}", self.document.name)
        } else {
            // The row's name, with what a file name cannot hold taken out.
            let row: String = place
                .name(&self.document)
                .chars()
                .map(|letter| match letter {
                    '/' | ':' | '\\' => '-',
                    '·' => '-',
                    letter => letter,
                })
                .collect();
            format!("{} - {row}.{format}", self.document.name)
        };
        let picked = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let path = with_format(path, format);
            super::export_folder::remember(&path);
            let _ = this.update(cx, |this, cx| {
                if let Err(reason) = this.start_export_of(path, None, place) {
                    this.tell_export(&reason);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The format the export writes, by extension: the one chosen, or AVIF
    /// for an HDR picture and TIFF for another.
    pub(super) fn export_format(&self) -> &'static str {
        self.export_format
            .unwrap_or(if self.document.headroom.is_some() {
                "avif"
            } else {
                "tif"
            })
    }

    /// Why a picture cannot be exported now, if it cannot. An export
    /// renders the document from its store and waits for nothing the
    /// canvas shows, so only another export or a picture with no store
    /// stops it. A tool that has not run does not: the export ends with
    /// the list of what its picture is without.
    fn export_ready(&self) -> Result<(), String> {
        if self.export.is_some() {
            return Err("An export is under way.".to_string());
        }
        if self.store_path().is_none() {
            return Err("Only a picture opened from a store can be exported.".to_string());
        }
        Ok(())
    }

    /// Exports the picture at `place` to `path`. What the document does
    /// not stretch at that place is written as its samples are, since the
    /// view stretch is for looking only: an input before its Stretch step
    /// is linear. With `for_editor`, the file is the whole frame, in the
    /// format chosen in Settings, and a layer that shows it is added once
    /// it is written.
    /// Returns why the export did not start, if it did not.
    pub(super) fn start_export_of(
        &mut self,
        path: PathBuf,
        for_editor: Option<ForEditor>,
        place: Place,
    ) -> Result<(), String> {
        self.export_ready()?;
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return Err("Only a picture opened from a store can be exported.".to_string());
        };
        // The picture is rendered on the export's thread, from the
        // document as it is now.
        let document = self.document.clone();
        let files = self.layer_files_folder();
        // A file for an editor is the whole frame: the layer that shows it
        // lines up with the picture pixel for pixel, and a crop changed
        // later still fits.
        let region = if for_editor.is_some() {
            RenderRegion::Frame
        } else {
            RenderRegion::Crop
        };
        let tiff_float = for_editor.map_or(self.tiff_float, |editor| editor.tiff_float);
        let jpeg_sdr_only = self.jpeg_sdr_only;
        // A file for an editor has every pixel of the picture.
        let long_side = match for_editor {
            Some(_) => None,
            None => self.export_side,
        };
        let proof = self.document.proof();
        // A file for an editor is not saved to the server's project, so it
        // needs no preview.
        let of_final = place == Place::Final;
        let preview = (self.server_save.linked() && for_editor.is_none() && of_final).then(|| {
            std::env::temp_dir()
                .join("psf-studio-previews")
                .join(format!("{}.png", uuid::Uuid::new_v4().simple()))
        });
        let run = Arc::new(ExportRun {
            path: path.clone(),
            progress: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            done: Mutex::new(None),
            for_editor,
            preview,
            of_final,
            picture: self.picture_id(),
            started: std::time::Instant::now(),
        });
        self.export = Some(run.clone());
        self.tell_export(&format!("Exporting {}…", file_name(&path)));
        std::thread::spawn(move || {
            let files: Box<dyn LayerFiles> = match files {
                Some(folder) => Box::new(FilesFolder(folder)),
                None => Box::new(NoFiles),
            };
            let (stopping, following) = (run.clone(), run.clone());
            let options = RenderDocument {
                region,
                stop: Some(psf_studio_core::tools::host::CancelSignal::new(move || {
                    stopping.stop.load(Ordering::Relaxed)
                })),
                progress: Some(Progress::new(move |share| {
                    following
                        .progress
                        .store((share * 1000.0) as u32, Ordering::Relaxed)
                })),
            };
            let result = render_document(
                &document,
                &store,
                files.as_ref(),
                &ResultsBeside(store.clone()),
                &place,
                &options,
            )
            .and_then(|rendered| {
                let not_drawn = rendered.not_drawn.clone();
                write(
                    &rendered,
                    &WriteFile {
                        tiff_float,
                        jpeg_sdr_only,
                        space: proof.space,
                        intent: proof.intent,
                        long_side,
                    },
                    &run,
                )
                .map(|()| not_drawn)
            });
            *run.done.lock().expect("export result") = Some(result);
        });
        Ok(())
    }

    /// Shows how far the export has got, and its result when it ends.
    pub(super) fn follow_export(&mut self) {
        let Some(run) = self.export.clone() else {
            return;
        };
        let done = run.done.lock().expect("export result").take();
        let name = file_name(&run.path);
        let Some(done) = done else {
            let share = run.progress.load(Ordering::Relaxed) as f32 / 10.0;
            self.tell_export(&format!("Exporting {name}: {share:.0}%"));
            return;
        };
        self.export = None;
        let current = run.picture == self.picture_id();
        match done {
            // Another picture opened while the file was written: the file
            // stays, and the picture now open records nothing of it.
            Ok(_) if !current => {
                remove_preview(&run);
                self.tell_export(&format!(
                    "Exported {name} from the picture open before this one."
                ));
            }
            Ok(not_drawn) => match run.for_editor {
                Some(editor) => match self.exported_for_editor(&run.path, editor.launch) {
                    Ok(()) => self.tell_export(&format!(
                        "{name} is written{}. Adding its layer…",
                        without(&not_drawn)
                    )),
                    Err(reason) => self.tell_export(&format!(
                        "{name} was written, but its layer was not added: {reason}"
                    )),
                },
                None => {
                    self.tell_export(&format!("Exported {name}{}.", without(&not_drawn)));
                    // Only the final picture's export is the picture's on
                    // its server.
                    if run.of_final {
                        self.export_finished(&run.path, run.preview.clone());
                    }
                }
            },
            Err(reason) => {
                remove_preview(&run);
                self.tell_export(&format!("{name} was not exported: {reason}"));
            }
        }
    }
}

/// Removes the preview an export wrote for its picture's server, when the
/// export will not be sent there.
fn remove_preview(run: &ExportRun) {
    if let Some(preview) = &run.preview {
        let _ = std::fs::remove_file(preview);
    }
}

/// What a written file is without, for the line that says it was written:
/// empty when the picture is the document's in full.
fn without(not_drawn: &[String]) -> String {
    if not_drawn.is_empty() {
        String::new()
    } else {
        format!(", without {}", not_drawn.join(", "))
    }
}

/// Writes a rendered picture to the export's file, in the format its
/// extension names, as `how` says, and its preview when the export has one.
/// The shared crate writes the file and its color profile
/// (`psf_studio_scene::export::write_file`), as PSF Guard's server does.
fn write(rendered: &Rendered, how: &WriteFile, run: &ExportRun) -> Result<(), String> {
    let (image, peak) = (&rendered.image, rendered.peak);
    if let Some(preview) = &run.preview {
        // A preview that fails costs the list its image, not the export.
        if let Err(reason) = write_preview(preview, image.width, image.height, &image.data, peak) {
            eprintln!("the preview was not written: {reason}");
        }
    }
    write_file(rendered, &run.path, how)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

impl Studio {
    /// Renders the patches the canvas sampled on the CPU, compares them with
    /// the canvas's samples, and writes how far apart they are to `report`,
    /// on a thread of its own.
    pub(super) fn write_parity_report(&self, report: PathBuf, gpu: Arc<super::PictureSamples>) {
        let Some(store) = self.store_path().map(Path::to_path_buf) else {
            return;
        };
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        let rect = gpu
            .request
            .crop
            .unwrap_or([0.0, 0.0, width as f32, height as f32]);
        let [left, top, right, bottom] = rect.map(|value| value.max(0.0) as u32);
        let region = within(
            [
                left,
                top,
                right.saturating_sub(left),
                bottom.saturating_sub(top),
            ],
            (width, height),
        );
        let planes = self.derived.clone();
        std::thread::spawn(move || {
            let combined = gpu.request.scene.combined(&gpu.nudges);
            let text = parity(
                &combined,
                &store,
                &planes,
                region,
                &gpu.request.patches,
                gpu.request.size,
                &gpu.values,
            )
            .unwrap_or_else(|error| format!("{{\"error\": {error:?}}}"));
            if let Err(error) = std::fs::write(&report, text) {
                eprintln!("could not write {}: {error}", report.display());
            }
        });
    }
}
