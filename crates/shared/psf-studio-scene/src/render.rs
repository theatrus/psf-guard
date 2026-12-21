//! A document rendered from its store, with nothing taken from a canvas.
//!
//! [`render_document`] is the one piece of code that turns a document and
//! its prepared store into pixels: PSF Studio's export calls it, and so
//! will PSF Guard's server. It runs on the calling thread and returns when
//! the picture is rendered. Seiza's CPU compositor renders the picture
//! (`seiza_compose::render::render_image`).
//!
//! # What is measured, and from which samples
//!
//! Everything a picture's steps read of the image is measured from the
//! whole image, on the CPU. Nothing is read from patches.
//!
//! - **Each band's stretch analysis.** Every `n`-th pixel of the band in
//!   reading order, inside the region every input covers, where `n` is the
//!   odd stride that gives about 600,000 samples
//!   ([`StoreTiles::whole_samples`]). Seiza analyses at most 300,000 of
//!   them, taken at an even stride.
//! - **A band's scale**, which is the brightest value its tiles hold. It is
//!   set when the store is opened, from the store's quarter-resolution
//!   level and 64 patches at full resolution ([`open_store`]). The canvas
//!   and a render share it, and it depends on the store alone.
//! - **A layered stretch's maps and the narrowband balance.** The store's
//!   quarter-resolution level, each of whose pixels is the mean of 16
//!   pixels of the whole frame.
//! - **Planes worked out from the image**: luminance, the fine blur, and
//!   reduced and stretched stars. Every pixel at full resolution
//!   ([`crate::derived::work_out`]).
//! - **An Output stretch resolved from the picture.** Every pixel of the
//!   picture beneath the stretch, inside the picture's crop
//!   ([`crop_rect`]; for a rotated crop, the largest upright rectangle
//!   inside it). Seiza analyses at most 300,000 samples of them: every
//!   `n`-th pixel in reading order, where `n` is the pixel count divided by
//!   100,000 and rounded up. A later stretch of the same chain is resolved
//!   from the same pixels after the stretches before it.
//! - **Texture's noise.** Seiza's `luminance_noise` of the same pixels as
//!   one picture, after the steps before the Tone step
//!   ([`crate::canvas::whole_picture_noise`]).
//! - **An Output stretch with layers above it.** Every pixel of what is
//!   beneath it, inside the same rectangle.
//!
//! # The same bytes every time
//!
//! The same store and the same document give the same samples, bit for
//! bit, on one computer and one build, with any number of threads. Seiza
//! renders a picture in tiles, and a tile's pixels do not depend on which
//! thread renders it or when. Every measure above reads its samples in a
//! fixed order. Nothing reads a clock, a random number or the state of a
//! window.

use crate::derived::{DerivedKey, DerivedKind, DerivedPlane};
use crate::output_stretch::{ExactPicture, Resolved, ResolvedChains};
use crate::scene::{
    awaited, balance_source, needs_picture, sampled_scene, scene, stretches_sampled_beneath,
    view_reads_picture, Awaited, Scene, SAMPLING_BENEATH,
};
use crate::store_tiles::{
    open_store, BandState, BandStretch, Bands, MeasuredCrops, StoreSource, StoreTiles,
};
use crate::studio_model::{
    crop_limit, plan, CropFrame, CropRecord, DisplayStretch, Document, LayerFile, LayerSource,
    Place, StageKind, StepKind, Subject, UpTo, View,
};
use crate::tiles::TileSource;
use psf_studio_core::tools::host::CancelSignal;
/// The error of a render that was stopped, and of anything else here that
/// a person stopped: [`RenderDocument::stop`] was cancelled. A caller
/// compares an error with this to tell a stop from a failure.
pub use psf_studio_core::tools::host::STOPPED;
use seiza_compose::picture::Picture;
use seiza_compose::render::{render_image, RenderOptions};
use seiza_compose::{LinearImage, ReferenceRegion};
use seiza_stretch::StretchModel;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use uuid::Uuid;

/// Where a render reads the files that file layers show.
///
/// PSF Studio keeps a picture's files in the folder beside its document
/// ([`FilesFolder`]). PSF Guard's server keeps them by their SHA-256.
pub trait LayerFiles: Sync {
    /// The file with the content `file` records, on this computer. `None`
    /// when there is no such file: the layer is then listed as not drawn.
    fn path(&self, file: &LayerFile) -> Option<PathBuf>;
}

/// A picture's files in one folder, each under its content's SHA-256 with
/// the file's extension, as PSF Studio keeps them beside a document.
pub struct FilesFolder(pub PathBuf);

impl LayerFiles for FilesFolder {
    fn path(&self, file: &LayerFile) -> Option<PathBuf> {
        Some(self.0.join(file.stored_name())).filter(|path| path.is_file())
    }
}

/// No files: every file layer is listed as not drawn.
pub struct NoFiles;

impl LayerFiles for NoFiles {
    fn path(&self, _: &LayerFile) -> Option<PathBuf> {
        None
    }
}

/// Where a render reads what processing tools made of a layer or of the
/// picture.
pub trait LateResults: Sync {
    /// The files of `step`'s result, when its tool has run on what the
    /// step reads now. `None` when it has not: the step is then listed as
    /// not drawn.
    fn result(&self, step: &crate::late_tools::LateStep) -> Option<crate::late_tools::ResultFiles>;
}

/// The results in the folder beside a store, `<store>.late`, where PSF
/// Studio's Run tools writes them.
pub struct ResultsBeside(pub PathBuf);

impl LateResults for ResultsBeside {
    fn result(&self, step: &crate::late_tools::LateStep) -> Option<crate::late_tools::ResultFiles> {
        crate::late_tools::found_result(&self.0, step)
    }
}

/// `document` as JSON with what changes no pixel taken out: its name, the
/// depth planes found on it, its videos, and
/// what its file layers record of the computer they were added on
/// ([`crate::late_tools::without_machine_paths`]). Two documents that give
/// the same value here render the same picture from the same store, files
/// and tool results, so PSF Guard's server keys a rendered picture by it.
pub fn pixel_document(document: &Document) -> serde_json::Value {
    let mut value: serde_json::Value =
        serde_json::from_str(&document.to_json()).unwrap_or(serde_json::Value::Null);
    if let Some(map) = value.as_object_mut() {
        map.remove("name");
        map.remove("depth");
        map.remove("video");
        map.remove("steps_video");
    }
    crate::late_tools::without_machine_paths(&mut value);
    value
}

/// How far a render has got, told to whoever started it.
#[derive(Clone)]
pub struct Progress(Arc<dyn Fn(f32) + Send + Sync>);

impl Progress {
    /// Calls `tell` with the share of the render done, from 0 to 1, from
    /// the threads that render.
    pub fn new(tell: impl Fn(f32) + Send + Sync + 'static) -> Self {
        Self(Arc::new(tell))
    }

    pub(crate) fn set(&self, share: f32) {
        (self.0)(share.clamp(0.0, 1.0));
    }
}

/// Which part of the document a render covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderRegion {
    /// The picture's crop, turned when the crop is rotated: what an export
    /// of the picture holds.
    #[default]
    Crop,
    /// The whole frame, upright, whatever the crop: what a file for an
    /// editor and a tool's image hold, so they line up with the document
    /// pixel for pixel.
    Frame,
}

/// How a document is rendered.
#[derive(Clone, Default)]
pub struct RenderDocument {
    pub region: RenderRegion,
    /// Asked while the render works; it ends with an error once this is
    /// cancelled.
    pub stop: Option<CancelSignal>,
    pub progress: Option<Progress>,
}

/// A document rendered.
pub struct Rendered {
    /// The picture in the working space ([`crate::canvas::WORKING_SPACE`]),
    /// red, green and blue interleaved, on the picture's curve: values
    /// from 0 to `peak`, with no pixel that is not a number.
    pub image: LinearImage,
    /// The brightest value the picture holds: 1, SDR white, unless the
    /// document has headroom or an HDR Tone step lifts it.
    pub peak: f32,
    /// Whether the place is gray, as an input or a mask is: red, green and
    /// blue are then the same, and a file of it needs one channel.
    pub gray: bool,
    /// What the document asks for that the picture does not have, by name:
    /// a tool that has not run, a layer whose file is missing, a stretch
    /// Seiza refused. Empty when the picture is the document's in full. A
    /// caller shows these, so a person never takes a different picture for
    /// the document's.
    pub not_drawn: Vec<String>,
    /// What of `not_drawn` is left out only until it arrives: a tool
    /// whose result is not there, and a layer whose file is not. Nothing
    /// in the document or the store records that these were absent, so
    /// what is made from this picture must not be kept as made from the
    /// document: [`crate::late_tools::run_step`] keeps no result of it.
    pub awaited: Vec<Awaited>,
    /// The part of the whole frame the picture keeps, as x, y, width and
    /// height in the document's pixels: its crop, or for a turned crop
    /// the largest upright rectangle inside it. A render of
    /// [`RenderRegion::Frame`] is cut to the picture with it.
    pub kept: [usize; 4],
}

/// The part of a document a picture keeps, as left, top, right and bottom:
/// the person's rectangle, the store's automatic or trimmed crop, or
/// `None` for all of a frame of `size`. A trimmed crop the store has not
/// measured is all of the frame.
///
/// For a rotated crop it is the largest upright rectangle of the document
/// inside the turned frame, about the same centre. The picture's stretches
/// and its histogram are worked out from this rectangle, which holds only
/// pixels the picture keeps. The canvas and an export use the turned frame
/// itself, from [`turned_crop`].
pub fn crop_rect(crop: CropRecord, crops: MeasuredCrops, size: (u32, u32)) -> Option<[f32; 4]> {
    let automatic = crops.automatic;
    if let Some(frame) = turned_crop(crop, automatic, size) {
        let within = CropFrame::largest(frame.rect(), frame.angle, None).rect();
        return Some(within.map(|value| value as f32));
    }
    let rect = |x: u32, y: u32, width: u32, height: u32| {
        [
            x as f32,
            y as f32,
            x.saturating_add(width) as f32,
            y.saturating_add(height) as f32,
        ]
    };
    let automatic = automatic.map(|[x, y, width, height]| rect(x, y, width, height));
    match crop {
        CropRecord::Whole => None,
        CropRecord::Automatic => automatic,
        CropRecord::Trimmed => crops
            .trimmed
            .map(|[x, y, width, height]| rect(x, y, width, height)),
        // A drawn rectangle stays inside what every input covers, even
        // after the store is prepared again.
        CropRecord::Region {
            x,
            y,
            width,
            height,
            ..
        } => {
            let drawn = rect(x.max(0) as u32, y.max(0) as u32, width, height);
            let inside = automatic.unwrap_or([0.0, 0.0, f32::MAX, f32::MAX]);
            let kept = [
                drawn[0].max(inside[0]),
                drawn[1].max(inside[1]),
                drawn[2].min(inside[2]),
                drawn[3].min(inside[3]),
            ];
            (kept[0] < kept[2] && kept[1] < kept[3])
                .then_some(kept)
                .or(automatic)
        }
    }
}

/// The frame of a document's crop, when it is turned: where the picture
/// ends on the canvas and in an export. `None` for an upright crop, which
/// [`crop_rect`] gives.
pub fn turned_crop(
    crop: CropRecord,
    automatic: Option<[u32; 4]>,
    size: (u32, u32),
) -> Option<CropFrame> {
    (crop.angle() != 0.0)
        .then(|| CropFrame::of_record(crop, crop_limit(automatic, size)))
        .filter(|frame| frame.angle != 0.0)
}

/// A rectangle as left, top, right and bottom, as whole pixels inside a
/// document of `size`.
fn region_of(rect: Option<[f32; 4]>, size: (u32, u32)) -> ReferenceRegion {
    let rect = match rect {
        Some([left, top, right, bottom]) => [
            left.max(0.0) as u32,
            top.max(0.0) as u32,
            (right - left).max(1.0) as u32,
            (bottom - top).max(1.0) as u32,
        ],
        None => [0, 0, size.0, size.1],
    };
    crate::export::within(rect, size)
}

/// The part of a document its stretches and Texture are measured over: the
/// picture's crop as [`crop_rect`] gives it, or the whole frame.
pub fn measured_region(
    crop: CropRecord,
    crops: MeasuredCrops,
    size: (u32, u32),
) -> ReferenceRegion {
    region_of(crop_rect(crop, crops, size), size)
}

/// The picture a layer's file is read for: the frame of `size`, the
/// document's crop, and where the file was placed before.
pub fn file_frame(
    crop: CropRecord,
    crops: MeasuredCrops,
    size: (u32, u32),
    origin: Option<[u32; 2]>,
    levels: usize,
) -> crate::file_layers::Frame {
    // A rotated crop has no corner in the picture's upright frame to
    // place a file of its size at.
    let rotated_crop = turned_crop(crop, crops.automatic, size)
        .map(|frame| (frame.size[0].round() as u32, frame.size[1].round() as u32));
    let crop = crop_rect(crop, crops, size)
        .filter(|_| rotated_crop.is_none())
        .map(|[left, top, right, bottom]| {
            [
                left.max(0.0) as u32,
                top.max(0.0) as u32,
                (right - left).max(1.0) as u32,
                (bottom - top).max(1.0) as u32,
            ]
        });
    crate::file_layers::Frame {
        size,
        crop,
        rotated_crop,
        origin,
        levels: levels.max(1),
    }
}

/// The output stretches resolved from samples of a part of the picture
/// ([`stretches_sampled_beneath`]), bottom first: each one's step, and the
/// view of the part it is resolved from.
///
/// - An adjustment layer's stretch is resolved from what is beneath the
///   layer: in a group, the group's members beneath it; outside one, the
///   layers beneath it.
/// - A group's own stretch is resolved from the group's members combined,
///   after the group's own steps before the stretch.
/// - The own stretch of a layer that shows one input is resolved from that
///   input in gray, after the layer's own steps before the stretch.
pub fn beneath_views(document: &Document) -> Vec<(Uuid, View)> {
    let wanted = stretches_sampled_beneath(document);
    let layers = document.layers();
    let needs = |step: &crate::studio_model::StepRecord| match &step.kind {
        StepKind::Operation { settings, .. } => crate::output_stretch::config_of(settings)
            .is_some_and(|config| crate::output_stretch::needs_samples(&config)),
        _ => false,
    };
    let mut views = Vec::new();
    for (at, layer) in layers.iter().enumerate() {
        if !layer.visible {
            continue;
        }
        for (place, step) in layer.steps.iter().enumerate() {
            if !wanted.contains(&step.id) || !needs(step) {
                continue;
            }
            views.push((
                step.id,
                View {
                    subject: Subject::Layer(layer.id),
                    up_to: UpTo::EndOf(StageKind::Combine),
                    stretch: DisplayStretch::Document,
                    own_until: Some(crate::studio_model::OwnUntil {
                        layer: layer.id,
                        after: place.checked_sub(1).map(|before| layer.steps[before].id),
                    }),
                },
            ));
        }
        let Some(step) = layer.source.adjustment_step() else {
            continue;
        };
        if !wanted.contains(&step.id) || !needs(step) {
            continue;
        }
        // The layer right beneath it, in the same group or at the top.
        let Some(below) = at
            .checked_sub(1)
            .filter(|below| layers[*below].group == layer.group)
        else {
            continue;
        };
        let subject = match layer.group {
            Some(_) => Subject::MembersUpTo(layers[below].id),
            None => Subject::LayersUpTo(layers[below].id),
        };
        views.push((
            step.id,
            View {
                subject,
                up_to: UpTo::EndOf(StageKind::Combine),
                stretch: DisplayStretch::Document,
                own_until: None,
            },
        ));
    }
    views
}

/// How many times a scene is built again after planes it waits for are
/// worked out, before the render gives up. Each round works out every plane
/// the scene waits for, and a plane's own stretch may wait for one more, so
/// a document settles in two or three.
const SETTLE_ROUNDS: usize = 8;

/// The id of the whole picture's samples among a render's resolved chains.
const WHOLE_PICTURE: u64 = 1;

/// What builds a scene from the bands and the chains resolved so far.
type BuildScene<'a> = dyn Fn(&Bands, &mut ResolvedChains) -> (Scene, Vec<BandState>) + 'a;

/// A store opened for a render, and what has been worked out from it.
pub(crate) struct Work<'a> {
    document: &'a Document,
    store: Arc<StoreTiles>,
    /// The bands, each analysed from the whole image, with no planes.
    base: Bands,
    /// The planes read from files and worked out from the store, in the
    /// order the picture's inputs number them. Planes are only added.
    planes: Vec<Arc<DerivedPlane>>,
    /// The planes that could not be worked out.
    failed: Vec<DerivedKey>,
    analysed: Vec<(Vec<BandState>, Arc<Vec<BandStretch>>)>,
    chains: ResolvedChains,
    pub(crate) not_drawn: Vec<String>,
    stop: Option<&'a CancelSignal>,
    /// The picture's width and height.
    pub(crate) size: (u32, u32),
    /// What the store measured of the area its inputs cover.
    crops: MeasuredCrops,
    /// The stretch a channel is drawn with where no step of the document
    /// has stretched it yet. Empty leaves such a channel linear, as an
    /// export does.
    view_stretch: Vec<StretchModel>,
}

impl<'a> Work<'a> {
    /// Opens `store` to render `document` from it: the bands analysed from
    /// the whole image, and the planes that come from files. No stretch
    /// that reads samples of the picture is resolved yet
    /// ([`Work::resolve`]).
    ///
    /// Reading the whole image takes seconds for a large picture, so work
    /// that renders a document several ways opens it once.
    pub(crate) fn open(
        document: &'a Document,
        store: &Path,
        files: &dyn LayerFiles,
        late: &dyn LateResults,
        options: &'a RenderDocument,
    ) -> Result<Self, String> {
        let stop = options.stop.as_ref();
        let stopped = move || stop.is_some_and(CancelSignal::is_cancelled);
        let (tiles, bands) = open_store(store)?;
        let tiles = Arc::new(tiles);
        let pyramid = tiles.pyramid();
        let size = (pyramid.width, pyramid.height);
        // Each band analysed from the whole image, not from the patches read
        // when the store is opened.
        let whole = tiles.whole_samples(bands.automatic_crop, &stopped)?;
        let mut base = bands.with_whole_samples(&whole);
        drop(whole);
        base.store = Some(tiles.clone());
        // A store prepared before the trimmed crop was recorded has it
        // measured for a picture that keeps it.
        if document.crop == CropRecord::Trimmed && base.trimmed_crop.is_none() {
            base.trimmed_crop = psf_studio_core::prepare::measure_trimmed_crop(store);
        }
        let crops = base.crops();
        let mut work = Work {
            document,
            store: tiles,
            base,
            planes: Vec::new(),
            failed: Vec::new(),
            analysed: Vec::new(),
            chains: ResolvedChains::default(),
            not_drawn: Vec::new(),
            stop,
            size,
            crops,
            view_stretch: Vec::new(),
        };
        read_files(&mut work, store, files, late, crops, size);
        Ok(work)
    }

    /// The work for `document` from what the canvas has already read:
    /// `bands` is its store analysed from the whole image, and `planes`
    /// are the planes worked out from it and read from files. Planes the
    /// document needs and `planes` lacks are worked out as usual. `None`
    /// when `bands` come from no store.
    pub(crate) fn ready(
        document: &'a Document,
        bands: &Bands,
        planes: &[Arc<DerivedPlane>],
        options: &'a RenderDocument,
    ) -> Option<Self> {
        let store = bands.store.clone()?;
        let pyramid = store.pyramid();
        let size = (pyramid.width, pyramid.height);
        Some(Work {
            document,
            store,
            base: bands.clone(),
            planes: planes.to_vec(),
            failed: Vec::new(),
            analysed: Vec::new(),
            chains: ResolvedChains::default(),
            not_drawn: Vec::new(),
            stop: options.stop.as_ref(),
            size,
            crops: bands.crops(),
            view_stretch: Vec::new(),
        })
    }

    /// The part of the picture its stretches are measured over.
    pub(crate) fn measured(&self) -> ReferenceRegion {
        measured_region(self.document.crop, self.crops, self.size)
    }

    /// Resolves what the document's scenes read from samples of a part of
    /// the picture: the narrowband balance, and each output stretch with
    /// layers above it. `unit_done` is called as each is done.
    pub(crate) fn resolve(&mut self, unit_done: &mut dyn FnMut()) -> Result<(), String> {
        let document = self.document;
        let measured = self.measured();
        let view_stretch = self.view_stretch.clone();
        let view_stretch = view_stretch.as_slice();

        // The narrowband balance, from the bands' stretches in the final
        // picture: output stretches do not change it, so it comes first.
        let (final_scene, states) = self.settled(&|bands, chains| {
            scene(
                document,
                bands,
                &Place::Final.view(),
                0,
                None,
                chains,
                view_stretch,
            )
        })?;
        if !self.planes.is_empty() {
            unit_done();
        }
        resolve_balance(self, &final_scene, &states);

        // The samples beneath each output stretch that has layers above it,
        // bottom first: a stretch above another reads what the lower one
        // left.
        for (at, (step, view)) in beneath_views(document).into_iter().enumerate() {
            let (beneath, _) = self.settled(&|bands, chains| {
                scene(document, bands, &view, 0, None, chains, view_stretch)
            })?;
            // A stretch beneath this one that could not be resolved leaves
            // this one unresolved too; the picture lists both.
            if beneath
                .omitted
                .iter()
                .any(|words| words.ends_with(SAMPLING_BENEATH))
            {
                continue;
            }
            let image = self.render(&beneath.picture(&[]), measured, None)?;
            self.chains
                .beneath
                .insert(step, (WHOLE_PICTURE + 1 + at as u64, Arc::new(image.data)));
            unit_done();
        }
        Ok(())
    }

    /// The scene of `view` of `document`, ready to render. `document` is
    /// the one the work was opened for, or that one with changes that
    /// alter nothing [`Work::resolve`] resolved. `unit_done` is called
    /// after each render of the picture the scene needs first.
    pub(crate) fn drawn(
        &mut self,
        document: &Document,
        view: &View,
        unit_done: &mut dyn FnMut(),
    ) -> Result<Scene, String> {
        // The whole picture beneath the steps on top that read samples of
        // it: the output stretches resolved from the picture, and Texture.
        // A view that stops before all of them, as an input's does, reads
        // none.
        let view_stretch = self.view_stretch.clone();
        let view_stretch = view_stretch.as_slice();
        let samples = if needs_picture(document) && view_reads_picture(document, view) {
            let (sampled, _) = self.settled(&|bands, chains| {
                sampled_scene(document, bands, 0, chains, view_stretch)
            })?;
            let image = self.render(&sampled.combined(&[]), self.measured(), None)?;
            self.chains.whole = Some((image.width, image.height));
            unit_done();
            #[cfg(test)]
            SAMPLED_PICTURES.with(|count| count.set(count.get() + 1));
            Some(image.data)
        } else {
            None
        };
        let (mut drawn, _) = self.settled(&|bands, chains| {
            scene(
                document,
                bands,
                view,
                0,
                samples.as_deref().map(|samples| (WHOLE_PICTURE, samples)),
                chains,
                view_stretch,
            )
        })?;
        drop(samples);
        drawn.note_refused_stretches(document, &self.base.names);
        // A Pixel math step that rescales its result needs the result's
        // range over the whole picture, whatever part of it is rendered:
        // measured here, one step after another, since a step's range
        // depends on the rescaled steps beneath it.
        while let Some((key, unscaled)) = drawn.ranges_wanted().into_iter().next() {
            let [x, y, width, height] =
                crate::math_range::measured_region(self.base.automatic_crop, self.size);
            let region = ReferenceRegion {
                x: x as usize,
                y: y as usize,
                width: width as usize,
                height: height as usize,
            };
            let range = self.extremes(&unscaled, region)?.unwrap_or([0.0, 0.0]);
            drawn
                .ranges
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(key, range);
        }
        Ok(drawn)
    }

    fn stopped(&self) -> bool {
        self.stop.is_some_and(CancelSignal::is_cancelled)
    }

    fn analysis(&mut self, states: &[BandState]) -> Result<Arc<Vec<BandStretch>>, String> {
        if let Some((_, known)) = self.analysed.iter().find(|(at, _)| at == states) {
            return Ok(known.clone());
        }
        let stretches = Arc::new(self.base.stretches(states)?);
        self.analysed.push((states.to_vec(), stretches.clone()));
        Ok(stretches)
    }

    /// The bands with the planes in hand after the store's channels.
    fn bands(&self) -> Bands {
        self.base.with_derived(&self.planes)
    }

    /// The scene `build` gives once every plane it reads is worked out:
    /// the scene is built, the planes it waits for are worked out from the
    /// whole image, and it is built again, until it waits for none.
    fn settled(&mut self, build: &BuildScene) -> Result<(Scene, Vec<BandState>), String> {
        let mut waiting = Vec::new();
        for _ in 0..SETTLE_ROUNDS {
            if self.stopped() {
                return Err(STOPPED.to_string());
            }
            let bands = self.bands();
            let (mut scene, states) = build(&bands, &mut self.chains);
            scene.stretches = self.analysis(&states)?;
            waiting.clear();
            for key in scene.missing_planes() {
                let known = waiting.contains(&key)
                    || self.failed.contains(&key)
                    || self.planes.iter().any(|plane| plane.key == key);
                if !known && worked_out_from_the_store(&key) {
                    waiting.push(key);
                }
            }
            if waiting.is_empty() {
                return Ok((scene, states));
            }
            for key in &waiting {
                self.work_out(key)?;
            }
        }
        Err(format!(
            "the picture's planes did not settle: after {SETTLE_ROUNDS} rounds it still waits for {}",
            waiting
                .iter()
                .map(|key| plane_words(key.kind))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }

    /// Works out one plane from the whole image. A plane that cannot be
    /// worked out is listed as not drawn, and the picture is rendered
    /// without it.
    fn work_out(&mut self, key: &DerivedKey) -> Result<(), String> {
        let reads: Vec<_> = key
            .bands
            .iter()
            .zip(&key.states)
            .map(|(band, state)| self.base.band_read(*band, *state))
            .collect();
        let stop = self.stop;
        let stopped = move || stop.is_some_and(CancelSignal::is_cancelled);
        match crate::derived::work_out(&self.store, key, &reads, &AtomicU32::new(0), &stopped) {
            Ok(plane) => self.planes.push(Arc::new(plane)),
            Err(_) if stopped() => return Err(STOPPED.to_string()),
            Err(error) => {
                self.not_drawn
                    .push(format!("{} ({error})", plane_words(key.kind)));
                self.failed.push(key.clone());
            }
        }
        Ok(())
    }

    /// The lowest and the highest value of `picture` over `region`, every
    /// pixel read, from the store and the planes in hand.
    fn extremes(
        &self,
        picture: &Picture,
        region: ReferenceRegion,
    ) -> Result<Option<[f32; 2]>, String> {
        let source = StoreSource::of(self.store.clone()).with_planes(self.planes.clone());
        let stop = self.stop;
        let stopped = move || stop.is_some_and(CancelSignal::is_cancelled);
        crate::math_range::extremes(
            picture,
            &source,
            region,
            &RenderOptions {
                stop: Some(&stopped),
                ..RenderOptions::default()
            },
        )
        .map_err(|error| match error {
            seiza_compose::Error::Cancelled => STOPPED.to_string(),
            error => error.to_string(),
        })
    }

    /// `region` of `picture`, rendered by Seiza on the CPU from the store
    /// and the planes in hand.
    pub(crate) fn render(
        &self,
        picture: &Picture,
        region: ReferenceRegion,
        progress: Option<&(dyn Fn(f32) + Sync)>,
    ) -> Result<LinearImage, String> {
        self.render_in_tiles(picture, region, RenderOptions::default().tile, progress)
    }

    /// [`Work::render`] in tiles of `tile` pixels a side. The tiles change
    /// no pixel. Each is rendered with a margin for the steps that read
    /// neighbors, so where the margin is wide, as around a smoothed mask,
    /// large tiles are faster.
    pub(crate) fn render_in_tiles(
        &self,
        picture: &Picture,
        region: ReferenceRegion,
        tile: usize,
        progress: Option<&(dyn Fn(f32) + Sync)>,
    ) -> Result<LinearImage, String> {
        let source = StoreSource::of(self.store.clone()).with_planes(self.planes.clone());
        #[cfg(all(test, feature = "gpu"))]
        crate::gpu_parity_tests::draw_twin(picture, &source, region);
        let stop = self.stop;
        let stopped = move || stop.is_some_and(CancelSignal::is_cancelled);
        render_image(
            picture,
            &source,
            region,
            &RenderOptions {
                tile,
                stop: Some(&stopped),
                progress,
            },
        )
        .map_err(|error| match error {
            seiza_compose::Error::Cancelled => STOPPED.to_string(),
            error => error.to_string(),
        })
    }
}

/// Whether a plane is worked out from the store's samples, and not read
/// from a file.
fn worked_out_from_the_store(key: &DerivedKey) -> bool {
    !matches!(
        key.kind,
        DerivedKind::File { .. } | DerivedKind::Tool { .. }
    )
}

/// A plane in a few words, for the list of what is not drawn.
fn plane_words(kind: DerivedKind) -> &'static str {
    match kind {
        DerivedKind::Luminance => "the luminance of red, green and blue",
        DerivedKind::Average => "the mean of red, green and blue",
        DerivedKind::Fine => "star-core compression",
        DerivedKind::ReducedStars { .. } => "reduced stars",
        DerivedKind::StretchedStars { .. } => "stretched stars",
        DerivedKind::StarTint { .. } => "the stars' catalog color",
        DerivedKind::File { .. } => "a layer's file",
        DerivedKind::Tool { .. } => "a tool's result",
    }
}

/// Renders the picture at `place` of `document` from the prepared store at
/// `store`, on this thread.
///
/// - `document`: the picture's document, as it is saved.
/// - `store`: the tile store the document was prepared into, with its
///   record beside it (`<store>.prepared.json`).
/// - `files`: where the files of the document's file layers are.
/// - `late`: where the results of the document's processing tools after the
///   Linear stage are. A tool that has not run is listed in
///   [`Rendered::not_drawn`]; this function runs no tool.
/// - `place`: what to render: [`Place::Final`] for the picture, or any row
///   of the document, such as an input after a step or a mask.
/// - `options`: the region, a way to stop and a way to follow progress.
///
/// See the module's description for what is measured from which samples.
/// The view stretch never applies: a channel the document does not stretch
/// at `place` is linear.
pub fn render_document(
    document: &Document,
    store: &Path,
    files: &dyn LayerFiles,
    late: &dyn LateResults,
    place: &Place,
    options: &RenderDocument,
) -> Result<Rendered, String> {
    // A view cannot tell a row that is gone from one that is there, and
    // would draw another picture for it.
    if let Some(gone) = place.gone(document) {
        return Err(format!("this place cannot be rendered: {gone}"));
    }
    let gray = place.is_input()
        || matches!(place, Place::Mask(_) | Place::LayerMask(_))
        || plan(document, &place.view()).gray;
    let mut rendered = render_view(document, store, files, late, &place.view(), options)?;
    rendered.gray = gray;
    Ok(rendered)
}

/// [`render_document`] of a view that may be no row's, such as the members
/// of a group beneath a tool's layer. [`Rendered::gray`] is false.
pub fn render_view(
    document: &Document,
    store: &Path,
    files: &dyn LayerFiles,
    late: &dyn LateResults,
    view: &View,
    options: &RenderDocument,
) -> Result<Rendered, String> {
    let tell = |share: f32| {
        if let Some(progress) = &options.progress {
            progress.set(share);
        }
    };
    tell(0.0);
    let work = Work::open(document, store, files, late, options)?;
    rendered_by(work, document, view, options).map(|(rendered, _)| rendered)
}

/// The picture `work` renders of `view` of `document`, and the planes the
/// work then has in hand.
fn rendered_by(
    mut work: Work,
    document: &Document,
    view: &View,
    options: &RenderDocument,
) -> Result<(Rendered, Vec<Arc<DerivedPlane>>), String> {
    let tell = |share: f32| {
        if let Some(progress) = &options.progress {
            progress.set(share);
        }
    };
    let size = work.size;
    let automatic = work.base.automatic_crop;
    let measured = work.measured();
    let kept = [measured.x, measured.y, measured.width, measured.height];

    // The work before the picture's own render is in units no one can
    // count ahead: each takes half of what is left of the first half.
    let mut before = 0.02_f32;
    tell(before);
    let unit_done = |before: &mut f32| {
        *before += (0.5 - *before) / 2.0;
        tell(*before);
    };
    work.resolve(&mut || unit_done(&mut before))?;

    let drawn = work.drawn(document, view, &mut || unit_done(&mut before))?;
    // The last scene is built: the stretches are resolved, and the samples
    // beneath them, each as large as the picture, are no longer read.
    work.chains.beneath.clear();
    let picture = drawn.picture(&[]);
    let peak = picture.peak();

    // A file for an editor and a tool's image are the whole frame. An
    // export is the crop; a rotated crop is turned out of the upright part
    // of the document that holds it, which is what Seiza renders.
    let whole_frame = options.region == RenderRegion::Frame;
    let turned = turned_crop(document.crop, automatic, size)
        .filter(|_| !whole_frame)
        .map(|frame| (frame, frame.rendered_region(size)));
    let region = match (turned, whole_frame) {
        (Some((_, region)), _) => crate::export::within(region, size),
        (None, true) => region_of(None, size),
        (None, false) => measured,
    };
    let start = before;
    let image = work.render(
        &picture,
        region,
        Some(&|share| tell(start + (1.0 - start) * share)),
    )?;
    let mut image = match turned {
        Some((frame, region)) => frame
            .turned_out(&image, [region[0], region[1]])
            .map_err(|error| format!("the crop could not be rotated: {error}"))?,
        None => image,
    };
    // Values above the picture's peak, SDR white unless the picture has
    // headroom, are clipped there, as the canvas shows them. A pixel no
    // input covers is black.
    for value in &mut image.data {
        *value = if value.is_finite() {
            value.min(peak)
        } else {
            0.0
        };
    }
    let awaited = awaited(document, &drawn.omitted);
    let mut not_drawn = drawn.omitted;
    // A step of an operation this build does not know is in no scene.
    for words in work
        .not_drawn
        .into_iter()
        .chain(crate::rendered::unknown_steps(document))
    {
        if !not_drawn.contains(&words) {
            not_drawn.push(words);
        }
    }
    tell(1.0);
    Ok((
        Rendered {
            image,
            peak,
            gray: false,
            not_drawn,
            awaited,
            kept,
        },
        work.planes,
    ))
}

/// A store opened once to render a picture several times, with other
/// steps on each time, as a video of the picture's processing does.
///
/// Opening a store reads the whole image, which takes seconds for a large
/// picture. The planes worked out for one render are kept for the next.
pub struct OpenedStore {
    bands: Bands,
    planes: Vec<Arc<DerivedPlane>>,
    /// What of the document's files and tool results could not be read.
    not_drawn: Vec<String>,
}

impl OpenedStore {
    /// Opens `store` for `document`: the document whose tool results and
    /// layer files every render from this store reads. The arguments are
    /// as [`render_document`] takes them.
    pub fn open(
        document: &Document,
        store: &Path,
        files: &dyn LayerFiles,
        late: &dyn LateResults,
        options: &RenderDocument,
    ) -> Result<Self, String> {
        let work = Work::open(document, store, files, late, options)?;
        Ok(Self {
            bands: work.base,
            planes: work.planes,
            not_drawn: work.not_drawn,
        })
    }

    /// What `view` shows of `variant`: the document the store was opened
    /// for, or that one with some of its steps turned off.
    ///
    /// `view_stretch` draws a channel that no step of `variant` that is
    /// on stretches, as the canvas draws it. Empty leaves it linear, and
    /// the final picture is then what [`render_document`] gives.
    pub fn render(
        &mut self,
        variant: &Document,
        view: &View,
        view_stretch: &[StretchModel],
        options: &RenderDocument,
    ) -> Result<Rendered, String> {
        if let Some(progress) = &options.progress {
            progress.set(0.0);
        }
        let mut work = Work::ready(variant, &self.bands, &self.planes, options)
            .ok_or("the picture has no store to render from")?;
        work.view_stretch = view_stretch.to_vec();
        let (mut rendered, planes) = rendered_by(work, variant, view, options)?;
        self.planes = planes;
        for words in &self.not_drawn {
            if !rendered.not_drawn.contains(words) {
                rendered.not_drawn.push(words.clone());
            }
        }
        Ok(rendered)
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread rendered the whole picture for the
    /// steps that read samples of it.
    pub(crate) static SAMPLED_PICTURES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Reads the planes that come from files into `work`: the results of the
/// document's tools after the Linear stage, and the files its layers show.
/// A result or a file that cannot be read is listed as not drawn. A tool
/// that has not run and a file that is missing are listed by the scene
/// that would draw them.
fn read_files(
    work: &mut Work,
    store: &Path,
    files: &dyn LayerFiles,
    late: &dyn LateResults,
    crops: MeasuredCrops,
    size: (u32, u32),
) {
    // A render reads full resolution only, so the planes keep no pyramid.
    let levels = 1;
    for step in crate::late_tools::late_steps(work.document, store) {
        if !step.enabled {
            continue;
        }
        let Some(found) = late.result(&step) else {
            continue;
        };
        match crate::late_tools::read_result_files(&found, &step, levels) {
            Ok(planes) => work.planes.extend(planes.into_iter().map(Arc::new)),
            Err(error) => work
                .not_drawn
                .push(format!("{} (its result was not read: {error})", step.words)),
        }
    }
    for layer in work.document.layers() {
        let LayerSource::File { file } = &layer.source else {
            continue;
        };
        if !layer.visible {
            continue;
        }
        let Some(path) = files.path(file) else {
            continue;
        };
        let frame = file_frame(work.document.crop, crops, size, file.origin, levels);
        match crate::file_layers::read_planes(&path, &file.name, layer.id, frame) {
            Ok((planes, _)) => work.planes.extend(planes.into_iter().map(Arc::new)),
            Err(error) => work.not_drawn.push(format!("{} ({error})", layer.name)),
        }
    }
}

/// Resolves the narrowband balance of the final picture `scene` into the
/// chains: H-alpha, OIII and SII at a quarter of the resolution, each
/// through its stretch, balanced as Seiza balances them.
fn resolve_balance(work: &mut Work, scene: &Scene, states: &[BandState]) {
    let bands = work.bands();
    let Some(source) = balance_source(
        work.document,
        &bands,
        &scene.layer_bands,
        &scene.layer_stretches,
        states,
    ) else {
        return;
    };
    let transfers = scene.transfers(&[]);
    let reads: Option<Vec<_>> = source
        .channels
        .iter()
        .map(|(band, row)| {
            Some((
                bands.quarter_in(*band, states)?,
                transfers.get(*row)?.clone(),
            ))
        })
        .collect();
    let (width, height) = bands.quarter_size();
    let curves = reads
        .and_then(|reads| crate::sampling::balance_quarter(&reads, width, height, &source.options));
    let Some(curves) = curves else {
        work.not_drawn
            .push("narrowband balance (it could not be resolved)".to_string());
        return;
    };
    work.chains.balance = Some((source.id, balance_curves(&source.channels, &curves)));
}

/// The curves a narrowband balance resolved to, as the scene reads them:
/// each band matched to H-alpha, with the background and midtone of its
/// curve. `curves` holds a background and a midtone per channel, not a
/// number for a channel left as it is; the first channel is H-alpha, the
/// reference.
pub fn balance_curves(
    channels: &[(usize, usize)],
    curves: &[f32],
) -> Vec<crate::output_stretch::BalanceCurve> {
    channels
        .iter()
        .zip(curves.chunks(2))
        .skip(1)
        .filter(|(_, curve)| curve.iter().all(|value| value.is_finite()))
        .map(|((band, _), curve)| (*band, curve[0], curve[1]))
        .collect()
}

/// The picture a whole-picture resolve renders. `bands` are the canvas's,
/// with `planes` after the store's channels; `resolved` holds the samples
/// beneath stretches and the balance the canvas draws with. `places` are
/// the steps to resolve, over `region`, for the canvas's sampling `id`.
#[derive(Clone)]
pub struct WholePicture<'a> {
    pub document: &'a Document,
    pub bands: &'a Bands,
    pub store: Arc<StoreTiles>,
    pub planes: &'a [Arc<DerivedPlane>],
    pub resolved: &'a Resolved,
    pub places: &'a [Place],
    pub region: ReferenceRegion,
    pub id: u64,
}

/// What the canvas's steps that read samples of the picture resolve to
/// from the whole picture, for the canvas's sampling `id` of it.
///
/// The canvas resolves an output stretch and Texture's noise from 64
/// patches it reads back from the GPU, which is fast. This renders the
/// same picture, the one beneath those steps, over all of the picture's
/// `region` on the CPU, and resolves the same steps of each of its
/// `places` from every pixel. `analysis` gives each band's stretch
/// analysis.
///
/// Fails when the scene still waits for a plane: the canvas works the
/// plane out and asks again.
pub fn resolve_from_whole_picture(
    picture: WholePicture<'_>,
    analysis: &dyn Fn(&[BandState]) -> Arc<Vec<BandStretch>>,
    stop: &CancelSignal,
) -> Result<ExactPicture, String> {
    let WholePicture {
        document,
        bands,
        store,
        planes,
        resolved,
        places,
        region,
        id,
    } = picture;
    let mut chains = ResolvedChains::from_resolved(resolved);
    chains.exact = None;
    let (mut sampled, states) = sampled_scene(document, bands, 0, &mut chains, &[]);
    sampled.stretches = analysis(&states);
    if !sampled.missing_planes().is_empty() {
        return Err("a plane the picture reads is not worked out yet".to_string());
    }
    let source = StoreSource::of(store).with_planes(planes.to_vec());
    let stopped = || stop.is_cancelled();
    let image = render_image(
        &sampled.combined(&[]),
        &source,
        region,
        &RenderOptions {
            stop: Some(&stopped),
            ..RenderOptions::default()
        },
    )
    .map_err(|error| match error {
        seiza_compose::Error::Cancelled => STOPPED.to_string(),
        error => error.to_string(),
    })?;
    chains.whole = Some((image.width, image.height));
    for place in places {
        if stop.is_cancelled() {
            return Err(STOPPED.to_string());
        }
        scene(
            document,
            bands,
            &place.view(),
            0,
            Some((id, &image.data)),
            &mut chains,
            &[],
        );
    }
    Ok(chains.resolved_from(id))
}

/// How far what the canvas resolved from its patches is from what the
/// whole picture gives.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResolveDifference {
    /// The largest difference between the two resolutions of any output
    /// stretch, in the stretched value of a gray from 0 to 1
    /// ([`crate::output_stretch::plan_difference`]).
    pub stretch: f32,
    /// The largest difference between the two measures of Texture's
    /// noise, as a share of the whole picture's.
    pub noise: f32,
}

impl ResolveDifference {
    /// A stretched value that differs by more than this is corrected: one
    /// step of an 8-bit display.
    pub const STRETCH_THRESHOLD: f32 = 1.0 / 255.0;
    /// A noise measure that differs by more than this share is corrected.
    pub const NOISE_THRESHOLD: f32 = 0.1;

    /// Whether the difference is large enough for the canvas to draw with
    /// the whole picture's values in place of its patches'.
    pub fn needs_correction(&self) -> bool {
        self.stretch > Self::STRETCH_THRESHOLD || self.noise > Self::NOISE_THRESHOLD
    }
}

/// How far `fast`, what a canvas resolved from the patches of sampling
/// `exact.id` (its chains built the same scenes with the patches as
/// samples), is from `exact`.
pub fn resolve_difference(fast: &ExactPicture, exact: &ExactPicture) -> ResolveDifference {
    let mut difference = ResolveDifference::default();
    for (configs, plans) in &exact.chains {
        let Some((_, others)) = fast.chains.iter().find(|(known, _)| known == configs) else {
            continue;
        };
        for (plan, other) in plans.iter().zip(others) {
            difference.stretch = difference
                .stretch
                .max(crate::output_stretch::plan_difference(plan, other));
        }
    }
    // A Tone step's noise is kept under the steps before it, and an
    // output stretch among them reads differently once it is resolved from
    // other samples. Both lists come from the same scenes built in the
    // same order, so when they are as long, each measure is compared with
    // the one in its place.
    let in_place = fast.noise.len() == exact.noise.len();
    for (at, (steps, noise)) in exact.noise.iter().enumerate() {
        let other = if in_place {
            fast.noise.get(at)
        } else {
            fast.noise.iter().find(|(known, _)| known == steps)
        };
        let Some((_, other)) = other else {
            continue;
        };
        let share = if *noise > 0.0 {
            (noise - other).abs() / noise
        } else if *other > 0.0 {
            f32::INFINITY
        } else {
            0.0
        };
        difference.noise = difference.noise.max(share);
    }
    difference
}
