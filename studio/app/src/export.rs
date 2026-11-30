//! Exporting the final picture: Seiza's CPU render of the picture the canvas
//! shows, at full resolution. A TIFF keeps the working space, Rec. 2020 on
//! the sRGB curve, and embeds its profile, at 16 bits or as 32-bit floats; a
//! PNG is mapped to Display P3 and embeds that profile; an AVIF is HDR in
//! Rec. 2020 with PQ; FITS and XISF hold the working space's values as
//! 32-bit floats.

use super::panes::scene;
use super::Studio;
// What an export is made with apart from the render is in
// `psf-studio-scene`. It keeps its path here.
use crate::canvas::WORKING_SPACE;
use crate::store_tiles::StoreSource;
use crate::studio_model::Place;
use gpui::Context;
pub(super) use psf_studio_scene::export::*;
use seiza_compose::picture::Picture;
use seiza_compose::render::{render_image, RenderOptions};
use seiza_compose::space::WorkingSpace;
use seiza_compose::ReferenceRegion;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// An export made for an external editor: a 16-bit TIFF of the whole
/// frame, which a new layer on top of every layer then shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ForEditor {
    /// Whether the file opens in its default app once its layer is added.
    /// A test that writes the file itself asks for no app.
    pub launch: bool,
}

/// An export under way.
pub(super) struct ExportRun {
    pub path: PathBuf,
    /// The share of the picture rendered, in thousandths.
    progress: AtomicU32,
    stop: AtomicBool,
    /// Set when the export has ended: the file written, or why it was not.
    done: Mutex<Option<Result<(), String>>>,
    /// Set for an export made for an external editor.
    for_editor: Option<ForEditor>,
    /// Where a small image of the picture is written, for a picture on a
    /// server: the preview its document's list shows.
    pub preview: Option<PathBuf>,
    /// Whether the export is of the final picture. An export of another
    /// row is a file only: it is not the picture's export on its server.
    of_final: bool,
    /// Whether what is exported is gray: one input, or a mask. A FITS,
    /// XISF or TIFF file of it has one channel.
    gray: bool,
    /// The picture the export was started for. When another picture is
    /// open by the time it ends, the file is kept but nothing is recorded
    /// in the open picture's document.
    picture: super::tools::PictureId,
}

impl ExportRun {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Whether the export has ended.
    pub(super) fn ended(&self) -> bool {
        self.done.lock().map_or(true, |done| done.is_some())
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
        let store = self.store_path().map(Path::to_path_buf);
        let directory = store
            .as_deref()
            .and_then(Path::parent)
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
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

    /// Why the final picture cannot be exported now, if it cannot.
    fn export_ready(&self) -> Result<(), String> {
        if self.export.is_some() {
            return Err("An export is under way.".to_string());
        }
        if self.store_path().is_none() {
            return Err("Only a picture opened from a store can be exported.".to_string());
        }
        // An output stretch resolved from the picture needs the samples of
        // the picture as it is now, as the canvas shows it.
        if self.picture_wanted.is_some()
            && self.picture_samples.as_ref().map(|(id, _)| *id) != self.picture_wanted
        {
            return Err(
                "The picture is still being sampled for its output stretch. Export when the canvas shows it."
                    .to_string(),
            );
        }
        // A plane worked out from the whole image, such as reduced or
        // stretched stars, stands in as it was for the last setting until
        // the one for this setting is done. An export would write that.
        let waiting = self.canvas.read(|shared| {
            shared
                .canvas
                .scenes
                .iter()
                .flat_map(|scene| scene.missing_planes())
                .any(|key| {
                    self.derived.iter().all(|plane| plane.key != key) && !self.derive_failed(&key)
                })
        });
        if waiting || !self.derive_tasks.is_empty() {
            return Err(
                "Part of the picture is still being worked out for the last change. Export when the canvas shows it."
                    .to_string(),
            );
        }
        Ok(())
    }

    /// Exports the picture at `place` to `path`. What the document does
    /// not stretch at that place is written as its samples are, since the
    /// view stretch is for looking only: an input before its Stretch step
    /// is linear. With `for_editor`, the file is a 16-bit TIFF of the
    /// whole frame, and a layer that shows it is added once it is written.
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
        // The scene is built on the export's thread, from the document as
        // it is now.
        let document = self.document.clone();
        let planes = self.derived.clone();
        let band_info = self.band_info.clone();
        let picture_samples = self.picture_samples.clone();
        let scene_version = self.scene_version;
        let (width, height) = self.canvas.read(|shared| shared.canvas.document_size);
        // A file for an editor is the whole frame: the layer that shows it
        // lines up with the picture pixel for pixel, and a crop changed
        // later still fits.
        let rect = match self.crop_rect().filter(|_| for_editor.is_none()) {
            Some([left, top, right, bottom]) => [
                left.max(0.0) as u32,
                top.max(0.0) as u32,
                (right - left).max(1.0) as u32,
                (bottom - top).max(1.0) as u32,
            ],
            None => [0, 0, width, height],
        };
        // A rotated crop is turned out of the upright part of the document
        // that holds it, which is what Seiza renders.
        let turned = self
            .turned_crop()
            .filter(|_| for_editor.is_none())
            .map(|frame| {
                let region = frame.rendered_region((width, height));
                (frame, region)
            });
        let rect = turned.map_or(rect, |(_, region)| region);
        let turned = turned.map(|(frame, region)| (frame, [region[0], region[1]]));
        let region = within(rect, (width, height));
        // An editor reads 16 bits.
        let tiff_float = self.tiff_float && for_editor.is_none();
        let resolved = self.scene_worker.resolved();
        // The export's own scene is built first, from the document as it
        // is now. The canvas may show another row, whose scene waits for
        // other planes than this one, so what this scene waits for is
        // checked here.
        let (mut final_scene, states) = scene(
            &document,
            &band_info,
            &place.view(),
            scene_version,
            picture_samples
                .as_ref()
                .map(|(id, samples)| (*id, samples.as_slice())),
            &mut crate::output_stretch::ResolvedChains::from_resolved(&resolved),
            // The view stretch is for looking only: an export leaves a
            // channel nothing stretches linear.
            &[],
        );
        final_scene.stretches = self.analysis(&states);
        let waiting = not_worked_out(final_scene.missing_planes(), &planes, |key| {
            self.derive_failed(key)
        });
        if !waiting.is_empty() {
            return Err(
                "Part of the picture to export has not been worked out, because the canvas does not show that picture. Select the row to export, wait until the canvas shows it, then export."
                    .to_string(),
            );
        }
        // A file for an editor is not saved to the server's project, so it
        // needs no preview.
        let of_final = place == Place::Final;
        let gray = matches!(
            place,
            Place::Input { .. } | Place::Mask(_) | Place::LayerMask(_)
        ) || crate::studio_model::plan(&self.document, &place.view()).gray;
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
            gray,
            picture: self.picture_id(),
        });
        self.export = Some(run.clone());
        self.tell_export(&format!("Exporting {}…", file_name(&path)));
        std::thread::spawn(move || {
            let picture = final_scene.picture(&[]);
            let result = export(&picture, &store, &planes, region, turned, tiff_float, &run);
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
            Ok(()) => match run.for_editor {
                Some(editor) => match self.exported_for_editor(&run.path, editor.launch) {
                    Ok(()) => self.tell_export(&format!("{name} is written. Adding its layer…")),
                    Err(reason) => self.tell_export(&format!(
                        "{name} was written, but its layer was not added: {reason}"
                    )),
                },
                None => {
                    self.tell_export(&format!("Exported {name}."));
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

/// The export itself: the store read again in 32-bit floats, the picture
/// rendered by Seiza on the CPU, and the file written. With `turned`, a
/// rotated crop's frame and the corner of `region` in the document, the
/// frame is turned out of the rendered region before the file is written.
fn export(
    picture: &Picture,
    store: &Path,
    planes: &[Arc<crate::derived::DerivedPlane>],
    region: ReferenceRegion,
    turned: Option<(crate::studio_model::CropFrame, [u32; 2])>,
    tiff_float: bool,
    run: &ExportRun,
) -> Result<(), String> {
    let (store, _) = crate::store_tiles::open_store(store)?;
    let source = StoreSource::new(store).with_planes(planes.to_vec());
    let image = render_image(
        picture,
        &source,
        region,
        &RenderOptions {
            stop: Some(&|| run.stop.load(Ordering::Relaxed)),
            progress: Some(&|share| {
                run.progress
                    .store((share * 1000.0) as u32, Ordering::Relaxed)
            }),
            ..RenderOptions::default()
        },
    )
    .map_err(|error| match error {
        seiza_compose::Error::Cancelled => "it was stopped".to_string(),
        error => error.to_string(),
    })?;
    let image = match turned {
        Some((frame, origin)) => frame
            .turned_out(&image, origin)
            .map_err(|error| format!("the crop could not be rotated: {error}"))?,
        None => image,
    };
    // Values above the picture's peak, SDR white unless HDR Tone lifts it,
    // are clipped there, as the canvas shows them.
    let mut image = image;
    let peak = picture.peak();
    for value in &mut image.data {
        *value = value.min(peak);
    }
    // Uncovered pixels as black.
    for value in &mut image.data {
        if !value.is_finite() {
            *value = 0.0;
        }
    }
    let (width, height) = (image.width, image.height);
    if let Some(preview) = &run.preview {
        // A preview that fails costs the list its image, not the export.
        if let Err(reason) = write_preview(preview, width, height, &image.data, peak) {
            eprintln!("the preview was not written: {reason}");
        }
    }
    // The file is written beside its place and renamed over it, so a
    // failed or stopped export never leaves half a file at the chosen path.
    let written = temporary_beside(&run.path);
    // A gray picture is written with one channel where the format has
    // one: its red, which its green and blue repeat.
    let mono: Option<Vec<f32>> = (run.gray && image.channels == 3).then(|| {
        image
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect()
    });
    let one_channel = matches!(
        extension(&run.path).as_deref(),
        Some("tif" | "tiff" | "fits" | "fit" | "xisf")
    );
    if let (Some(mono), true) = (&mono, one_channel) {
        let data = seiza_fits::F32ImageData::Mono(mono);
        let saved = if tiff_float && matches!(extension(&run.path).as_deref(), Some("tif" | "tiff"))
        {
            seiza_image_io::save_float_tiff(&written, width, height, data, None)
                .map_err(|error| error.to_string())
        } else {
            seiza_image_io::save_f32_with_profile(
                &written,
                width,
                height,
                data,
                &seiza_image_io::SaveOptions {
                    fits_top_down: true,
                    ..Default::default()
                },
                None,
            )
            .map_err(|error| error.to_string())
        };
        return finish_written(saved, &written, &run.path);
    }
    let saved = match extension(&run.path).as_deref() {
        Some("avif") => save_hdr(&written, width, height, &image.data),
        Some("tif" | "tiff") => {
            let profile = psf_studio_color::space_profile(WORKING_SPACE)?;
            if tiff_float {
                // Every value as it is, HDR's above 1 included.
                seiza_image_io::save_float_tiff(
                    &written,
                    width,
                    height,
                    seiza_fits::F32ImageData::RgbInterleaved(&image.data),
                    Some(&profile),
                )
                .map_err(|error| error.to_string())
            } else {
                save(&written, width, height, &image.data, Some(&profile))
            }
        }
        Some("png") => {
            let shown = for_display(&image.data, WorkingSpace::DisplayP3);
            let profile = psf_studio_color::space_profile(WorkingSpace::DisplayP3)?;
            save(&written, width, height, &shown, Some(&profile))
        }
        _ => save(&written, width, height, &image.data, None),
    };
    finish_written(saved, &written, &run.path)
}

/// Writes interleaved RGB in the working space, where 1 is SDR white, as
/// an HDR AVIF. The working space has Rec. 2020's primaries, so decoding
/// its extended sRGB curve gives the linear Rec. 2020 light the writer
/// takes.
fn save_hdr(path: &Path, width: usize, height: usize, rgb: &[f32]) -> Result<(), String> {
    let linear: Vec<f32> = rgb
        .iter()
        .map(|value| seiza_compose::tone::extended_srgb_decode(value.max(0.0)))
        .collect();
    seiza_image_io::save_hdr_avif(
        path,
        width,
        height,
        &linear,
        &seiza_image_io::HdrAvifOptions::default(),
    )
    .map_err(|error| error.to_string())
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
