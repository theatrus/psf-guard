//! Exporting the final picture: Seiza's CPU render of the picture the canvas
//! shows, at full resolution. A TIFF keeps the working space, Rec. 2020 on
//! the sRGB curve, and embeds its profile, at 16 bits or as 32-bit floats; a
//! PNG is mapped to Display P3 and embeds that profile; an AVIF is HDR in
//! Rec. 2020 with PQ; FITS and XISF hold the working space's values as
//! 32-bit floats.

use super::panes::scene;
use super::Studio;
use crate::canvas::WORKING_SPACE;
use crate::store_tiles::StoreSource;
use crate::studio_model::Place;
use gpui::Context;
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

/// The planes of `missing`, which an export's scene waits for, that are
/// neither among the planes worked out, `done`, nor `failed`. A plane that
/// failed is not worked out again, so an export does not wait for it. An
/// export that started with any of these left would write the picture
/// without them, or with the plane of an earlier setting.
fn not_worked_out(
    missing: Vec<crate::derived::DerivedKey>,
    done: &[Arc<crate::derived::DerivedPlane>],
    failed: impl Fn(&crate::derived::DerivedKey) -> bool,
) -> Vec<crate::derived::DerivedKey> {
    missing
        .into_iter()
        .filter(|key| done.iter().all(|plane| plane.key != *key) && !failed(key))
        .collect()
}

/// Removes the preview an export wrote for its picture's server, when the
/// export will not be sent there.
fn remove_preview(run: &ExportRun) {
    if let Some(preview) = &run.preview {
        let _ = std::fs::remove_file(preview);
    }
}

/// The formats an export writes, by extension, with their names.
pub(super) const EXPORT_FORMATS: [(&str, &str); 5] = [
    ("tif", "TIFF"),
    ("png", "PNG"),
    ("avif", "AVIF, HDR"),
    ("fits", "FITS"),
    ("xisf", "XISF"),
];

/// `path` written in `format`: a name the save panel returned with no
/// format's extension takes `format`'s, and one the panel gave a second
/// extension, such as `Iris.avif.tif`, keeps the one chosen.
pub(super) fn with_format(mut path: PathBuf, format: &str) -> PathBuf {
    let known = |extension: &str| {
        EXPORT_FORMATS
            .iter()
            .any(|(known, _)| known.eq_ignore_ascii_case(extension))
            || extension.eq_ignore_ascii_case("tiff")
    };
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned());
    let inner = path
        .file_stem()
        .map(Path::new)
        .and_then(Path::extension)
        .map(|inner| inner.to_string_lossy().into_owned());
    match (extension, inner) {
        (Some(outer), Some(inner))
            if known(&outer)
                && inner.eq_ignore_ascii_case(format)
                && !outer.eq_ignore_ascii_case(format) =>
        {
            path.set_extension("");
            path
        }
        (Some(extension), _) if known(&extension) => path,
        _ => {
            let mut name = path
                .file_name()
                .map(|name| name.to_os_string())
                .unwrap_or_default();
            name.push(format!(".{format}"));
            path.set_file_name(name);
            path
        }
    }
}

/// `rect`, as x, y, width and height, kept within a document of `size`.
fn within(rect: [u32; 4], size: (u32, u32)) -> ReferenceRegion {
    let x = rect[0].min(size.0.saturating_sub(1));
    let y = rect[1].min(size.1.saturating_sub(1));
    ReferenceRegion {
        x: x as usize,
        y: y as usize,
        width: rect[2].clamp(1, size.0 - x) as usize,
        height: rect[3].clamp(1, size.1 - y) as usize,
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

/// Moves a file written beside its place into place, or removes it when
/// writing or moving failed.
fn finish_written(saved: Result<(), String>, written: &Path, path: &Path) -> Result<(), String> {
    let moved = saved.and_then(|()| {
        std::fs::rename(written, path).map_err(|error| {
            format!(
                "the file was written but not moved to {}: {error}",
                path.display()
            )
        })
    });
    if moved.is_err() {
        let _ = std::fs::remove_file(written);
    }
    moved
}

/// A hidden file beside `path` to write an export to before it is renamed
/// into place: `.<name>.<random>.<extension>`, with the extension kept so
/// the writer picks the same format.
fn temporary_beside(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let random = uuid::Uuid::new_v4().simple().to_string();
    let mut name = format!(".{stem}.{}", &random[..8]);
    if let Some(extension) = path.extension() {
        name.push('.');
        name.push_str(&extension.to_string_lossy());
    }
    path.with_file_name(name)
}

/// Interleaved RGB in the working space, mapped into `display`'s primaries
/// as the canvas maps it: a color the display cannot show keeps its
/// luminance and hue.
pub(super) fn for_display(rgb: &[f32], display: WorkingSpace) -> Vec<f32> {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .flat_map(|pixel| WORKING_SPACE.map_to_display(*pixel, display))
        .collect()
}

/// The long side of a preview, in pixels.
pub(super) const PREVIEW_SIDE: usize = 1024;

/// Writes a small sRGB PNG of interleaved RGB in the working space: each
/// preview pixel the mean of the pixels under it. An HDR picture's values
/// above SDR white, up to `peak`, roll off into the top of the range, so
/// the rest looks as it does on an SDR display.
pub(super) fn write_preview(
    path: &Path,
    width: usize,
    height: usize,
    rgb: &[f32],
    peak: f32,
) -> Result<(), String> {
    let (small_width, small_height) = preview_size(width, height);
    let mut sums = vec![0.0_f64; small_width * small_height * 3];
    let mut counts = vec![0_u32; small_width * small_height];
    for y in 0..height {
        let row = y * small_height / height;
        for x in 0..width {
            let at = row * small_width + x * small_width / width;
            counts[at] += 1;
            for channel in 0..3 {
                sums[at * 3 + channel] += f64::from(rgb[(y * width + x) * 3 + channel]);
            }
        }
    }
    let means: Vec<f32> = sums
        .iter()
        .enumerate()
        .map(|(at, sum)| roll_off((sum / f64::from(counts[at / 3].max(1))) as f32, peak))
        .collect();
    let bytes: Vec<u8> = for_display(&means, WorkingSpace::Srgb)
        .iter()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    let file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(
        std::io::BufWriter::new(file),
        small_width as u32,
        small_height as u32,
    );
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&bytes))
        .map_err(|error| error.to_string())
}

/// Where a preview's highlights start to roll off.
const PREVIEW_KNEE: f32 = 0.8;

/// A value as a preview shows it: unchanged up to the knee; above it, a
/// curve that flattens as it rises and reaches 1 at `peak`.
fn roll_off(value: f32, peak: f32) -> f32 {
    if value <= PREVIEW_KNEE || peak <= 1.0 {
        return value.min(1.0);
    }
    let room = 1.0 - PREVIEW_KNEE;
    // Exponential approach to 1; scaled so the peak lands at 1 - 1/e^k,
    // then stretched to reach 1 exactly.
    let span = (peak - PREVIEW_KNEE).max(f32::EPSILON);
    let k = span / room;
    let reach = 1.0 - (-k).exp();
    let over = value.min(peak) - PREVIEW_KNEE;
    PREVIEW_KNEE + room * (1.0 - (-over / room).exp()) / reach
}

/// A preview's size: the picture's shape, at most `PREVIEW_SIDE` on its long
/// side, and never larger than the picture.
fn preview_size(width: usize, height: usize) -> (usize, usize) {
    let long = width.max(height).max(1);
    if long <= PREVIEW_SIDE {
        return (width.max(1), height.max(1));
    }
    (
        (width * PREVIEW_SIDE / long).max(1),
        (height * PREVIEW_SIDE / long).max(1),
    )
}

/// A path's extension, in lower case.
fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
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

/// Writes interleaved RGB to `path` in the format its extension names,
/// through Seiza: TIFF or PNG at 16 bits per channel, kept within 0 to 1,
/// with `profile` embedded when there is one, or FITS or XISF as 32-bit
/// floats as they are, FITS rows top-down. A pixel no input covers is
/// written as black.
fn save(
    path: &Path,
    width: usize,
    height: usize,
    rgb: &[f32],
    profile: Option<&[u8]>,
) -> Result<(), String> {
    let rgb: Vec<f32> = rgb
        .iter()
        .map(|value| if value.is_finite() { *value } else { 0.0 })
        .collect();
    seiza_image_io::save_f32_with_profile(
        path,
        width,
        height,
        seiza_fits::F32ImageData::RgbInterleaved(&rgb),
        &seiza_image_io::SaveOptions {
            fits_top_down: true,
            ..Default::default()
        },
        profile,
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

/// How far Seiza's CPU render of the combined picture is from the canvas's
/// samples of the same patches, as JSON. The CPU renders all of `region`,
/// as the canvas draws the patches from the tiles around them.
fn parity(
    combined: &Picture,
    store: &Path,
    planes: &[Arc<crate::derived::DerivedPlane>],
    region: ReferenceRegion,
    patches: &[[u32; 2]],
    size: u32,
    gpu: &[f32],
) -> Result<String, String> {
    let (store, _) = crate::store_tiles::open_store(store)?;
    let source = StoreSource::new(store).with_planes(planes.to_vec());
    let image = render_image(combined, &source, region, &RenderOptions::default())
        .map_err(|error| error.to_string())?;
    let size = size as usize;
    let mut differences = Vec::with_capacity(gpu.len());
    for (index, origin) in patches.iter().enumerate() {
        let start = index * size * size * 3;
        let canvas = gpu
            .get(start..start + size * size * 3)
            .ok_or("the canvas gave fewer samples than the patches")?;
        for row in 0..size {
            let y = origin[1] as usize + row - region.y;
            let x = origin[0] as usize - region.x;
            let from = (y * region.width + x) * 3;
            let cpu = image
                .data
                .get(from..from + size * 3)
                .ok_or("a patch lies outside the picture")?;
            let line = &canvas[row * size * 3..(row + 1) * size * 3];
            differences.extend(cpu.iter().zip(line).map(|(a, b)| (a - b).abs()));
        }
    }
    differences.sort_by(f32::total_cmp);
    let at = |share: f64| differences[((differences.len() - 1) as f64 * share) as usize];
    let mean = differences
        .iter()
        .map(|value| f64::from(*value))
        .sum::<f64>()
        / differences.len().max(1) as f64;
    Ok(format!(
        "{{\"samples\": {}, \"mean\": {mean:e}, \"median\": {:e}, \"p99\": {:e}, \"p999\": {:e}, \"max\": {:e}}}\n",
        differences.len(),
        at(0.5),
        at(0.99),
        at(0.999),
        at(1.0)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_waits_for_the_planes_its_own_scene_reads() {
        use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
        let key = |channel| DerivedKey {
            kind: DerivedKind::File {
                layer: uuid::Uuid::nil(),
                channel,
            },
            bands: Vec::new(),
            states: Vec::new(),
            range: (0.0, 1.0),
        };
        let done = vec![Arc::new(DerivedPlane::of_samples(
            key(0),
            1,
            1,
            vec![0.0],
            1,
        ))];
        // The canvas shows another row, so nothing works out the plane
        // this export's scene reads: the export does not start.
        assert_eq!(
            not_worked_out(vec![key(0), key(1)], &done, |_| false),
            [key(1)]
        );
        // A plane that failed is not worked out again: no export waits
        // for it.
        assert!(not_worked_out(vec![key(0), key(1)], &done, |failed| *failed == key(1)).is_empty());
        assert!(not_worked_out(Vec::new(), &[], |_| false).is_empty());
    }

    #[test]
    fn an_export_is_written_beside_its_place_with_its_extension() {
        let path = Path::new("/pictures/M31 final.TIF");
        let written = temporary_beside(path);
        assert_eq!(written.parent(), path.parent());
        let name = written.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(".M31 final."), "{name}");
        assert_eq!(extension(&written).as_deref(), Some("tif"));
        assert_ne!(temporary_beside(path), written);
        assert_eq!(
            written
                .with_extension("")
                .extension()
                .map(|random| random.len()),
            Some(8)
        );
    }

    #[test]
    fn a_preview_is_the_picture_scaled_to_its_long_side() {
        assert_eq!(preview_size(6248, 4176), (1024, 684));
        assert_eq!(preview_size(4176, 6248), (684, 1024));
        assert_eq!(preview_size(300, 200), (300, 200));
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("preview.png");
        // Gray at 0.5, and an HDR highlight at the peak of 8.
        let mut rgb = vec![0.5_f32; 2048 * 1024 * 3];
        rgb[..3].copy_from_slice(&[8.0, 8.0, 8.0]);
        write_preview(&path, 2048, 1024, &rgb, 8.0).unwrap();
        let decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut bytes = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut bytes).unwrap();
        assert_eq!((info.width, info.height), (1024, 512));
        // The gray stays as an SDR display shows it; the corner averages
        // one highlight with three grays.
        let gray = bytes[3 * 600];
        assert!((gray as i32 - 128).abs() <= 3, "{gray}");
        assert!(bytes[0] > gray, "{} {gray}", bytes[0]);
        // The roll-off keeps SDR values, reaches 1 at the peak, and rises.
        assert_eq!(roll_off(0.5, 8.0), 0.5);
        assert!((roll_off(8.0, 8.0) - 1.0).abs() < 1e-5);
        assert!(roll_off(1.0, 8.0) > roll_off(0.9, 8.0));
        assert!(roll_off(2.0, 8.0) < 1.0);
        assert_eq!(roll_off(1.5, 1.0), 1.0);
    }

    #[test]
    fn an_export_name_keeps_the_chosen_format() {
        let path = |name: &str| PathBuf::from(format!("/pictures/{name}"));
        assert_eq!(with_format(path("Iris.avif"), "avif"), path("Iris.avif"));
        // A name typed without an extension takes the chosen format's.
        assert_eq!(with_format(path("Iris"), "avif"), path("Iris.avif"));
        assert_eq!(with_format(path("Iris v2"), "tif"), path("Iris v2.tif"));
        // A second extension the save panel added goes.
        assert_eq!(
            with_format(path("Iris.avif.tif"), "avif"),
            path("Iris.avif")
        );
        // An extension a person typed wins over the chosen format.
        assert_eq!(with_format(path("Iris.png"), "avif"), path("Iris.png"));
        assert_eq!(with_format(path("Iris.tiff"), "tif"), path("Iris.tiff"));
    }

    #[test]
    fn a_tiff_keeps_sixteen_bits() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("picture.tif");
        // Two values one 16-bit step apart, which 8 bits could not tell apart.
        let step = 1.0 / 65535.0;
        let rgb = [0.5, 0.5, 0.5, 0.5 + step, 0.5 + step, 0.5 + step];
        save(&path, 2, 1, &rgb, None).unwrap();
        let read = seiza_image_io::open(&path).unwrap();
        let samples = &read.samples;
        assert!((samples[0] - 0.5).abs() < step);
        assert!(samples[3] > samples[0]);
    }

    #[test]
    fn layers_that_add_to_white_still_do_in_the_working_space() {
        let primaries = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut sum = [0.0_f32; 3];
        for color in primaries {
            let working = crate::canvas::working_color(color);
            for channel in 0..3 {
                sum[channel] += working[channel];
            }
        }
        assert!(
            sum.iter().all(|channel| (channel - 1.0).abs() < 2e-3),
            "{sum:?}"
        );
        // White in the working space is white on a Display P3 file.
        let white = for_display(&[0.5, 0.5, 0.5], WorkingSpace::DisplayP3);
        assert!(
            white.iter().all(|channel| (channel - 0.5).abs() < 1e-3),
            "{white:?}"
        );
        // Rec. 2020's green, which Display P3 cannot show, keeps its hue.
        let green = for_display(&[0.0, 1.0, 0.0], WorkingSpace::DisplayP3);
        assert!(green.iter().all(|channel| *channel >= 0.0), "{green:?}");
        assert!(green[1] > green[0] && green[1] > green[2], "{green:?}");
    }
}
