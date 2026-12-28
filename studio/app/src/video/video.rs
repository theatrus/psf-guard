//! The video mode: the open picture's two videos, each edited on a
//! timeline.
//!
//! - The fly-through ([`VideoKind::FlyThrough`]) is a camera that flies
//!   through the picture's depths. The document keeps its stops
//!   ([`ParallaxVideo`]), and Seiza draws the frames, through
//!   `psf_studio_scene::parallax_video`.
//! - The steps video ([`VideoKind::Steps`]) shows the picture's
//!   processing, step by step. The document keeps its key frames
//!   ([`StepsVideo`]), and `psf_studio_scene::steps_video` draws the
//!   frames.
//!
//! Both are made in three kinds of work that each run on a thread of
//! their own, so the window never waits:
//!
//! - Preparing the scene. For a fly-through the picture is rendered with
//!   and without its stars and cut into depths. For a steps video it is
//!   rendered up to each of its steps. Either takes many seconds. It is
//!   done when the mode opens, and again when the picture's pixels
//!   change.
//! - Drawing frames for the preview. One thread keeps a film of the
//!   video as it is, draws the frame last asked for, and plays the video
//!   at its own pace. A change to a stop or a key frame films again,
//!   which is quick, so the preview follows a slider.
//! - Writing the video to a file.
//!
//! The window's tick takes in what each has done. `video_view.rs` draws
//! the mode.

use super::tools::PictureId;
use super::{CanvasHandle, Studio, TickWake};
use crate::studio_model::{
    KeyMeasure, KeyPicture, KeyView, KeysShown, ParallaxVideo, Place, SettingState, SettingsShown,
    ShownUpTo, StepChange, StepDetail, StepKey, StepsVideo, VideoFrame, VideoStop,
};
use gpui::{Bounds, FocusHandle, Pixels, RenderImage};
use psf_studio_core::calibration::GaiaSource;
use psf_studio_scene::depth_planes::DepthCatalogs;
use psf_studio_scene::interest::Part;
use psf_studio_scene::parallax_video::{
    computer_can_write, computer_encoder, ffmpeg_program, prepare_video, source_side, Film,
    FilmSize, PrepareVideo, TourPace, TourPlace, VideoFile, VideoFormat, VideoScene, LEAST_SIDE,
    NOT_AN_HDR_PICTURE,
};
use psf_studio_scene::render::{
    pixel_document, FilesFolder, LayerFiles, NoFiles, Progress, RenderDocument, ResultsBeside,
};
use psf_studio_scene::steps_video::{
    prepare_steps, write_steps_video, PrepareSteps, StepsFilm, StepsProgress, StepsScene,
    StepsWritten, WriteSteps,
};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// The sliders of a stop: its name, and the least and greatest value it
/// shows. Fly in is in percent; Travel and Stay are in seconds.
pub(super) const STOP_SLIDERS: [(&str, f64, f64); 5] = [
    ("Fly in %", 0.0, 95.0),
    ("Zoom ×", 1.0, 8.0),
    ("Turn °", -180.0, 180.0),
    ("Travel s", 0.5, 30.0),
    ("Stay s", 0.0, 15.0),
];

/// The sliders of a steps video's key frame: its name, and the least and
/// greatest value it shows. Travel, Stay and Before are in seconds.
pub(super) const KEY_SLIDERS: [(&str, f64, f64); 4] = [
    ("Zoom ×", 1.0, 8.0),
    ("Travel s", 0.2, 30.0),
    ("Stay s", 0.0, 15.0),
    ("Before s", 0.0, 10.0),
];

/// The place of the Before slider among [`KEY_SLIDERS`]: only a key frame
/// of a step has it.
pub(super) const KEY_BEFORE_SLIDER: usize = 3;

/// The long side, in pixels, a steps video's pictures are kept at for the
/// preview: more than the preview's own, so a key frame that magnifies
/// still shows detail.
const STEPS_SIDE: usize = 2400;

/// Which of a picture's two videos the mode shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum VideoKind {
    /// A camera that flies through the picture's depths.
    #[default]
    FlyThrough,
    /// The picture's processing, step by step.
    Steps,
}

impl VideoKind {
    pub(super) const ALL: [VideoKind; 2] = [VideoKind::FlyThrough, VideoKind::Steps];

    /// The kind's name on its button.
    pub(super) fn label(self) -> &'static str {
        match self {
            VideoKind::FlyThrough => "Fly-through",
            VideoKind::Steps => "Steps",
        }
    }

    /// The name the control socket gives it.
    pub(super) fn key(self) -> &'static str {
        match self {
            VideoKind::FlyThrough => "fly_through",
            VideoKind::Steps => "steps",
        }
    }

    pub(super) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }
}

/// A video of either kind, as its frames are drawn from it.
#[derive(Clone, PartialEq)]
pub(super) enum AnyVideo {
    Fly(ParallaxVideo),
    /// With what the document gives each key frame: its title, and the
    /// picture it is drawn from.
    Steps(StepsVideo, KeysShown),
}

impl AnyVideo {
    fn looped(&self) -> bool {
        matches!(self, AnyVideo::Fly(video) if video.looped)
    }

    /// Seconds from when the video reaches the stop or the key frame at
    /// `at` until it shows what that one is of: the time a key frame
    /// shows the picture before its steps, and changes from it.
    fn until_shown(&self, at: usize) -> f64 {
        match self {
            AnyVideo::Fly(_) => 0.0,
            AnyVideo::Steps(video, _) => video
                .keys
                .get(at)
                .map_or(0.0, |key| f64::from(key.until_shown())),
        }
    }

    /// The place of the stop or the key frame `id` among the video's.
    fn position(&self, id: Uuid) -> Option<usize> {
        match self {
            AnyVideo::Fly(video) => video.position(id),
            AnyVideo::Steps(video, _) => video.position(id),
        }
    }

    fn fps(&self) -> u32 {
        match self {
            AnyVideo::Fly(video) => video.fps,
            AnyVideo::Steps(video, _) => video.fps,
        }
    }

    /// The video's length as its stops or key frames give it, in seconds.
    fn seconds(&self) -> f32 {
        match self {
            AnyVideo::Fly(video) => video.seconds(),
            AnyVideo::Steps(video, _) => video.seconds(),
        }
    }

    fn frame(&self) -> VideoFrame {
        match self {
            AnyVideo::Fly(video) => video.frame,
            AnyVideo::Steps(video, _) => video.frame,
        }
    }
}

/// A picture prepared for a video of either kind.
pub(super) enum AnyScene {
    Fly(Box<VideoScene>),
    Steps(StepsScene),
}

/// The words for a video asked of the other kind's scene, which the mode
/// never does.
const OTHER_KIND: &str = "the picture was prepared for the other kind of video";

impl AnyScene {
    /// The size of the picture the video shows, in the document's pixels.
    fn picture(&self) -> (usize, usize) {
        match self {
            AnyScene::Fly(scene) => scene.picture,
            AnyScene::Steps(scene) => scene.picture,
        }
    }

    /// The picture's brightest value when it is HDR; 1 is SDR white.
    pub(super) fn hdr_peak(&self) -> Option<f32> {
        match self {
            AnyScene::Fly(scene) => scene.hdr_peak,
            AnyScene::Steps(scene) => scene.hdr_peak,
        }
    }

    /// A film of `video` at `size`. `stopped` is asked while a camera is
    /// fitted to a fly-through's stops.
    fn film(
        &self,
        video: &AnyVideo,
        size: FilmSize,
        stopped: &dyn Fn() -> bool,
    ) -> Result<AnyFilm, String> {
        match (self, video) {
            (AnyScene::Fly(scene), AnyVideo::Fly(video)) => scene
                .film(video, size, stopped)
                .map(|film| AnyFilm::Fly(Box::new(film))),
            (AnyScene::Steps(scene), AnyVideo::Steps(video, shown)) => scene
                .film(video, shown, size)
                .map(|film| AnyFilm::Steps(Box::new(film))),
            _ => Err(OTHER_KIND.to_string()),
        }
    }
}

/// A film of either kind: any frame of a video, drawn on request.
enum AnyFilm {
    Fly(Box<Film>),
    Steps(Box<StepsFilm>),
}

impl AnyFilm {
    fn frames(&self) -> usize {
        match self {
            AnyFilm::Fly(film) => film.frames(),
            AnyFilm::Steps(film) => film.frames(),
        }
    }

    fn fps(&self) -> u32 {
        match self {
            AnyFilm::Fly(film) => film.fps(),
            AnyFilm::Steps(film) => film.fps(),
        }
    }

    fn size(&self) -> (usize, usize) {
        match self {
            AnyFilm::Fly(film) => film.size(),
            AnyFilm::Steps(film) => film.size(),
        }
    }

    fn seconds(&self) -> f64 {
        match self {
            AnyFilm::Fly(film) => film.seconds(),
            AnyFilm::Steps(film) => film.seconds(),
        }
    }

    /// When the video reaches each stop or key frame and leaves it.
    fn times(&self) -> Vec<(f64, f64)> {
        match self {
            AnyFilm::Fly(film) => film.stop_times(),
            AnyFilm::Steps(film) => film.key_times(),
        }
    }

    fn frame_at(&self, seconds: f64) -> usize {
        match self {
            AnyFilm::Fly(film) => film.frame_at(seconds),
            AnyFilm::Steps(film) => film.frame_at(seconds),
        }
    }

    fn frame(&self, index: usize) -> (usize, usize, Vec<u8>) {
        match self {
            AnyFilm::Fly(film) => film.frame(index),
            AnyFilm::Steps(film) => film.frame(index),
        }
    }

    /// The brightest value of an HDR picture's frames, where 1 is SDR
    /// white.
    fn hdr_peak(&self) -> Option<f32> {
        match self {
            AnyFilm::Fly(film) => film.hdr_peak(),
            AnyFilm::Steps(film) => film.hdr_peak(),
        }
    }

    /// Frame `index` of an HDR picture with its highlights, in the
    /// working space. `None` for an SDR picture.
    fn frame_display(&self, index: usize) -> Option<(usize, usize, Vec<f32>)> {
        match self {
            AnyFilm::Fly(film) => film.frame_display(index),
            AnyFilm::Steps(film) => film.frame_display(index),
        }
    }

    /// The pixel of the document frame `index` shows at `at`.
    fn aim_at(&self, scene: &AnyScene, index: usize, at: [f64; 2]) -> Option<[f32; 2]> {
        match (self, scene) {
            (AnyFilm::Fly(film), AnyScene::Fly(scene)) => Some(film.aim_at(scene, index, at)),
            (AnyFilm::Steps(film), _) => Some(film.aim_at(index, at)),
            _ => None,
        }
    }

    /// What was changed of the video, or could not be drawn of it.
    fn notes(&self) -> Vec<String> {
        match self {
            AnyFilm::Fly(film) => film.notes.iter().chain(&film.warnings).cloned().collect(),
            AnyFilm::Steps(film) => film.warnings.clone(),
        }
    }
}

/// What a prepared scene is of: the picture, the pixels its document
/// gives, and the kind of video. A scene is used only while all are as
/// they were.
#[derive(Clone, PartialEq)]
struct SceneKey {
    picture: PictureId,
    /// A hash of the document without what changes no pixel.
    pixels: u64,
    kind: VideoKind,
    /// A hash of the pictures a steps video's key frames show, which the
    /// scene holds. Zero for a fly-through.
    shows: u64,
}

/// A scene that is being prepared.
struct Preparing {
    key: SceneKey,
    stop: AtomicBool,
    /// Thousandths of the renders done.
    rendered: AtomicU32,
    done: Mutex<Option<Result<AnyScene, String>>>,
    started: Instant,
}

/// A scene ready to be filmed.
struct Prepared {
    key: SceneKey,
    /// Counts the scenes prepared, so the preview knows a new one.
    serial: u64,
    scene: Arc<AnyScene>,
}

/// What the document needs to be rendered away from the window.
struct SceneInputs {
    document: crate::studio_model::Document,
    store: PathBuf,
    files: Option<PathBuf>,
    objects: GaiaSource,
    object_distances: GaiaSource,
    star_distances: GaiaSource,
}

impl SceneInputs {
    fn prepare(
        &self,
        side: usize,
        stopped: impl Fn() -> bool + Send + Sync + 'static,
        told: impl Fn(f32) + Send + Sync + 'static,
    ) -> Result<VideoScene, String> {
        let files = self.files();
        let started = Instant::now();
        let scene = prepare_video(
            &self.document,
            &self.store,
            files.as_ref(),
            &ResultsBeside(self.store.clone()),
            &PrepareVideo {
                sources: &psf_studio_core::tools::host::sources_folder(&self.store),
                catalogs: DepthCatalogs {
                    objects: &self.objects,
                    object_distances: &self.object_distances,
                    star_distances: &self.star_distances,
                },
                // Studio asks no archive on its own: the star distances
                // are a catalog a person installs.
                online: false,
                side,
                render: RenderDocument {
                    stop: Some(psf_studio_core::tools::host::CancelSignal::new(stopped)),
                    progress: Some(Progress::new(told)),
                    ..RenderDocument::default()
                },
            },
        );
        if super::timing() {
            eprintln!("video scene: {:.1} s", started.elapsed().as_secs_f64());
        }
        scene
    }

    fn files(&self) -> Box<dyn LayerFiles> {
        match &self.files {
            Some(folder) => Box::new(FilesFolder(folder.clone())),
            None => Box::new(NoFiles),
        }
    }

    /// The pictures the key frames of the steps video show, for its
    /// preview. The pictures `reuse` holds, a scene of the same picture,
    /// are not drawn again.
    fn prepare_steps(
        &self,
        reuse: Option<&AnyScene>,
        stopped: impl Fn() -> bool + Send + Sync + 'static,
        told: impl Fn(f32) + Send + Sync + 'static,
    ) -> Result<StepsScene, String> {
        let video = self.document.steps_video_now();
        let shown = video.keys_shown(&self.document);
        let (pictures, zooms) = (shown.all_pictures(), shown.zooms(&video.keys));
        let reuse = match reuse {
            Some(AnyScene::Steps(scene)) => Some(scene),
            _ => None,
        };
        let started = Instant::now();
        let scene = prepare_steps(
            &self.document,
            &self.store,
            self.files().as_ref(),
            &ResultsBeside(self.store.clone()),
            &PrepareSteps {
                side: STEPS_SIDE,
                render: RenderDocument {
                    stop: Some(psf_studio_core::tools::host::CancelSignal::new(stopped)),
                    progress: Some(Progress::new(told)),
                    ..RenderDocument::default()
                },
                pictures: &pictures,
                zooms: &zooms,
                reuse,
            },
        );
        // What each key frame's steps change is measured here, so the
        // window's thread only looks it up.
        if let Ok(scene) = &scene {
            self.document
                .step_key_measures(&video, &|before, own, zoom| {
                    scene.measure(before, own, zoom)
                });
        }
        if super::timing() {
            eprintln!(
                "steps video scene: {:.1} s",
                started.elapsed().as_secs_f64()
            );
        }
        scene
    }

    /// Writes the steps video `video` to `file`.
    fn write_steps(
        &self,
        video: &StepsVideo,
        file: &VideoFile,
        stopped: impl Fn() -> bool + Send + Sync + 'static,
        progress: &mut dyn FnMut(StepsProgress),
    ) -> Result<StepsWritten, String> {
        write_steps_video(
            &self.document,
            &self.store,
            self.files().as_ref(),
            &ResultsBeside(self.store.clone()),
            &WriteSteps {
                video,
                file,
                render: &RenderDocument {
                    stop: Some(psf_studio_core::tools::host::CancelSignal::new(stopped)),
                    ..RenderDocument::default()
                },
            },
            progress,
        )
    }
}

/// Which frame the preview shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Head {
    /// The frame this many seconds from the start.
    Seconds(f64),
    /// The frame in which the video reaches this stop or key frame,
    /// wherever a change to the video moves it in time.
    Stop(Uuid),
}

/// Which frame the preview thread is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Seconds(f64),
    /// The stop or key frame at this place among the video's.
    Stop(usize),
    /// Every frame from this many seconds on, at the video's pace.
    Play(f64),
}

/// What the preview thread is asked to draw. The newest request replaces
/// one it has not started on.
struct Ask {
    serial: u64,
    scene: Arc<AnyScene>,
    scene_serial: u64,
    video: AnyVideo,
    /// The long side of the preview, in pixels.
    side: usize,
    at: At,
    /// A place in the frame, as shares of its width and height: the
    /// answer says which pixel of the document the frame shows there.
    aim: Option<[f64; 2]>,
    shows: Shows,
}

/// What shows the preview's frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shows {
    /// The window's own drawing, in SDR: for a window whose canvas has no
    /// surface of its own.
    Window,
    /// The canvas, which draws each frame on the GPU at the display's
    /// pace. With `wide`, an HDR picture's frames keep their highlights,
    /// as the canvas shows the picture's.
    Canvas { wide: bool },
}

/// A frame of the preview for the canvas to show in place of the
/// document.
pub(crate) struct SlidePicture {
    /// Its width and height, in pixels.
    size: (u32, u32),
    values: SlideValues,
    /// A number no other frame has.
    version: u64,
    /// The primaries the values are in.
    space: psf_studio_render::WorkingSpace,
    /// The brightest value: 1, SDR white, unless the frame is HDR.
    peak: f32,
}

/// A frame's values, row by row: red, green, blue and alpha.
enum SlideValues {
    /// 8 bits each, as an SDR display shows them.
    Bytes(Vec<u8>),
    /// The bits of half floats, where 1 is SDR white.
    Half(Vec<u16>),
}

impl SlidePicture {
    /// The frame as the renderer takes it. The canvas around it is the
    /// color of the preview's background.
    pub(super) fn as_slide(&self) -> psf_studio_render::Slide<'_> {
        let [_, red, green, blue] = super::video_view::SCREEN.to_be_bytes();
        psf_studio_render::Slide {
            size: self.size,
            pixels: match &self.values {
                SlideValues::Bytes(bytes) => psf_studio_render::SlidePixels::Rgba8(bytes),
                SlideValues::Half(values) => psf_studio_render::SlidePixels::Half(values),
            },
            version: self.version,
            space: self.space,
            peak: self.peak,
            around: [red, green, blue].map(|value| f32::from(value) / 255.0),
        }
    }

    /// Whether the frame holds values above SDR white.
    fn is_hdr(&self) -> bool {
        matches!(self.values, SlideValues::Half(_))
    }
}

/// A frame as the canvas shows it: an HDR picture's with its highlights
/// when `wide`, and any other as an SDR display shows it.
fn slide_of(film: &AnyFilm, index: usize, wide: bool) -> SlidePicture {
    static VERSIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let version = VERSIONS.fetch_add(1, Ordering::Relaxed);
    if wide
        && let Some(peak) = film.hdr_peak()
        && let Some((width, height, values)) = film.frame_display(index)
    {
        let mut half = vec![0_u16; width * height * 4];
        half.par_chunks_mut(4)
            .zip(values.par_chunks(3))
            .for_each(|(out, rgb)| {
                for (out, value) in out.iter_mut().zip(rgb) {
                    *out = half::f16::from_f32(*value).to_bits();
                }
                out[3] = half::f16::ONE.to_bits();
            });
        return SlidePicture {
            size: (width as u32, height as u32),
            values: SlideValues::Half(half),
            version,
            // An HDR picture is filmed in the working space.
            space: crate::canvas::WORKING_SPACE,
            peak,
        };
    }
    let (width, height, rgb) = film.frame(index);
    let mut bytes = vec![255_u8; width * height * 4];
    bytes
        .par_chunks_mut(4)
        .zip(rgb.par_chunks(3))
        .for_each(|(out, rgb)| out[..3].copy_from_slice(rgb));
    SlidePicture {
        size: (width as u32, height as u32),
        values: SlideValues::Bytes(bytes),
        version,
        // A frame for an SDR display is in sRGB.
        space: psf_studio_render::WorkingSpace::Srgb,
        peak: 1.0,
    }
}

/// A frame the preview thread drew.
struct Drawn {
    /// The frame for the window to draw. `None` when the canvas shows it.
    image: Option<Arc<RenderImage>>,
    /// The frame's width and height, in pixels.
    size: (usize, usize),
    /// Whether the frame is shown with an HDR picture's highlights.
    hdr: bool,
    seconds: f64,
    frame: usize,
    facts: FilmFacts,
}

/// A frame drawn and not yet shown.
struct Frame {
    image: Option<Arc<RenderImage>>,
    slide: Option<Arc<SlidePicture>>,
    size: (usize, usize),
}

impl Frame {
    /// Draws frame `index` of `film` for what shows it.
    fn draw(film: &AnyFilm, index: usize, shows: Shows) -> Option<Self> {
        match shows {
            Shows::Window => {
                let (width, height, rgb) = film.frame(index);
                Some(Self {
                    image: Some(render_image((width, height, rgb))?),
                    slide: None,
                    size: (width, height),
                })
            }
            Shows::Canvas { wide } => {
                let slide = slide_of(film, index, wide);
                Some(Self {
                    size: (slide.size.0 as usize, slide.size.1 as usize),
                    image: None,
                    slide: Some(Arc::new(slide)),
                })
            }
        }
    }

    /// Shows the frame, on the canvas when the canvas shows it, and gives
    /// what the window is told of it.
    fn show(self, canvas: &CanvasHandle, index: usize, facts: &FilmFacts) -> Drawn {
        let hdr = self.slide.as_ref().is_some_and(|slide| slide.is_hdr());
        if let Some(slide) = self.slide {
            canvas.show_slide(slide);
        }
        Drawn {
            image: self.image,
            size: self.size,
            hdr,
            seconds: index as f64 / f64::from(facts.fps.max(1)),
            frame: index,
            facts: facts.clone(),
        }
    }
}

/// What is known of the video once it is filmed: a camera fitted to a
/// fly-through's stops, or a steps video's key frames timed.
#[derive(Clone)]
pub(super) struct FilmFacts {
    /// The video that was filmed.
    of: AnyVideo,
    pub(super) seconds: f64,
    pub(super) frames: usize,
    pub(super) fps: u32,
    pub(super) size: (usize, usize),
    /// When the video reaches each stop or key frame and leaves it, in
    /// seconds.
    pub(super) stop_times: Vec<(f64, f64)>,
    /// What Seiza changed of the stops so the camera stays in the
    /// picture, and what of the video's text cannot be drawn.
    pub(super) notes: Vec<String>,
}

/// The preview thread's answer to a request.
struct Reply {
    serial: u64,
    drawn: Result<Drawn, String>,
    /// The pixel of the document at the place the request asked about.
    aimed: Option<[f32; 2]>,
    /// Whether the video played to its end.
    ended: bool,
}

struct PreviewShared {
    ask: Mutex<Option<Ask>>,
    wake: Condvar,
    reply: Mutex<Option<Reply>>,
    closed: AtomicBool,
    tick: TickWake,
    /// The canvas, which shows the frames drawn for it.
    canvas: CanvasHandle,
}

/// The thread that draws the preview's frames. It ends when this is
/// dropped.
struct Preview {
    shared: Arc<PreviewShared>,
    started: bool,
}

impl Preview {
    fn new(tick: TickWake, canvas: CanvasHandle) -> Self {
        Self {
            shared: Arc::new(PreviewShared {
                ask: Mutex::new(None),
                wake: Condvar::new(),
                reply: Mutex::new(None),
                closed: AtomicBool::new(false),
                tick,
                canvas,
            }),
            started: false,
        }
    }

    fn ask(&mut self, ask: Ask) {
        if !self.started {
            self.started = true;
            let shared = self.shared.clone();
            std::thread::Builder::new()
                .name("video preview".to_string())
                .spawn(move || draw_previews(&shared))
                .expect("the preview thread starts");
        }
        *self.shared.ask.lock().expect("video request") = Some(ask);
        self.shared.wake.notify_one();
    }

    fn take(&self) -> Option<Reply> {
        self.shared.reply.lock().expect("video frame").take()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        // Set under the lock the thread checks it under, so the thread
        // cannot begin to wait between the two.
        let _slot = self.shared.ask.lock();
        self.shared.closed.store(true, Ordering::Relaxed);
        self.shared.wake.notify_one();
    }
}

/// A frame as GPUI draws it: its bytes in blue, green, red, alpha order.
fn render_image((width, height, rgb): (usize, usize, Vec<u8>)) -> Option<Arc<RenderImage>> {
    let mut bgra = Vec::with_capacity(width * height * 4);
    for [red, green, blue] in rgb.as_chunks::<3>().0 {
        bgra.extend_from_slice(&[*blue, *green, *red, 255]);
    }
    let image = image::RgbaImage::from_raw(width as u32, height as u32, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(image)
    ])))
}

fn facts_of(film: &AnyFilm, video: &AnyVideo) -> FilmFacts {
    FilmFacts {
        of: video.clone(),
        seconds: film.seconds(),
        frames: film.frames(),
        fps: film.fps(),
        size: film.size(),
        stop_times: film.times(),
        notes: film.notes(),
    }
}

/// The preview thread: fits a camera to the stops of the newest request,
/// draws the frame it asks for, and plays on from there when asked.
fn draw_previews(shared: &PreviewShared) {
    struct Filmed {
        scene: Arc<AnyScene>,
        scene_serial: u64,
        video: AnyVideo,
        side: usize,
        film: AnyFilm,
        facts: FilmFacts,
    }
    /// A video that is playing. Each frame is drawn before its time and
    /// shown at it, so the frames are shown at an even pace however long
    /// each took to draw.
    struct Playing {
        serial: u64,
        shows: Shows,
        /// The frame shown at `started`.
        first: usize,
        started: Instant,
        /// The frame to draw next.
        next: usize,
        /// A frame drawn and waiting for its time, with whether it is the
        /// video's last.
        ready: Option<(usize, Frame, bool)>,
        /// How long a frame takes to draw, in seconds: a mean that follows
        /// the last few frames. 0 before the first.
        cost: f64,
        /// How many frames on each frame shown is from the one before.
        every: usize,
    }
    impl Playing {
        /// When frame `index` is due.
        fn due(&self, index: usize, fps: u32) -> Instant {
            let frames = index.saturating_sub(self.first) as f64;
            self.started + Duration::from_secs_f64(frames / f64::from(fps.max(1)))
        }

        /// How many frames on the next frame shown is. It is the next one
        /// while a frame is drawn in less time than the video gives it.
        /// When drawing takes longer, every second or third frame is
        /// shown, so the frames shown are still evenly spaced. The step
        /// goes back down only once drawing is clearly quick enough, so
        /// the pace does not keep changing.
        fn step(&mut self, fps: u32) -> usize {
            let frames = self.cost * f64::from(fps.max(1));
            let needed = (frames * 1.1).ceil().max(1.0) as usize;
            let roomy = (frames * 1.4).ceil().max(1.0) as usize;
            self.every = self.every.clamp(needed, roomy.max(needed));
            self.every
        }
    }
    let mut filmed: Option<Filmed> = None;
    let mut playing: Option<Playing> = None;
    loop {
        // While a frame waits for its time, the wait for a request ends
        // at that time.
        let due = match (&playing, &filmed) {
            (Some(play), Some(filmed)) => play
                .ready
                .as_ref()
                .map(|(index, _, _)| play.due(*index, filmed.facts.fps)),
            _ => None,
        };
        let ask = {
            let mut slot = shared.ask.lock().expect("video request");
            loop {
                if shared.closed.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(ask) = slot.take() {
                    break Some(ask);
                }
                if playing.is_none() {
                    slot = shared.wake.wait(slot).expect("video request");
                    continue;
                }
                // A video that is playing draws its next frame, or waits
                // for the time of the one it drew.
                let wait = due.map_or(Duration::ZERO, |due| {
                    due.saturating_duration_since(Instant::now())
                });
                if wait.is_zero() {
                    break None;
                }
                slot = shared
                    .wake
                    .wait_timeout(slot, wait)
                    .expect("video request")
                    .0;
            }
        };
        let reply = |reply: Reply| {
            *shared.reply.lock().expect("video frame") = Some(reply);
            shared.tick.wake();
        };
        if let Some(ask) = ask {
            playing = None;
            let same = filmed.as_ref().is_some_and(|filmed| {
                filmed.scene_serial == ask.scene_serial
                    && filmed.video == ask.video
                    && filmed.side == ask.side
            });
            if !same {
                // A newer request ends a fit that is under way.
                let superseded = || {
                    shared.closed.load(Ordering::Relaxed)
                        || shared.ask.lock().is_ok_and(|slot| slot.is_some())
                };
                match ask
                    .scene
                    .film(&ask.video, FilmSize::Preview(ask.side), &superseded)
                {
                    Ok(film) => {
                        filmed = Some(Filmed {
                            facts: facts_of(&film, &ask.video),
                            scene: ask.scene.clone(),
                            scene_serial: ask.scene_serial,
                            video: ask.video.clone(),
                            side: ask.side,
                            film,
                        });
                    }
                    Err(_) if superseded() => continue,
                    Err(why) => {
                        filmed = None;
                        reply(Reply {
                            serial: ask.serial,
                            drawn: Err(why),
                            aimed: None,
                            ended: false,
                        });
                        continue;
                    }
                }
            }
            let Some(filmed) = &filmed else {
                continue;
            };
            let seconds = match ask.at {
                At::Seconds(seconds) => seconds,
                // A key frame that shows a before is shown once the
                // picture is its own.
                At::Stop(stop) => filmed
                    .facts
                    .stop_times
                    .get(stop)
                    .map_or(0.0, |(arrive, _)| *arrive + ask.video.until_shown(stop)),
                At::Play(from) => {
                    // Play from the end starts over.
                    let from = if from >= filmed.facts.seconds - 0.05 {
                        0.0
                    } else {
                        from
                    };
                    let first = filmed.film.frame_at(from);
                    playing = Some(Playing {
                        serial: ask.serial,
                        shows: ask.shows,
                        first,
                        started: Instant::now(),
                        next: first,
                        ready: None,
                        cost: 0.0,
                        every: 1,
                    });
                    continue;
                }
            };
            let frame = filmed.film.frame_at(seconds);
            let aimed = ask
                .aim
                .and_then(|at| filmed.film.aim_at(&filmed.scene, frame, at));
            let drawn = Frame::draw(&filmed.film, frame, ask.shows)
                .map(|drawn| drawn.show(&shared.canvas, frame, &filmed.facts))
                .ok_or_else(|| "the frame could not be shown".to_string());
            reply(Reply {
                serial: ask.serial,
                drawn,
                aimed,
                ended: false,
            });
            continue;
        }
        // No request: a video that is playing.
        let (Some(filmed), Some(play)) = (&filmed, &mut playing) else {
            playing = None;
            continue;
        };
        let fps = filmed.facts.fps;
        let frames = filmed.facts.frames.max(1);
        // The frame that waited is shown: its time has come.
        if let Some((index, frame, last)) = play.ready.take() {
            if super::timing() {
                eprintln!(
                    "[timing] video frame {index}: shown {:.1} ms after its time",
                    play.due(index, fps).elapsed().as_secs_f64() * 1e3
                );
            }
            let drawn = Ok(frame.show(&shared.canvas, index, &filmed.facts));
            let serial = play.serial;
            if last {
                playing = None;
            }
            reply(Reply {
                serial,
                drawn,
                aimed: None,
                ended: last,
            });
            continue;
        }
        // The next frame is drawn ahead of its time. A frame whose time
        // passed more than a frame ago, because drawing fell behind, is
        // left out for the one that is due now.
        let behind = play.due(play.next, fps).elapsed().as_secs_f64() * f64::from(fps.max(1));
        let skipped = behind.floor().max(0.0) as usize;
        let mut index = play.next + skipped;
        let mut last = false;
        if index >= frames {
            if filmed.video.looped() {
                // A looped video goes on from its first frame, at the pace
                // it has.
                play.started = play.due(frames, fps);
                play.first = 0;
                index = (index - frames) % frames;
            } else {
                index = frames - 1;
                last = true;
            }
        }
        let began = Instant::now();
        let Some(frame) = Frame::draw(&filmed.film, index, play.shows) else {
            let serial = play.serial;
            playing = None;
            reply(Reply {
                serial,
                drawn: Err("the frame could not be shown".to_string()),
                aimed: None,
                ended: true,
            });
            continue;
        };
        let took = began.elapsed().as_secs_f64();
        play.cost = if play.cost == 0.0 {
            took
        } else {
            play.cost * 0.8 + took * 0.2
        };
        if super::timing() {
            let (width, height) = frame.size;
            eprintln!(
                "[timing] video frame {index}: drawn in {:.1} ms at {width}×{height}, {skipped} skipped",
                took * 1e3
            );
        }
        play.next = index + play.step(fps);
        play.ready = Some((index, frame, last));
    }
}

/// A video that is being written to a file.
struct Writing {
    picture: PictureId,
    file: VideoFile,
    stop: AtomicBool,
    /// Thousandths of a larger scene's renders done, while one is made.
    rendered: AtomicU32,
    /// Whether the frames are being written yet.
    filming: AtomicBool,
    /// The picture of a steps video that is being rendered: its name, and
    /// its number among the pictures the video shows.
    rendering: Mutex<Option<(String, usize, usize)>>,
    frame: AtomicUsize,
    frames: AtomicUsize,
    done: Mutex<Option<Result<FilmFacts, String>>>,
    started: Instant,
}

/// The text field being typed in.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Field {
    /// A stop's title.
    Title(Uuid),
    Watermark,
    /// A steps video's key frame's title.
    KeyTitle(Uuid),
    /// A steps video's watermark.
    StepsWatermark,
}

/// The frame the preview shows.
pub(super) struct Shown {
    /// The frame for the window to draw. `None` when the canvas shows it.
    pub(super) image: Option<Arc<RenderImage>>,
    /// The frame's width and height, in pixels.
    pub(super) size: (usize, usize),
    /// Whether the frame is shown with an HDR picture's highlights.
    pub(super) hdr: bool,
    pub(super) seconds: f64,
    pub(super) frame: usize,
}

/// The video mode of a window.
pub(super) struct VideoMode {
    pub(super) open: bool,
    /// The picture the mode is open on.
    picture: Option<PictureId>,
    /// Which of the picture's videos shows.
    pub(super) kind: VideoKind,
    /// The stop whose settings show.
    pub(super) selected: Option<Uuid>,
    /// The key frame of the steps video whose settings show.
    pub(super) selected_key: Option<Uuid>,
    /// The scenes prepared: one of each kind at most.
    kept: Vec<Prepared>,
    scenes: u64,
    preparing: Option<Arc<Preparing>>,
    /// Why the scene of this key could not be prepared.
    refused: Option<(SceneKey, String)>,
    /// The saved document last looked at, so the pixels are hashed only
    /// when the document changes.
    seen: u64,
    key: Option<SceneKey>,
    preview: Preview,
    pub(super) shown: Option<Shown>,
    /// What the last camera fitted knew: see [`Studio::video_facts`].
    facts: Option<FilmFacts>,
    /// Why a camera could not be fitted to the stops.
    pub(super) film_refused: Option<String>,
    /// Frames no longer shown, which the window forgets when it next
    /// draws.
    stale: Vec<Arc<RenderImage>>,
    pub(super) head: Head,
    pub(super) playing: bool,
    /// The video as it was when it began to play.
    played: Option<AnyVideo>,
    asked: u64,
    answered: u64,
    last_ask: Option<(u64, AnyVideo, At, usize, Shows)>,
    /// Whether the canvas was last told to show the preview's frames.
    on_canvas: bool,
    /// Whether a click in the preview sets where the selected stop looks.
    pub(super) aiming: bool,
    /// Whether Plan a tour waits for a yes before it replaces the stops.
    pub(super) tour_asked: bool,
    /// Whether Plan from the steps waits for a yes before it replaces the
    /// key frames.
    pub(super) steps_plan_asked: bool,
    /// How the plan that is asked about groups the steps. `None` groups
    /// them as the video does now.
    pub(super) steps_plan_detail: Option<StepDetail>,
    /// Whether the plan a person is asked about has a key frame for each
    /// changed setting, when that is what they changed.
    pub(super) steps_plan_each_setting: Option<bool>,
    writing: Option<Arc<Writing>>,
    /// How the last export ended.
    pub(super) line: String,
    /// What an exported video file holds.
    pub(super) format: VideoFormat,
    pub(super) typing: Option<(Field, String)>,
    pub(super) focus: Option<FocusHandle>,
    /// Where the timeline's track and the preview were last drawn.
    pub(super) track: Rc<Cell<Bounds<Pixels>>>,
    pub(super) screen: Rc<Cell<Bounds<Pixels>>>,
    /// The ffmpeg on this computer, looked for when the mode first opens.
    ffmpeg: Option<Option<PathBuf>>,
    /// The encoder chosen in the export panel. `None` until one is
    /// chosen: the computer's own, else ffmpeg.
    pub(super) encoder: Option<VideoEncoder>,
}

/// What writes a video file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VideoEncoder {
    /// The ffmpeg program found on this computer.
    Ffmpeg,
    /// The computer's own encoder: macOS's or Windows's.
    Computer,
}

impl VideoEncoder {
    /// The name the control socket uses.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::Computer => "computer",
        }
    }

    pub(super) fn from_key(key: &str) -> Option<Self> {
        [Self::Ffmpeg, Self::Computer]
            .into_iter()
            .find(|encoder| encoder.key() == key)
    }

    /// The encoder's name as PSF Studio shows it.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::Computer => computer_encoder().unwrap_or("This computer"),
        }
    }
}

/// The encoder that writes a video file: the one `chosen` when this
/// computer has it, else the computer's own, else ffmpeg when it was
/// found. `None` when this computer has neither.
fn encoder_used(
    chosen: Option<VideoEncoder>,
    ffmpeg: bool,
    computer: bool,
) -> Option<VideoEncoder> {
    let has = |encoder: VideoEncoder| match encoder {
        VideoEncoder::Ffmpeg => ffmpeg,
        VideoEncoder::Computer => computer,
    };
    chosen.filter(|encoder| has(*encoder)).or_else(|| {
        [VideoEncoder::Computer, VideoEncoder::Ffmpeg]
            .into_iter()
            .find(|encoder| has(*encoder))
    })
}

/// The encoder that writes one video file. With one `chosen`, that one.
/// With none chosen, the computer's own when it can write this video
/// (`computer_can_write` is asked only then), else ffmpeg when it was
/// found: a file name the computer's encoder does not write, or a format
/// it has no encoder for, goes to ffmpeg. Without ffmpeg the computer's
/// encoder is kept, and it explains why it refuses.
fn encoder_for_file(
    chosen: Option<VideoEncoder>,
    ffmpeg: bool,
    computer: bool,
    computer_can_write: impl FnOnce() -> bool,
) -> Option<VideoEncoder> {
    match encoder_used(chosen, ffmpeg, computer) {
        Some(VideoEncoder::Computer) if chosen.is_none() && ffmpeg && !computer_can_write() => {
            Some(VideoEncoder::Ffmpeg)
        }
        used => used,
    }
}

/// Why a fly-through is not prepared while the catalogs `missing` are not
/// installed, and what to do.
fn distances_needed(missing: &[&str]) -> String {
    let names = match missing {
        [] => String::new(),
        [one] => (*one).to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    };
    format!(
        "A fly-through video moves each star and nebula by its distance, and {names} {} not installed on this computer. Install {} in Settings, under Catalogs and models. Studio prepares the video when you close Settings.",
        if missing.len() == 1 { "is" } else { "are" },
        if missing.len() == 1 { "it" } else { "them" },
    )
}

/// The words for a video file asked of a computer that can write none.
const NO_ENCODER: &str = "This computer has no video encoder PSF Studio can use. Install ffmpeg to export a video file, or export the frames as PNG files.";

impl VideoMode {
    pub(super) fn new(tick: TickWake, canvas: CanvasHandle) -> Self {
        Self {
            open: false,
            picture: None,
            kind: VideoKind::default(),
            selected: None,
            selected_key: None,
            kept: Vec::new(),
            scenes: 0,
            preparing: None,
            refused: None,
            seen: 0,
            key: None,
            preview: Preview::new(tick, canvas),
            shown: None,
            facts: None,
            film_refused: None,
            stale: Vec::new(),
            head: Head::Seconds(0.0),
            playing: false,
            played: None,
            asked: 0,
            answered: 0,
            last_ask: None,
            on_canvas: false,
            aiming: false,
            tour_asked: false,
            steps_plan_asked: false,
            steps_plan_detail: None,
            steps_plan_each_setting: None,
            writing: None,
            line: String::new(),
            format: VideoFormat::H264,
            typing: None,
            focus: None,
            track: Rc::default(),
            screen: Rc::default(),
            ffmpeg: None,
            encoder: None,
        }
    }

    /// The frames the window no longer shows, to be forgotten by it.
    pub(super) fn take_stale(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.stale)
    }

    /// Whether ffmpeg was found on this computer.
    pub(super) fn has_ffmpeg(&self) -> bool {
        matches!(self.ffmpeg, Some(Some(_)))
    }

    /// The encoders this computer has for a video file, its own first.
    pub(super) fn encoders(&self) -> Vec<VideoEncoder> {
        let mut encoders = Vec::new();
        if computer_encoder().is_some() {
            encoders.push(VideoEncoder::Computer);
        }
        if self.has_ffmpeg() {
            encoders.push(VideoEncoder::Ffmpeg);
        }
        encoders
    }

    /// The encoder a video file is written with. `None` when this
    /// computer has none, which leaves the PNG frames.
    pub(super) fn encoder_used(&self) -> Option<VideoEncoder> {
        encoder_used(
            self.encoder,
            self.has_ffmpeg(),
            computer_encoder().is_some(),
        )
    }

    /// The share of the scene's renders done, and how long the scene has
    /// been in the making, while one is.
    pub(super) fn preparing(&self) -> Option<(f32, Duration)> {
        let run = self.preparing.as_ref()?;
        Some((
            run.rendered.load(Ordering::Relaxed) as f32 / 1000.0,
            run.started.elapsed(),
        ))
    }

    /// Why the scene could not be prepared, when it could not.
    pub(super) fn refusal(&self) -> Option<&str> {
        let (key, why) = self.refused.as_ref()?;
        (Some(key) == self.key.as_ref()).then_some(why.as_str())
    }

    /// The scene, when it is of the picture as it is now.
    fn scene_now(&self) -> Option<&Prepared> {
        self.kept
            .iter()
            .find(|prepared| Some(&prepared.key) == self.key.as_ref())
    }

    /// Whether the scene is of an HDR picture, whose video can be HDR.
    pub(super) fn hdr_picture(&self) -> bool {
        self.scene_now()
            .is_some_and(|prepared| prepared.scene.hdr_peak().is_some())
    }

    /// How many pictures a steps video's scene holds, and what the
    /// document asks for that they do not have.
    pub(super) fn steps_scene_facts(&self) -> Option<(usize, Vec<String>)> {
        match self.scene_now()?.scene.as_ref() {
            AnyScene::Steps(scene) => Some((scene.pictures(), scene.not_drawn.clone())),
            AnyScene::Fly(_) => None,
        }
    }

    pub(super) fn scene_ready(&self) -> bool {
        self.scene_now().is_some()
    }

    /// The main nebula's distance and how it was found, how many stars
    /// have a distance of their own, and the depth planes.
    pub(super) fn scene_facts(&self) -> Option<SceneFacts> {
        let AnyScene::Fly(scene) = self.scene_now()?.scene.as_ref() else {
            return None;
        };
        let (nebula_pc, basis) = scene.nebula();
        let (stars, planes) = scene.depths();
        Some(SceneFacts {
            nebula_pc,
            basis,
            stars,
            measured: scene.measured_stars().1,
            planes,
            hdr_peak: scene.hdr_peak,
            warnings: scene.warnings.clone(),
            not_drawn: scene.not_drawn.clone(),
        })
    }

    /// The frames written and their number, or the share of a larger
    /// scene's renders done, and how long the export has run.
    pub(super) fn writing(&self) -> Option<(WritingNow, Duration)> {
        let run = self.writing.as_ref()?;
        let rendering = run.rendering.lock().expect("video export").clone();
        let now = if let Some((name, number, of)) = rendering {
            WritingNow::Picture(name, number, of)
        } else if run.filming.load(Ordering::Relaxed) {
            WritingNow::Frames(
                run.frame.load(Ordering::Relaxed),
                run.frames.load(Ordering::Relaxed),
            )
        } else {
            WritingNow::Scene(run.rendered.load(Ordering::Relaxed) as f32 / 1000.0)
        };
        Some((now, run.started.elapsed()))
    }
}

/// What an export is doing.
pub(super) enum WritingNow {
    /// Making a scene large enough for the video's frame.
    Scene(f32),
    /// Writing this frame of this many.
    Frames(usize, usize),
    /// Rendering a steps video's picture of this name: its number among
    /// the pictures the video shows, and how many those are.
    Picture(String, usize, usize),
}

pub(super) struct SceneFacts {
    pub(super) nebula_pc: f64,
    pub(super) basis: String,
    pub(super) stars: usize,
    /// How many of the stars have a distance Gaia measured.
    pub(super) measured: usize,
    pub(super) planes: Vec<(String, f64)>,
    /// The picture's brightest value when it is HDR; 1 is SDR white.
    pub(super) hdr_peak: Option<f32>,
    pub(super) warnings: Vec<String>,
    pub(super) not_drawn: Vec<String>,
}

/// A time as minutes and seconds to a tenth: `1:07.4`.
pub(super) fn clock(seconds: f64) -> String {
    let tenths = (seconds.max(0.0) * 10.0).round() as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

fn hashed(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// A hash of the pictures a steps video's key frames show, whatever
/// their order and however many key frames show each.
fn pictures_hashed(pictures: &[KeyPicture]) -> u64 {
    use std::hash::{Hash, Hasher};
    let one = |value: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        value(&mut hasher);
        hasher.finish()
    };
    let mut each: Vec<u64> = pictures
        .iter()
        .map(|picture| one(&|hasher| picture.hash(hasher)))
        .collect();
    each.sort_unstable();
    each.dedup();
    one(&|hasher| each.hash(hasher))
}

/// A file name without what a file name cannot hold.
fn file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|letter| match letter {
            '/' | ':' | '\\' => '-',
            letter => letter,
        })
        .collect();
    if name.trim().is_empty() {
        "Video".to_string()
    } else {
        name
    }
}

impl Studio {
    /// The picture's video: the one its document keeps, or the one a
    /// picture starts with.
    pub(super) fn video_now(&self) -> ParallaxVideo {
        match &self.document.video {
            // A document from a file may hold what no edit here leaves.
            Some(video) => video.clone().within_limits(),
            None => ParallaxVideo::starting(),
        }
    }

    /// The picture's steps video: the one its document keeps, or the one
    /// planned from its steps. While the scene of its pictures is ready,
    /// each key frame that is still as planned is fitted to what its
    /// steps change in them.
    pub(super) fn steps_video_now(&self) -> StepsVideo {
        match self.steps_scene_now() {
            Some(scene) => self
                .document
                .steps_video_fitted(&|before, own, zoom| scene.measure(before, own, zoom)),
            None => self.document.steps_video_now(),
        }
    }

    /// The scene of the steps video's pictures, when it is of the picture
    /// as it is now.
    fn steps_scene_now(&self) -> Option<&StepsScene> {
        match self.video.scene_now()?.scene.as_ref() {
            AnyScene::Steps(scene) => Some(scene),
            AnyScene::Fly(_) => None,
        }
    }

    /// How much the steps of each key frame of `video` change its
    /// picture, where the scene's pictures say.
    pub(super) fn step_key_measures(&self, video: &StepsVideo) -> Vec<Option<KeyMeasure>> {
        match self.steps_scene_now() {
            Some(scene) => self
                .document
                .step_key_measures(video, &|before, own, zoom| scene.measure(before, own, zoom)),
            None => vec![None; video.keys.len()],
        }
    }

    /// Keeps the steps video in the document as it shows, before one of
    /// its key frames changes: a key frame fitted to what its step
    /// changes then stays as a person saw it.
    fn keep_steps_video_as_shown(&mut self) {
        let shown = self.steps_video_now();
        if self.document.steps_video_now() != shown {
            self.document.steps_video = Some(shown);
        }
    }

    /// Changes the key frame `id` of the steps video.
    pub(super) fn change_step_key(&mut self, id: Uuid, change: impl FnOnce(&mut StepKey)) -> bool {
        self.keep_steps_video_as_shown();
        self.document.change_step_key(id, change)
    }

    /// Adds a key frame to the steps video after `after`, or at the end.
    pub(super) fn add_step_key(&mut self, after: Option<Uuid>) -> Option<Uuid> {
        self.keep_steps_video_as_shown();
        self.document.add_step_key(after)
    }

    /// Removes the key frame `id` of the steps video.
    pub(super) fn remove_step_key(&mut self, id: Uuid) -> bool {
        self.keep_steps_video_as_shown();
        self.document.remove_step_key(id)
    }

    /// Moves the key frame `id` of the steps video one place.
    pub(super) fn move_step_key(&mut self, id: Uuid, earlier: bool) -> bool {
        self.keep_steps_video_as_shown();
        self.document.move_step_key(id, earlier)
    }

    /// The video the mode shows, as its frames are drawn from it.
    pub(super) fn any_video_now(&self) -> AnyVideo {
        match self.video.kind {
            VideoKind::FlyThrough => AnyVideo::Fly(self.video_now()),
            VideoKind::Steps => {
                let video = self.steps_video_now();
                let shown = video.keys_shown(&self.document);
                AnyVideo::Steps(video, shown)
            }
        }
    }

    /// The key frame whose settings show: the selected one while the
    /// steps video has it, else the first.
    pub(super) fn step_key_selected(&self) -> Option<(usize, StepKey)> {
        let video = self.steps_video_now();
        let at = self
            .video
            .selected_key
            .and_then(|id| video.position(id))
            .unwrap_or(0);
        video.keys.get(at).cloned().map(|key| (at, key))
    }

    /// Shows the other kind of video. Each kind keeps its scene, so coming
    /// back to one prepares nothing again while the picture is the same.
    pub(super) fn set_video_kind(&mut self, kind: VideoKind) {
        if self.video.kind == kind {
            return;
        }
        self.pause_video();
        self.video.kind = kind;
        self.video.aiming = false;
        self.video.tour_asked = false;
        self.video.steps_plan_asked = false;
        self.video.typing = None;
        self.slider_entry = None;
        // What is shown and known is of the other kind's video.
        if let Some(old) = self.video.shown.take() {
            self.video.stale.extend(old.image);
        }
        self.video.last_ask = None;
        self.video.facts = None;
        self.video.film_refused = None;
        self.video.head = Head::Seconds(0.0);
        self.video.key = None;
        if self.video.selected_key.is_none() {
            self.video.selected_key = self.steps_video_now().keys.first().map(|key| key.id);
        }
        if self.video.open {
            self.follow_video();
        }
    }

    /// Changes the picture's steps video, which the document then keeps,
    /// and brings it inside its limits. A video that is playing stops.
    pub(super) fn edit_steps_video(&mut self, change: impl FnOnce(&mut StepsVideo)) {
        self.pause_video();
        let video = self.document.steps_video_or_start();
        change(video);
        *video = video.clone().within_limits();
    }

    /// Changes the selected key frame.
    pub(super) fn edit_step_key(&mut self, change: impl FnOnce(&mut StepKey)) {
        let Some((_, key)) = self.step_key_selected() else {
            return;
        };
        self.pause_video();
        self.change_step_key(key.id, change);
        // The preview shows the key frame that changed.
        self.video.head = Head::Stop(key.id);
    }

    /// Selects a key frame and shows the frame in which the video
    /// reaches it.
    pub(super) fn select_step_key(&mut self, id: Uuid) {
        self.pause_video();
        if self.video.selected_key != Some(id) {
            // A number being typed was for the key frame selected before.
            self.slider_entry = None;
            self.video.typing = None;
        }
        self.video.selected_key = Some(id);
        self.video.head = Head::Stop(id);
        self.ask_video_frame();
    }

    /// Selects the stop or the key frame `id` of the video that shows.
    pub(super) fn select_video_mark(&mut self, id: Uuid) {
        match self.video.kind {
            VideoKind::FlyThrough => self.select_video_stop(id),
            VideoKind::Steps => self.select_step_key(id),
        }
    }

    /// One of the selected key frame's sliders moved to `position`, from
    /// 0 to 1 along its range.
    pub(super) fn key_slider_moved(&mut self, index: usize, position: f32) {
        let Some((_, low, high)) = KEY_SLIDERS.get(index).copied() else {
            return;
        };
        let Some((_, key)) = self.step_key_selected() else {
            return;
        };
        // One drag on one key frame is one edit to undo.
        self.edit_continues(("video key", key.id, index));
        let value = (low + (high - low) * f64::from(position)) as f32;
        self.edit_step_key(|key| match index {
            0 => key.zoom = value,
            1 => key.travel = value,
            2 => key.hold = value,
            _ => key.before = value,
        });
        self.ask_video_frame();
    }

    /// The value one of the key frame's sliders shows.
    pub(super) fn key_slider_value(key: &StepKey, index: usize) -> f64 {
        f64::from(match index {
            0 => key.zoom,
            1 => key.travel,
            2 => key.hold,
            _ => key.before,
        })
    }

    /// Whether the selected key frame can follow what its step edits: the
    /// step is one input's or one layer's.
    pub(super) fn step_key_can_follow(&self) -> bool {
        self.step_key_selected()
            .is_some_and(|(_, key)| self.document.step_key_can_follow(key.shows))
    }

    /// What the selected key frame shows becomes the step after it, or
    /// the one before.
    pub(super) fn step_key_shows(&mut self, later: bool) {
        let Some((_, key)) = self.step_key_selected() else {
            return;
        };
        if let Some(shows) = self.document.step_key_shows_next(key.shows, later) {
            self.edit_step_key(|key| {
                key.shows = shows;
                if key.view == KeyView::Compare {
                    key.view = KeyView::Edited;
                }
                key.mask = false;
            });
        }
    }

    /// The key frames planned from the picture's steps as they are now,
    /// with the steps grouped as `detail` says, or as the video groups
    /// them now.
    pub(super) fn planned_step_keys(
        &self,
        detail: Option<StepDetail>,
        each_setting: Option<bool>,
    ) -> Vec<StepKey> {
        let detail = detail.unwrap_or_else(|| self.document.steps_detail());
        let each_setting = each_setting.unwrap_or_else(|| self.steps_video_now().each_setting);
        StepsVideo::planned_as(&self.document, detail, each_setting).keys
    }

    /// Replaces the steps video's key frames with the ones planned from
    /// the picture's steps as they are now, grouped as `detail` says, or
    /// as the video groups them now, and with a key frame for each changed
    /// setting as `each_setting` says, or as the video has it now. The
    /// video's other settings stay. Returns how many key frames it then
    /// has.
    pub(super) fn plan_steps_video(
        &mut self,
        detail: Option<StepDetail>,
        each_setting: Option<bool>,
    ) -> usize {
        let detail = detail.unwrap_or_else(|| self.document.steps_detail());
        let each_setting = each_setting.unwrap_or_else(|| self.steps_video_now().each_setting);
        self.pause_video();
        self.document.plan_steps_video(detail, each_setting);
        let keys = self.steps_video_now().keys;
        self.video.selected_key = keys.first().map(|key| key.id);
        self.video.head = Head::Seconds(0.0);
        self.video.steps_plan_asked = false;
        self.video.steps_plan_detail = None;
        self.video.steps_plan_each_setting = None;
        keys.len()
    }

    /// The stop whose settings show: the selected one while the video has
    /// it, else the first.
    pub(super) fn video_stop_selected(&self) -> Option<(usize, VideoStop)> {
        let video = self.video_now();
        let at = self
            .video
            .selected
            .and_then(|id| video.position(id))
            .unwrap_or(0);
        video.stops.get(at).cloned().map(|stop| (at, stop))
    }

    /// Opens the video mode over the picture, and starts preparing the
    /// scene when it is not ready.
    pub(super) fn open_video(&mut self) {
        if self.store_path().is_none() {
            self.say("Open a picture first.");
            return;
        }
        self.open_menu = None;
        self.setup_open = false;
        self.video.open = true;
        self.video.line.clear();
        if self.video.ffmpeg.is_none() {
            self.video.ffmpeg = Some(ffmpeg_program());
        }
        if self.video.selected.is_none() {
            self.video.selected = self.video_now().stops.first().map(|stop| stop.id);
        }
        if self.video.selected_key.is_none() {
            self.video.selected_key = self.steps_video_now().keys.first().map(|key| key.id);
        }
        self.follow_video();
    }

    /// Shows the picture again. A scene that is being prepared is
    /// stopped; one that is ready is kept for the next time.
    pub(super) fn close_video(&mut self) {
        self.pause_video();
        self.video.open = false;
        self.video.aiming = false;
        self.video.tour_asked = false;
        self.video.steps_plan_asked = false;
        self.video.typing = None;
        if let Some(run) = &self.video.preparing {
            run.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Changes the picture's video, which the document then keeps, and
    /// brings it inside its limits. A video that is playing stops.
    pub(super) fn edit_video(&mut self, change: impl FnOnce(&mut ParallaxVideo)) {
        self.pause_video();
        let video = self.document.video_or_start();
        change(video);
        *video = video.clone().within_limits();
    }

    /// Changes the selected stop.
    pub(super) fn edit_video_stop(&mut self, change: impl FnOnce(&mut VideoStop)) {
        let Some((_, stop)) = self.video_stop_selected() else {
            return;
        };
        self.pause_video();
        self.document.video_or_start();
        self.document.change_video_stop(stop.id, change);
        // The preview shows the stop that changed.
        self.video.head = Head::Stop(stop.id);
    }

    /// Selects a stop and shows the frame in which the camera reaches it.
    pub(super) fn select_video_stop(&mut self, id: Uuid) {
        self.pause_video();
        if self.video.selected != Some(id) {
            // A number being typed was for the stop selected before.
            self.slider_entry = None;
            self.video.typing = None;
        }
        self.video.selected = Some(id);
        self.video.head = Head::Stop(id);
        self.ask_video_frame();
    }

    /// One of the selected stop's sliders moved to `position`, from 0 to
    /// 1 along its range.
    pub(super) fn video_slider_moved(&mut self, index: usize, position: f32) {
        let Some((_, low, high)) = STOP_SLIDERS.get(index).copied() else {
            return;
        };
        let Some((_, stop)) = self.video_stop_selected() else {
            return;
        };
        // One drag on one stop is one edit to undo.
        self.edit_continues(("video stop", stop.id, index));
        let value = (low + (high - low) * f64::from(position)) as f32;
        self.edit_video_stop(|stop| match index {
            0 => stop.fly_in = value / 100.0,
            1 => stop.zoom = value,
            2 => stop.turn = value,
            3 => stop.travel = value,
            _ => stop.hold = value,
        });
        self.ask_video_frame();
    }

    /// The value one of the stop's sliders shows.
    pub(super) fn video_slider_value(stop: &VideoStop, index: usize) -> f64 {
        f64::from(match index {
            0 => stop.fly_in * 100.0,
            1 => stop.zoom,
            2 => stop.turn,
            3 => stop.travel,
            _ => stop.hold,
        })
    }

    /// Shows the frame at `seconds`.
    pub(super) fn show_video_at(&mut self, seconds: f64) {
        self.pause_video();
        let length = self.video_length();
        self.video.head = Head::Seconds(seconds.clamp(0.0, length));
        self.ask_video_frame();
    }

    /// Shows the frame `frames` after the one shown, or before it.
    pub(super) fn step_video(&mut self, frames: i64) {
        let fps = f64::from(self.any_video_now().fps().max(1));
        let now = self.video.shown.as_ref().map_or(0.0, |shown| shown.seconds);
        self.show_video_at(now + frames as f64 / fps);
    }

    /// The time the preview shows, in seconds.
    pub(super) fn video_seconds(&self) -> f64 {
        match (self.video.head, &self.video.shown) {
            (Head::Seconds(seconds), _) if !self.video.playing => seconds,
            (_, Some(shown)) => shown.seconds,
            (Head::Seconds(seconds), None) => seconds,
            (Head::Stop(_), None) => 0.0,
        }
    }

    /// What a film of the video knows: its length, its frames, and when
    /// it reaches each stop or key frame. `None` until the video has been
    /// filmed as it is now.
    pub(super) fn video_facts(&self) -> Option<&FilmFacts> {
        let facts = self.video.facts.as_ref()?;
        (facts.of == self.any_video_now()).then_some(facts)
    }

    /// The notes of the last film of this kind of video. While a changed
    /// video is filmed again these are the notes from before the change,
    /// so the notes under the timeline keep their height, and the
    /// timeline keeps its place under the pointer during a drag. Empty
    /// once a film was refused.
    pub(super) fn video_film_notes(&self) -> &[String] {
        match (&self.video.facts, &self.video.film_refused) {
            (Some(facts), None) => &facts.notes,
            _ => &[],
        }
    }

    /// The frame the video is written in, in pixels.
    pub(super) fn video_frame_size(&self) -> Option<(usize, usize)> {
        let picture = self.video.scene_now()?.scene.picture();
        Some(self.any_video_now().frame().size(picture))
    }

    /// The video's length in seconds: as filmed when that is known, else
    /// as its stops give it.
    pub(super) fn video_length(&self) -> f64 {
        self.video_facts()
            .map(|facts| facts.seconds)
            .filter(|seconds| *seconds > 0.0)
            .unwrap_or_else(|| f64::from(self.any_video_now().seconds()))
            .max(0.1)
    }

    /// Plays the video from the frame shown, or stops it.
    pub(super) fn toggle_video_play(&mut self) {
        if self.video.playing {
            self.pause_video();
            self.ask_video_frame();
            return;
        }
        let Some(prepared) = self.video.scene_now() else {
            return;
        };
        let (scene, scene_serial) = (prepared.scene.clone(), prepared.serial);
        let video = self.any_video_now();
        let from = self.video_seconds();
        self.video.asked += 1;
        self.video.last_ask = None;
        self.video.playing = true;
        self.video.played = Some(video.clone());
        self.video.aiming = false;
        let ask = Ask {
            serial: self.video.asked,
            scene,
            scene_serial,
            video,
            side: self.video_preview_side(),
            at: At::Play(from),
            aim: None,
            shows: self.video_shows(),
        };
        self.video.preview.ask(ask);
    }

    /// Stops a video that is playing at the frame it shows.
    pub(super) fn pause_video(&mut self) {
        if !self.video.playing {
            return;
        }
        self.video.playing = false;
        self.video.played = None;
        let seconds = self.video.shown.as_ref().map_or(0.0, |shown| shown.seconds);
        self.video.head = Head::Seconds(seconds);
    }

    /// What shows the preview's frames. The canvas does when it has a
    /// surface of its own, and it shows an HDR picture's frames with their
    /// highlights when it shows the picture's so. With
    /// `PSF_STUDIO_HDR_PREVIEW` set it is given them on any display, to
    /// try that path where the display is not HDR.
    fn video_shows(&self) -> Shows {
        if !self.canvas_has_surface() {
            return Shows::Window;
        }
        static ALWAYS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let always = *ALWAYS.get_or_init(|| std::env::var_os("PSF_STUDIO_HDR_PREVIEW").is_some());
        Shows::Canvas {
            wide: self.video.hdr_picture() && (always || self.canvas_shows_hdr()),
        }
    }

    /// Whether the canvas is laid out in the video mode's preview and
    /// shows its frames.
    pub(super) fn video_on_canvas(&self) -> bool {
        self.video.open
            && self
                .video
                .shown
                .as_ref()
                .is_some_and(|shown| shown.image.is_none())
    }

    /// Tells the canvas whether it shows the preview's frames or the
    /// picture.
    fn follow_video_canvas(&mut self) {
        let on = self.video_on_canvas();
        if on == self.video.on_canvas {
            return;
        }
        self.video.on_canvas = on;
        // The canvas keeps the frame it was handed last. The mode shows
        // it at once when it opens again on the same video, and the
        // preview's thread may have handed over a frame that the window
        // has not been told of yet.
        self.canvas.edit(|canvas| canvas.slide_shown = on);
    }

    /// The long side of the preview's frames: as many pixels as the
    /// preview has on screen, in steps, so a window being resized does
    /// not fit the camera again at every size.
    fn video_preview_side(&self) -> usize {
        let bounds = self.video.screen.get();
        let side =
            f32::from(bounds.size.width).max(f32::from(bounds.size.height)) * self.scale_factor;
        ((side / 320.0).ceil() as usize * 320).clamp(640, 1920)
    }

    /// Asks the preview thread for the frame the mode shows, when it has
    /// not been asked for already.
    pub(super) fn ask_video_frame(&mut self) {
        if !self.video.open || self.video.playing {
            return;
        }
        let Some(prepared) = self.video.scene_now() else {
            return;
        };
        let (scene, scene_serial) = (prepared.scene.clone(), prepared.serial);
        let video = self.any_video_now();
        let at = match self.video.head {
            Head::Seconds(seconds) => At::Seconds(seconds),
            Head::Stop(id) => match video.position(id) {
                Some(stop) => At::Stop(stop),
                None => At::Seconds(0.0),
            },
        };
        let side = self.video_preview_side();
        let shows = self.video_shows();
        let wanted = (scene_serial, video.clone(), at, side, shows);
        if self.video.last_ask.as_ref() == Some(&wanted) {
            return;
        }
        self.video.last_ask = Some(wanted);
        self.video.asked += 1;
        let ask = Ask {
            serial: self.video.asked,
            scene,
            scene_serial,
            video,
            side,
            at,
            aim: None,
            shows,
        };
        self.video.preview.ask(ask);
    }

    /// Asks which pixel of the document the frame shown has at `at`, a
    /// place as shares of the frame's width and height. The answer
    /// becomes where the selected stop or key frame looks.
    pub(super) fn aim_video_stop(&mut self, at: [f64; 2]) {
        self.pause_video();
        let Some(prepared) = self.video.scene_now() else {
            return;
        };
        let (scene, scene_serial) = (prepared.scene.clone(), prepared.serial);
        let seconds = self.video.shown.as_ref().map_or(0.0, |shown| shown.seconds);
        self.video.asked += 1;
        self.video.last_ask = None;
        let ask = Ask {
            serial: self.video.asked,
            scene,
            scene_serial,
            video: self.any_video_now(),
            side: self.video_preview_side(),
            at: At::Seconds(seconds),
            aim: Some(at),
            shows: self.video_shows(),
        };
        self.video.preview.ask(ask);
    }

    /// What preparing a scene of the open picture needs.
    fn video_scene_inputs(&self) -> Result<SceneInputs, String> {
        let store = self
            .store_path()
            .map(Path::to_path_buf)
            .ok_or("Open a picture first.")?;
        Ok(SceneInputs {
            document: self.document.clone(),
            store,
            files: self.layer_files_folder(),
            objects: super::settings::object_source(),
            object_distances: super::settings::object_distance_source(),
            star_distances: super::settings::star_distance_source(),
        })
    }

    /// Starts preparing the scene of the picture as it is now. A
    /// fly-through is not prepared while a catalog of distances is
    /// missing: the reason says which to install.
    fn prepare_video_scene(&mut self, key: SceneKey) {
        if key.kind == VideoKind::FlyThrough {
            let missing = self.distance_catalogs_missing();
            if !missing.is_empty() {
                self.video.refused = Some((key, distances_needed(&missing)));
                return;
            }
        }
        let inputs = match self.video_scene_inputs() {
            Ok(inputs) => inputs,
            Err(why) => {
                self.video.refused = Some((key, why));
                return;
            }
        };
        let run = Arc::new(Preparing {
            key,
            stop: AtomicBool::new(false),
            rendered: AtomicU32::new(0),
            done: Mutex::new(None),
            started: Instant::now(),
        });
        self.video.preparing = Some(run.clone());
        // A steps scene of the same picture keeps the pictures it drew.
        let reuse = self
            .video
            .kept
            .iter()
            .find(|prepared| {
                prepared.key.kind == VideoKind::Steps
                    && run.key.kind == VideoKind::Steps
                    && prepared.key.picture == run.key.picture
                    && prepared.key.pixels == run.key.pixels
            })
            .map(|prepared| prepared.scene.clone());
        let tick = self.canvas.read(|shared| shared.tick_wake.clone());
        std::thread::spawn(move || {
            let (stopping, telling) = (run.clone(), run.clone());
            let stopped = move || stopping.stop.load(Ordering::Relaxed);
            let told = move |share: f32| {
                telling
                    .rendered
                    .store((share * 1000.0) as u32, Ordering::Relaxed);
            };
            let scene = match run.key.kind {
                VideoKind::FlyThrough => inputs
                    .prepare(LEAST_SIDE, stopped, told)
                    .map(|scene| AnyScene::Fly(Box::new(scene))),
                VideoKind::Steps => inputs
                    .prepare_steps(reuse.as_deref(), stopped, told)
                    .map(AnyScene::Steps),
            };
            *run.done.lock().expect("video scene") = Some(scene);
            tick.wake();
        });
    }

    /// Forgets every fly-through scene, and stops one being prepared: a
    /// catalog of distances changed, so the stars and nebulae are placed
    /// again the next time the fly-through shows.
    pub(super) fn forget_fly_through_scenes(&mut self) {
        self.video
            .kept
            .retain(|prepared| prepared.key.kind != VideoKind::FlyThrough);
        if let Some(run) = &self.video.preparing
            && run.key.kind == VideoKind::FlyThrough
        {
            run.stop.store(true, Ordering::Relaxed);
        }
        if self
            .video
            .refused
            .as_ref()
            .is_some_and(|(key, _)| key.kind == VideoKind::FlyThrough)
        {
            self.video.refused = None;
        }
    }

    /// Prepares the scene again, as the button of a refusal asks.
    pub(super) fn prepare_video_again(&mut self) {
        self.video.refused = None;
        self.follow_video();
    }

    /// Follows the video mode, then tells the canvas whether it shows
    /// the preview's frames.
    pub(super) fn follow_video(&mut self) {
        self.follow_video_mode();
        self.follow_video_canvas();
    }

    /// Takes in what the video's threads have done, and keeps the scene
    /// and the frame shown current while the mode is open.
    fn follow_video_mode(&mut self) {
        // The mode is of one picture: another picture closes it.
        let picture = self.picture_id();
        if self.video.picture.as_ref() != Some(&picture) {
            if self.video.picture.is_some() {
                self.close_video();
                self.video.selected = None;
                self.video.selected_key = None;
                if let Some(old) = self.video.shown.take() {
                    self.video.stale.extend(old.image);
                }
                // The other picture's scenes are of no use here.
                self.video.kept.clear();
                self.video.refused = None;
                self.video.last_ask = None;
                self.video.facts = None;
                self.video.head = Head::Seconds(0.0);
                self.video.seen = 0;
                self.video.key = None;
            }
            self.video.picture = Some(picture.clone());
        }
        self.follow_video_scene();
        self.follow_video_export();
        if !self.video.open {
            return;
        }
        // The pixels are hashed when the saved document changes.
        let seen = hashed(self.saved_document());
        if seen != self.video.seen || self.video.key.is_none() {
            self.video.seen = seen;
            let pixels = hashed(&pixel_document(&self.document).to_string());
            let kind = self.video.kind;
            let shows = match kind {
                VideoKind::FlyThrough => 0,
                VideoKind::Steps => {
                    let pictures = self
                        .steps_video_now()
                        .keys_shown(&self.document)
                        .all_pictures();
                    // A scene that holds every picture the key frames
                    // show is still the one to use, whatever more it
                    // holds.
                    self.video
                        .kept
                        .iter()
                        .find(|prepared| {
                            prepared.key.picture == picture
                                && prepared.key.pixels == pixels
                                && matches!(prepared.scene.as_ref(),
                                    AnyScene::Steps(scene) if scene.holds(&pictures))
                        })
                        .map_or_else(|| pictures_hashed(&pictures), |held| held.key.shows)
                }
            };
            self.video.key = Some(SceneKey {
                picture,
                pixels,
                kind,
                shows,
            });
        }
        let key = self.video.key.clone().expect("the key was made above");
        if self.video.scene_now().is_none() && self.video.refusal().is_none() {
            match &self.video.preparing {
                // A scene of the picture as it was is of no use.
                Some(run) if run.key != key => run.stop.store(true, Ordering::Relaxed),
                Some(_) => {}
                None => self.prepare_video_scene(key),
            }
        }
        // A change to the video ends the playing of the video as it was.
        if self.video.playing && self.video.played.as_ref() != Some(&self.any_video_now()) {
            self.pause_video();
        }
        self.follow_video_frames();
        self.ask_video_frame();
    }

    fn follow_video_scene(&mut self) {
        let Some(run) = self.video.preparing.clone() else {
            return;
        };
        let Some(done) = run.done.lock().expect("video scene").take() else {
            return;
        };
        self.video.preparing = None;
        if run.stop.load(Ordering::Relaxed) {
            return;
        }
        match done {
            Ok(scene) => {
                self.video.scenes += 1;
                // One scene of each kind is kept.
                self.video
                    .kept
                    .retain(|prepared| prepared.key.kind != run.key.kind);
                self.video.kept.push(Prepared {
                    key: run.key.clone(),
                    serial: self.video.scenes,
                    scene: Arc::new(scene),
                });
                self.video.refused = None;
            }
            Err(why) => self.video.refused = Some((run.key.clone(), why)),
        }
    }

    fn follow_video_frames(&mut self) {
        let Some(reply) = self.video.preview.take() else {
            return;
        };
        self.video.answered = self.video.answered.max(reply.serial);
        match reply.drawn {
            Ok(drawn) => {
                if let Some(old) = self.video.shown.replace(Shown {
                    image: drawn.image,
                    size: drawn.size,
                    hdr: drawn.hdr,
                    seconds: drawn.seconds,
                    frame: drawn.frame,
                }) {
                    self.video.stale.extend(old.image);
                }
                self.video.facts = Some(drawn.facts);
                self.video.film_refused = None;
            }
            Err(why) => self.video.film_refused = Some(why),
        }
        if reply.ended && self.video.playing {
            self.pause_video();
        }
        if let Some(aim) = reply.aimed
            && self.video.aiming
        {
            self.video.aiming = false;
            match self.video.kind {
                VideoKind::FlyThrough => self.edit_video_stop(|stop| {
                    stop.aim = Some(aim);
                    // The place is on the picture, at the distance of
                    // whatever the picture shows there.
                    stop.depth_pc = None;
                }),
                VideoKind::Steps => self.edit_step_key(|key| key.aim = Some(aim)),
            }
        }
    }

    /// Whether the mode is still working toward what it shows.
    pub(super) fn video_busy(&self) -> Vec<String> {
        let mut busy = Vec::new();
        if self.video.preparing.is_some() && self.video.open {
            busy.push("preparing the video's scene".to_string());
        }
        if self.video.open
            && !self.video.playing
            && self.video.scene_ready()
            && self.video.answered < self.video.asked
        {
            busy.push("drawing a video frame".to_string());
        }
        if self.video.writing.is_some() {
            busy.push("writing the video".to_string());
        }
        busy
    }

    /// Replaces the stops with a tour: of `places` when given, else of
    /// the catalog's objects on the picture, `objects` of them or every
    /// one worth a visit.
    pub(super) fn plan_video_tour(
        &mut self,
        objects: Option<usize>,
        places: Option<&[TourPlace]>,
        pace: TourPace,
    ) -> Result<usize, String> {
        let prepared = self
            .video
            .scene_now()
            .ok_or("The video's scene is not ready yet.")?;
        let AnyScene::Fly(scene) = prepared.scene.as_ref() else {
            return Err("A tour is planned for the fly-through video.".to_string());
        };
        let video = self.video_now();
        let stops = match places {
            Some(places) => scene.planned_tour_of(&video, places, pace),
            None => scene.planned_tour(&video, objects, pace),
        }
        .map_err(|why| format!("No tour could be planned: {why}"))?;
        let count = stops.len();
        if count < 2 {
            return Err(match places {
                Some(_) => "No tour could be planned: the camera can visit none of the places given.",
                None => "No tour could be planned: the catalog has no object on this picture that the camera can visit.",
            }
            .to_string());
        }
        let first = stops.first().map(|stop| stop.id);
        self.pause_video();
        self.document.set_video_stops(stops);
        // A tour says what it visits.
        self.document.video_or_start().titles = true;
        self.video.selected = first;
        self.video.head = Head::Seconds(0.0);
        self.video.tour_asked = false;
        Ok(count)
    }

    /// Plans a tour as a control request asks: of `places`, or of the
    /// catalog's `objects`, at the pace `hold` and `motion` give. Answers
    /// with the video.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_plan_video_tour(&mut self, params: &Value) -> Result<Value, String> {
        let objects = params["objects"].as_u64().map(|count| count as usize);
        let places = match &params["places"] {
            Value::Null => None,
            given => Some(tour_places(given)?),
        };
        let pace = TourPace {
            hold: params["hold"].as_f64().map(|seconds| seconds as f32),
            motion: params["motion"].as_f64().map(|motion| motion as f32),
        };
        self.plan_video_tour(objects, places.as_deref(), pace)?;
        self.follow_video();
        Ok(self.control_video())
    }

    /// The parts of the picture worth a closer view, for the control
    /// socket: where its detail is, where the steps of the key frame
    /// `key` change it most, and the catalog's objects on it. `zoom` is
    /// the zoom a part's size is for, and `count` how many parts of each
    /// kind to give. The scene that shows must be ready.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_video_interest(&mut self, params: &Value) -> Result<Value, String> {
        let zoom = params["zoom"].as_f64().unwrap_or(3.0).clamp(1.0, 16.0) as f32;
        let count = params["count"].as_u64().unwrap_or(6).clamp(1, 24) as usize;
        let part = |part: &Part| {
            json!({
                "x": part.at[0].round(),
                "y": part.at[1].round(),
                "width": part.size[0].round(),
                "height": part.size[1].round(),
                "score": (f64::from(part.score) * 100.0).round() / 100.0,
            })
        };
        let prepared = self.video.scene_now().ok_or(
            "The video's scene is not ready yet. Open the video, wait until Studio is idle, and ask again.",
        )?;
        let mut answer = match prepared.scene.as_ref() {
            AnyScene::Fly(scene) => {
                // What Seiza's planner would visit, in its order.
                let tour = scene
                    .planned_tour(&self.video_now(), None, TourPace::default())
                    .unwrap_or_default();
                let visits: Vec<Value> = tour
                    .iter()
                    .filter_map(|stop| {
                        let (title, aim) = (stop.title.as_ref()?, stop.aim?);
                        Some(json!({ "name": title, "x": aim[0], "y": aim[1] }))
                    })
                    .collect();
                json!({
                    "measured_on": "the picture without its stars",
                    "detail": scene.detailed_parts(zoom, count).iter().map(part).collect::<Vec<_>>(),
                    "tour_objects": visits,
                })
            }
            AnyScene::Steps(scene) => {
                let video = self.steps_video_now();
                let mut answer = json!({
                    "measured_on": "the finished picture",
                    "detail": scene.detailed_parts(zoom, count).iter().map(part).collect::<Vec<_>>(),
                });
                if !params["key"].is_null() {
                    let at = match &params["key"] {
                        Value::String(id) => {
                            Uuid::parse_str(id).ok().and_then(|id| video.position(id))
                        }
                        other => other
                            .as_u64()
                            .and_then(|place| (place as usize).checked_sub(1))
                            .filter(|at| *at < video.keys.len()),
                    }
                    .ok_or("`key` is the id of a key frame, or its place counted from 1")?;
                    let shown = video.keys_shown(&self.document);
                    let parts = shown.compared[at].as_ref().and_then(|before| {
                        scene.changed_parts(before, &shown.pictures[at], zoom, count)
                    });
                    answer["key"] = json!({
                        "id": video.keys[at].id,
                        "name": video.key_name(&self.document, at),
                        "change": self.step_key_measures(&video)[at].map(|measure| measure.change),
                        // Null for the stacked and the finished picture,
                        // which have no steps of their own.
                        "changes_most": parts.map(|parts| parts.iter().map(part).collect::<Vec<_>>()),
                    });
                }
                answer
            }
        };
        answer["zoom"] = json!(zoom);
        // The catalog's objects on the picture, when the picture is
        // plate solved and the object catalog is installed.
        match self.control_objects() {
            Ok(objects) => answer["objects"] = objects,
            Err(why) => answer["objects_missing"] = json!(why),
        }
        Ok(answer)
    }

    /// Why a video cannot be exported now, if it cannot.
    fn video_export_ready(&self) -> Result<(), String> {
        if self.video.writing.is_some() {
            return Err("A video is being written.".to_string());
        }
        if !self.video.scene_ready() {
            return Err("The video's scene is not ready yet.".to_string());
        }
        Ok(())
    }

    /// Writes the video to `file` on a thread. The frame of a 4K video
    /// needs a larger scene than the preview's, which is made first.
    pub(super) fn start_video_export(&mut self, file: VideoFile) -> Result<(), String> {
        self.video_export_ready()?;
        let prepared = self
            .video
            .scene_now()
            .ok_or("The video's scene is not ready yet.")?;
        let scene = prepared.scene.clone();
        // Refused before a larger scene is prepared for it.
        if scene.hdr_peak().is_none() && file.format() == Some(VideoFormat::Hdr) {
            return Err(NOT_AN_HDR_PICTURE.to_string());
        }
        let AnyScene::Fly(fly) = scene.as_ref() else {
            return self.start_steps_export(file);
        };
        let video = self.video_now();
        let side = source_side(video.frame.size(fly.picture));
        let inputs = if side > fly.side {
            Some(self.video_scene_inputs()?)
        } else {
            None
        };
        let run = Arc::new(Writing {
            picture: self.picture_id(),
            file: file.clone(),
            stop: AtomicBool::new(false),
            rendered: AtomicU32::new(0),
            filming: AtomicBool::new(inputs.is_none()),
            rendering: Mutex::new(None),
            frame: AtomicUsize::new(0),
            frames: AtomicUsize::new(0),
            done: Mutex::new(None),
            started: Instant::now(),
        });
        self.video.writing = Some(run.clone());
        self.video.line.clear();
        let tick = self.canvas.read(|shared| shared.tick_wake.clone());
        std::thread::spawn(move || {
            let stopped = {
                let run = run.clone();
                move || run.stop.load(Ordering::Relaxed)
            };
            let written = (|| {
                let scene = match inputs {
                    Some(inputs) => {
                        let telling = run.clone();
                        let larger = inputs.prepare(side, stopped.clone(), move |share| {
                            telling
                                .rendered
                                .store((share * 1000.0) as u32, Ordering::Relaxed);
                        })?;
                        run.filming.store(true, Ordering::Relaxed);
                        Arc::new(AnyScene::Fly(Box::new(larger)))
                    }
                    None => scene,
                };
                let AnyScene::Fly(scene) = scene.as_ref() else {
                    return Err(OTHER_KIND.to_string());
                };
                let film = scene.film(&video, FilmSize::Whole, &stopped)?;
                run.frames.store(film.frames(), Ordering::Relaxed);
                let started = Instant::now();
                film.write(
                    &file,
                    &mut |done, total| {
                        run.frame.store(done, Ordering::Relaxed);
                        run.frames.store(total, Ordering::Relaxed);
                        tick.wake();
                    },
                    &stopped,
                )?;
                if super::timing() {
                    eprintln!(
                        "video: {} frames in {:.1} s",
                        film.frames(),
                        started.elapsed().as_secs_f64()
                    );
                }
                Ok(facts_of(
                    &AnyFilm::Fly(Box::new(film)),
                    &AnyVideo::Fly(video),
                ))
            })();
            *run.done.lock().expect("video export") = Some(written);
            tick.wake();
        });
        Ok(())
    }

    /// Writes the steps video to `file` on a thread. Each picture is
    /// rendered at the video's size when the video reaches it.
    fn start_steps_export(&mut self, file: VideoFile) -> Result<(), String> {
        let inputs = self.video_scene_inputs()?;
        let any = self.any_video_now();
        let AnyVideo::Steps(video, _) = &any else {
            return Err(OTHER_KIND.to_string());
        };
        let video = video.clone();
        let run = Arc::new(Writing {
            picture: self.picture_id(),
            file: file.clone(),
            stop: AtomicBool::new(false),
            rendered: AtomicU32::new(0),
            filming: AtomicBool::new(true),
            rendering: Mutex::new(None),
            frame: AtomicUsize::new(0),
            frames: AtomicUsize::new(0),
            done: Mutex::new(None),
            started: Instant::now(),
        });
        self.video.writing = Some(run.clone());
        self.video.line.clear();
        let tick = self.canvas.read(|shared| shared.tick_wake.clone());
        std::thread::spawn(move || {
            let stopped = {
                let run = run.clone();
                move || run.stop.load(Ordering::Relaxed)
            };
            let started = Instant::now();
            let written = inputs.write_steps(&video, &file, stopped, &mut |progress| {
                let mut rendering = run.rendering.lock().expect("video export");
                match progress {
                    StepsProgress::Picture { name, number, of } => {
                        *rendering = Some((name.to_string(), number, of));
                    }
                    StepsProgress::Frame { done, total } => {
                        *rendering = None;
                        run.frame.store(done, Ordering::Relaxed);
                        run.frames.store(total, Ordering::Relaxed);
                    }
                }
                drop(rendering);
                tick.wake();
            });
            let written = written.map(|written| {
                if super::timing() {
                    eprintln!(
                        "steps video: {} frames in {:.1} s",
                        written.frames,
                        started.elapsed().as_secs_f64()
                    );
                }
                let fps = video.fps.max(1);
                FilmFacts {
                    seconds: written.frames as f64 / f64::from(fps),
                    frames: written.frames,
                    fps,
                    size: written.size,
                    stop_times: video.key_times(),
                    notes: written
                        .warnings
                        .into_iter()
                        .chain(
                            written
                                .not_drawn
                                .into_iter()
                                .map(|what| format!("Not in the video: {what}")),
                        )
                        .collect(),
                    of: any,
                }
            });
            *run.done.lock().expect("video export") = Some(written);
            tick.wake();
        });
        Ok(())
    }

    /// Stops the export under way. Seiza removes the unfinished file.
    pub(super) fn stop_video_export(&mut self) -> bool {
        match &self.video.writing {
            Some(run) => {
                run.stop.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    fn follow_video_export(&mut self) {
        let Some(run) = self.video.writing.clone() else {
            return;
        };
        let Some(done) = run.done.lock().expect("video export").take() else {
            return;
        };
        self.video.writing = None;
        let place = match &run.file {
            VideoFile::Ffmpeg { file, .. } | VideoFile::Computer { file, .. } => {
                file.display().to_string()
            }
            VideoFile::Frames { folder } => folder.display().to_string(),
        };
        let line = match done {
            // A video that was written whole before the stop was heard is
            // saved.
            Err(_) if run.stop.load(Ordering::Relaxed) => match run.file.format() {
                Some(_) => "Stopped. No video was saved.".to_string(),
                None => format!("Stopped. The frames written before that are in {place}."),
            },
            done => match done {
                Ok(facts) => {
                    let saved = match run.file.format() {
                        Some(format) => format!(
                            "Saved {place}: {}, {}, {} × {} at {} frames a second, in {:.0} s with {}.",
                            format.name(),
                            clock(facts.seconds),
                            facts.size.0,
                            facts.size.1,
                            facts.fps,
                            run.started.elapsed().as_secs_f64(),
                            match &run.file {
                                VideoFile::Ffmpeg { .. } => VideoEncoder::Ffmpeg.name(),
                                _ => VideoEncoder::Computer.name(),
                            }
                        ),
                        None => format!(
                            "Saved {} frames in {place}, {} × {}, for {} frames a second.",
                            facts.frames, facts.size.0, facts.size.1, facts.fps
                        ),
                    };
                    // What a steps video could not draw is said with it.
                    match &facts.of {
                        AnyVideo::Steps(..) if !facts.notes.is_empty() => {
                            format!("{saved} {}", facts.notes.join(" "))
                        }
                        _ => saved,
                    }
                }
                Err(why) => format!("The video could not be saved: {why}"),
            },
        };
        self.say(&line);
        // The Export section shows how the open picture's export ended.
        if run.picture == self.picture_id() {
            self.video.line = line;
        }
    }

    /// The file a video of the open picture is offered to be saved as.
    pub(super) fn video_file_name(&self) -> String {
        match self.video.kind {
            VideoKind::FlyThrough => format!("{}.mp4", file_name(&self.document.name)),
            VideoKind::Steps => format!("{} steps.mp4", file_name(&self.document.name)),
        }
    }

    /// The folder the picture's frames go in, inside `folder`.
    pub(super) fn video_frames_folder(&self, folder: &Path) -> PathBuf {
        match self.video.kind {
            VideoKind::FlyThrough => {
                folder.join(format!("{} frames", file_name(&self.document.name)))
            }
            VideoKind::Steps => {
                folder.join(format!("{} steps frames", file_name(&self.document.name)))
            }
        }
    }

    /// The format a video file is exported in: the one chosen, or H.264
    /// when HDR was chosen and the picture is no longer HDR.
    pub(super) fn video_format(&self) -> VideoFormat {
        let hdr_picture = self.video.hdr_picture();
        match self.video.format {
            VideoFormat::Hdr if !hdr_picture => VideoFormat::H264,
            format => format,
        }
    }

    /// A video file at `path` in `format`, written by `encoder`, or
    /// without one by the encoder chosen in the export panel. With none
    /// chosen there either, the computer's own encoder writes the file
    /// when it can, else ffmpeg.
    pub(super) fn video_file(
        &mut self,
        path: PathBuf,
        format: VideoFormat,
        encoder: Option<VideoEncoder>,
    ) -> Result<VideoFile, String> {
        if self.video.ffmpeg.is_none() {
            self.video.ffmpeg = Some(ffmpeg_program());
        }
        // A name without an extension is an MP4's.
        let file = if path.extension().is_some() {
            path
        } else {
            path.with_extension("mp4")
        };
        let program = self.video.ffmpeg.clone().flatten();
        let has_computer = computer_encoder().is_some();
        match encoder {
            Some(VideoEncoder::Ffmpeg) if program.is_none() => {
                return Err("ffmpeg was not found on this computer.".to_string());
            }
            Some(VideoEncoder::Computer) if !has_computer => {
                return Err(
                    "PSF Studio can use no encoder of this computer's own: a video file needs ffmpeg here."
                        .to_string(),
                );
            }
            _ => {}
        }
        let used = encoder_for_file(
            encoder.or(self.video.encoder),
            program.is_some(),
            has_computer,
            || computer_can_write(&file, format).is_ok(),
        );
        match (used, program) {
            (Some(VideoEncoder::Ffmpeg), Some(program)) => Ok(VideoFile::Ffmpeg {
                program,
                file,
                format,
            }),
            (Some(VideoEncoder::Computer), _) => Ok(VideoFile::Computer { file, format }),
            _ => Err(NO_ENCODER.to_string()),
        }
    }

    /// The video and what is known of it, for the control socket.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_video(&self) -> Value {
        let video = self.video_now();
        let scene = if let Some(why) = self.video.refusal() {
            json!({ "state": "refused", "why": why })
        } else if let Some((share, elapsed)) = self.video.preparing() {
            json!({ "state": "preparing", "rendered": share, "seconds": elapsed.as_secs_f32() })
        } else if let Some((pictures, not_drawn)) = self.video.steps_scene_facts() {
            json!({
                "state": "ready",
                "pictures": pictures,
                "hdr": self.video.hdr_picture(),
                "not_drawn": not_drawn,
            })
        } else if let Some(facts) = self.video.scene_facts() {
            json!({
                "state": "ready",
                "main_nebula_pc": facts.nebula_pc,
                "main_nebula_basis": facts.basis,
                "stars_at_their_distance": facts.stars,
                "stars_with_measured_distance": facts.measured,
                "depth_planes": facts.planes.iter().map(|(name, parsecs)| json!({
                    "name": name, "distance_pc": parsecs,
                })).collect::<Vec<_>>(),
                "hdr": facts.hdr_peak.is_some(),
                "hdr_peak": facts.hdr_peak,
                "warnings": facts.warnings,
                "not_drawn": facts.not_drawn,
            })
        } else {
            json!({ "state": "not_prepared" })
        };
        let times = self.video_facts().map(|facts| &facts.stop_times);
        // The stops' times are known while the fly-through shows, and the
        // key frames' while the steps video does.
        let (stop_times, key_times) = match self.video.kind {
            VideoKind::FlyThrough => (times, None),
            VideoKind::Steps => (None, times),
        };
        let times = stop_times;
        let steps = self.steps_video_now();
        let planned_times = steps.key_times();
        let shown = steps.keys_shown(&self.document);
        let measures = self.step_key_measures(&steps);
        let keys: Vec<Value> = steps
            .keys
            .iter()
            .enumerate()
            .map(|(at, key)| {
                let (arrives, leaves) = key_times
                    .and_then(|times| times.get(at))
                    .or(planned_times.get(at))
                    .copied()
                    .unwrap_or_default();
                json!({
                    "id": key.id,
                    "name": steps.key_name(&self.document, at),
                    "shows": match key.shows {
                        ShownUpTo::Stacks => json!("stacks"),
                        ShownUpTo::Finished => json!("finished"),
                        ShownUpTo::Step(step) => json!(step),
                    },
                    "shows_name": steps.shown_name(&self.document, at),
                    "view": key.view.key(),
                    "mask": key.mask,
                    "can_compare": self.document.can_compare(key.shows),
                    "can_show_mask": self.document.step_key_mask(key.shows).is_some(),
                    // What the key frame follows: one input or one layer,
                    // as the canvas shows it. Null is the whole picture.
                    "follows": self
                        .document
                        .step_key_place(key)
                        .map(|place| place.name(&self.document)),
                    "title": key.title,
                    // How many of the changes to its steps' settings the
                    // key frame's picture has. Null is all of them.
                    "settings_made": key.settings_made,
                    // The changes a key frame of these steps can make, in
                    // order: `settings_made` counts into this list.
                    "setting_changes": self
                        .document
                        .step_key_setting_changes(key)
                        .iter()
                        .map(|change| json!({
                            "label": change.label,
                            "from": change.from.text(),
                            "to": change.to.text(),
                        }))
                        .collect::<Vec<_>>(),
                    // The settings the video lists here.
                    "settings": shown
                        .settings
                        .get(at)
                        .into_iter()
                        .flatten()
                        .map(|line| json!({
                            "label": line.label,
                            "value": line.value_at(1.0).text(),
                            "started": line.from.text(),
                            "state": match line.state {
                                SettingState::AsStarted => "as_started",
                                SettingState::Changed => "changed",
                                SettingState::Changing => "changing",
                                SettingState::NotYet => "not_yet",
                            },
                        }))
                        .collect::<Vec<_>>(),
                    "aim": key.aim,
                    // How much the key frame's steps change its picture:
                    // the mean of how far its red, green and blue move,
                    // from 0 to 1. Null until the scene's pictures are
                    // drawn.
                    "change": measures.get(at).copied().flatten().map(|measure| measure.change),
                    "zoom": key.zoom,
                    "travel": key.travel,
                    "hold": key.hold,
                    // Seconds the key frame first shows the picture
                    // before its steps, and what that picture is of.
                    "before": key.before_seconds(),
                    "before_shows": shown.befores.get(at).cloned().flatten().map(|picture| {
                        let (picture, unstretched) = match picture {
                            KeyPicture::Unstretched(picture) => (*picture, true),
                            picture => (picture, false),
                        };
                        // The same view with a setting as it started.
                        let (picture, earlier_setting) = match picture {
                            KeyPicture::SettingsMade { picture, .. } => (*picture, true),
                            picture => (picture, false),
                        };
                        let name = match picture {
                            KeyPicture::Comparison(_) => "Comparison".into(),
                            KeyPicture::Stars { layer, .. } => {
                                Place::Layer { layer, alone: true }.name(&self.document)
                            }
                            KeyPicture::Place(place) => place.name(&self.document),
                            KeyPicture::Whole(ShownUpTo::Step(step)) => self
                                .document
                                .step_points()
                                .iter()
                                .find(|point| point.steps.contains(&step))
                                .map_or_else(String::new, |point| {
                                    format!("The picture up to {}", point.name)
                                }),
                            KeyPicture::Whole(_)
                            | KeyPicture::Unstretched(_)
                            | KeyPicture::SettingsMade { .. } => {
                                crate::studio_model::STACKS_NAME.to_string()
                            }
                        };
                        match (unstretched, earlier_setting) {
                            (true, _) => format!("{name}, without the automatic stretch"),
                            (false, true) => format!("{name}, before this setting changed"),
                            (false, false) => name,
                        }
                    }),
                    "arrives": arrives,
                    "shown_from": arrives + f64::from(key.until_shown()),
                    "leaves": leaves,
                })
            })
            .collect();
        let points: Vec<Value> = self
            .document
            .video_points()
            .iter()
            .map(|point| {
                json!({
                    "step": point.last(),
                    "can_compare": self.document.can_compare(ShownUpTo::Step(point.last())),
                    "can_show_mask": self.document.step_key_mask(ShownUpTo::Step(point.last())).is_some(),
                    "name": point.name,
                    "steps": point.steps,
                })
            })
            .collect();
        let stops: Vec<Value> = video
            .stops
            .iter()
            .enumerate()
            .map(|(at, stop)| {
                json!({
                    "id": stop.id,
                    "name": video.stop_name(at),
                    "title": stop.title,
                    "aim": stop.aim,
                    "depth_pc": stop.depth_pc,
                    "fly_in": stop.fly_in,
                    "zoom": stop.zoom,
                    "turn": stop.turn,
                    "travel": stop.travel,
                    "hold": stop.hold,
                    "arrives": times.and_then(|times| times.get(at)).map(|(arrive, _)| arrive),
                    "leaves": times.and_then(|times| times.get(at)).map(|(_, leave)| leave),
                })
            })
            .collect();
        json!({
            "open": self.video.open,
            "kind": self.video.kind.key(),
            "steps": {
                "kept_in_document": self.document.steps_video.is_some(),
                "frame": steps.frame.key(),
                "fps": steps.fps,
                "change": steps.change.key(),
                // How the steps are grouped into `points`.
                "detail": steps.detail.key(),
                "titles": steps.titles,
                // Which settings of a key frame's steps the video lists,
                // and whether planning gives each changed setting a key
                // frame.
                "settings": steps.settings.key(),
                "each_setting": steps.each_setting,
                "watermark": steps.watermark,
                "seconds": steps.seconds(),
                "keys": keys,
                "selected": self.step_key_selected().map(|(_, key)| key.id),
                "points": points,
            },
            "kept_in_document": self.document.video.is_some(),
            "scene": scene,
            "frame": video.frame.key(),
            "frame_size": self.video_frame_size(),
            "fps": video.fps,
            "looped": video.looped,
            "titles": video.titles,
            "labels": video.labels,
            "fine": video.fine,
            "watermark": video.watermark,
            "seconds": self.video_length(),
            "stops": stops,
            "selected": self.video_stop_selected().map(|(_, stop)| stop.id),
            "shown_seconds": self.video.shown.as_ref().map(|shown| shown.seconds),
            "playing": self.video.playing,
            // What shows the preview's frame: the canvas or the window,
            // and whether with an HDR picture's highlights.
            "preview": self.video.shown.as_ref().map(|shown| json!({
                "frame": shown.frame,
                "size": [shown.size.0, shown.size.1],
                "shown_by": if shown.image.is_none() { "canvas" } else { "window" },
                "hdr": shown.hdr,
            })),
            "notes": self.video_facts().map(|facts| facts.notes.clone()),
            "camera_refused": self.video.film_refused,
            "ffmpeg": self.video.has_ffmpeg(),
            "computer_encoder": computer_encoder(),
            "encoder": self.video.encoder_used().map(VideoEncoder::key),
            "export": match self.video.writing() {
                Some((WritingNow::Frames(frame, frames), _)) => json!({
                    "writing": true, "frame": frame, "frames": frames,
                }),
                Some((WritingNow::Scene(share), _)) => json!({
                    "writing": true, "scene_rendered": share,
                }),
                Some((WritingNow::Picture(name, number, of), _)) => json!({
                    "writing": true, "rendering": name, "picture": number, "pictures": of,
                }),
                None => json!({ "writing": false, "last": self.video.line }),
            },
        })
    }

    /// Changes the video's settings and stops, for the control socket.
    /// Each setting given is changed; `stops`, when given, replaces the
    /// list, and a stop that gives the id of one there keeps what it does
    /// not give.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_set_video(&mut self, params: &Value) -> Result<Value, String> {
        if let Some(key) = params["kind"].as_str() {
            let kind = VideoKind::from_key(key)
                .ok_or_else(|| format!("`{key}` is no kind of video: give fly_through or steps"))?;
            self.set_video_kind(kind);
        }
        if !params["steps"].is_null() {
            self.control_set_steps_video(&params["steps"])?;
            // The key frames may show pictures the scene does not hold:
            // the scene is looked for again now, so the answer says
            // whether it is being prepared.
            self.video.key = None;
        }
        let frame = match params["frame"].as_str() {
            Some(key) => Some(VideoFrame::from_key(key).ok_or_else(|| {
                format!(
                    "`{key}` is no frame; the frames are {}",
                    VideoFrame::ALL.map(VideoFrame::key).join(", ")
                )
            })?),
            None => None,
        };
        let fps = match params["fps"].as_u64() {
            Some(fps) if ParallaxVideo::RATES.contains(&(fps as u32)) => Some(fps as u32),
            Some(fps) => {
                return Err(format!(
                    "{fps} is no frame rate; the rates are {:?}",
                    ParallaxVideo::RATES
                ))
            }
            None => None,
        };
        let before = self.video_now();
        let stops = match params["stops"].as_array() {
            Some(given) => {
                let mut stops = Vec::new();
                for given in given {
                    let kept = given["id"]
                        .as_str()
                        .and_then(|id| Uuid::parse_str(id).ok())
                        .and_then(|id| before.stop(id).cloned());
                    let mut stop = kept.unwrap_or_else(VideoStop::whole);
                    let number = |key: &str| given[key].as_f64().map(|value| value as f32);
                    if let Some(aim) = given.get("aim") {
                        stop.aim =
                            match aim.as_array().map(Vec::as_slice) {
                                Some([x, y]) => match (x.as_f64(), y.as_f64()) {
                                    (Some(x), Some(y)) => Some([x as f32, y as f32]),
                                    _ => return Err(
                                        "a stop's aim is [x, y] in the document's pixels, or null"
                                            .to_string(),
                                    ),
                                },
                                _ if aim.is_null() => None,
                                _ => {
                                    return Err(
                                        "a stop's aim is [x, y] in the document's pixels, or null"
                                            .to_string(),
                                    )
                                }
                            };
                    }
                    if let Some(depth) = given.get("depth_pc") {
                        stop.depth_pc = depth.as_f64();
                    }
                    if let Some(title) = given.get("title") {
                        stop.title = title.as_str().map(str::to_string);
                    }
                    stop.fly_in = number("fly_in").unwrap_or(stop.fly_in);
                    stop.zoom = number("zoom").unwrap_or(stop.zoom);
                    stop.turn = number("turn").unwrap_or(stop.turn);
                    stop.travel = number("travel").unwrap_or(stop.travel);
                    stop.hold = number("hold").unwrap_or(stop.hold);
                    stops.push(stop);
                }
                if stops.len() < 2 {
                    return Err("a video has two stops at least".to_string());
                }
                if stops.len() > ParallaxVideo::MOST_STOPS {
                    return Err(format!(
                        "a video has {} stops at most",
                        ParallaxVideo::MOST_STOPS
                    ));
                }
                Some(stops)
            }
            None => None,
        };
        // A call that changes only the steps video, or which video shows,
        // leaves the fly-through as it is.
        let fly_through = frame.is_some()
            || fps.is_some()
            || stops.is_some()
            || ["looped", "titles", "labels", "fine", "watermark"]
                .iter()
                .any(|key| params.get(*key).is_some());
        if !fly_through {
            self.follow_video();
            return Ok(self.control_video());
        }
        self.edit_video(|video| {
            if let Some(frame) = frame {
                video.frame = frame;
            }
            if let Some(fps) = fps {
                video.fps = fps;
            }
            for (key, setting) in [
                ("looped", &mut video.looped),
                ("titles", &mut video.titles),
                ("labels", &mut video.labels),
                ("fine", &mut video.fine),
            ] {
                if let Some(on) = params[key].as_bool() {
                    *setting = on;
                }
            }
            if let Some(words) = params.get("watermark") {
                video.watermark = words.as_str().map(str::to_string);
            }
            if let Some(stops) = stops {
                video.stops = stops;
            }
        });
        self.follow_video();
        Ok(self.control_video())
    }

    /// Changes the steps video, for the control socket: `frame`, `fps`,
    /// `change` (fade or wipe), `titles` and `watermark`, each when
    /// given. `plan` true replaces the key frames with the ones planned
    /// from the picture's steps. `keys`, when given, replaces the list,
    /// and a key frame that gives the id of one there keeps what it does
    /// not give.
    fn control_set_steps_video(&mut self, params: &Value) -> Result<(), String> {
        let frame = match params["frame"].as_str() {
            Some(key) => Some(VideoFrame::from_key(key).ok_or_else(|| {
                format!(
                    "`{key}` is no frame; the frames are {}",
                    VideoFrame::ALL.map(VideoFrame::key).join(", ")
                )
            })?),
            None => None,
        };
        let fps = match params["fps"].as_u64() {
            Some(fps) if StepsVideo::RATES.contains(&(fps as u32)) => Some(fps as u32),
            Some(fps) => {
                return Err(format!(
                    "{fps} is no frame rate; the rates are {:?}",
                    StepsVideo::RATES
                ))
            }
            None => None,
        };
        let change = match params["change"].as_str() {
            Some(key) => Some(
                StepChange::from_key(key)
                    .ok_or_else(|| format!("`{key}` is no change: give fade or wipe"))?,
            ),
            None => None,
        };
        // Planned key frames are checked with the rest before anything
        // changes.
        let detail = match params["detail"].as_str() {
            Some(key) => Some(StepDetail::from_key(key).ok_or_else(|| {
                format!("`{key}` is no grouping of the steps: give steps, edits or parts")
            })?),
            None => None,
        };
        let settings = match params["settings"].as_str() {
            Some(key) => Some(SettingsShown::from_key(key).ok_or_else(|| {
                format!("`{key}` is no choice of the settings to list: give off, changed or all")
            })?),
            None => None,
        };
        let each_setting = params["each_setting"].as_bool();
        // A new grouping plans the key frames again, as `plan` does, and
        // so does a change to whether each changed setting has one.
        let planned =
            (params["plan"].as_bool() == Some(true) || detail.is_some() || each_setting.is_some())
                .then(|| self.planned_step_keys(detail, each_setting));
        let mut before = self.steps_video_now();
        if let Some(planned) = &planned {
            before.keys = planned.clone();
        }
        let detail = detail.unwrap_or(before.detail);
        let points = self.document.step_edits(detail);
        let keys = match params["keys"].as_array() {
            Some(given) => {
                let mut keys = Vec::new();
                for given in given {
                    let kept = given["id"]
                        .as_str()
                        .and_then(|id| Uuid::parse_str(id).ok())
                        .and_then(|id| before.key(id).cloned());
                    let mut key = kept.unwrap_or_else(|| StepKey::of(ShownUpTo::Finished));
                    match given.get("shows").and_then(Value::as_str) {
                        Some("stacks") => key.shows = ShownUpTo::Stacks,
                        Some("finished") => key.shows = ShownUpTo::Finished,
                        Some(step) => {
                            let step = Uuid::parse_str(step)
                                .ok()
                                .filter(|step| {
                                    points.iter().any(|point| point.steps.contains(step))
                                })
                                .ok_or_else(|| {
                                    format!(
                                        "`{step}` is not what a key frame shows: give stacks,                                          finished, or the `step` of one of the video's `points`"
                                    )
                                })?;
                            key.shows = ShownUpTo::Step(step);
                        }
                        None => {}
                    }
                    if let Some(aim) = given.get("aim") {
                        key.aim = match aim.as_array().map(Vec::as_slice) {
                            Some([x, y]) => match (x.as_f64(), y.as_f64()) {
                                (Some(x), Some(y)) => Some([x as f32, y as f32]),
                                _ => return Err(
                                    "a key frame's aim is [x, y] in the document's pixels, or null"
                                        .to_string(),
                                ),
                            },
                            _ if aim.is_null() => None,
                            _ => {
                                return Err(
                                    "a key frame's aim is [x, y] in the document's pixels, or null"
                                        .to_string(),
                                )
                            }
                        };
                    }
                    if let Some(title) = given.get("title") {
                        key.title = title.as_str().map(str::to_string);
                    }
                    if let Some(view) = given.get("view").and_then(Value::as_str) {
                        key.view = KeyView::from_key(view).ok_or_else(|| {
                            format!("`{view}` is no view of a key frame: give edited, picture or compare")
                        })?;
                    }
                    if key.view == KeyView::Compare && !self.document.can_compare(key.shows) {
                        return Err("Choose Stacked, RGB color calibration or background extraction for a comparison".into());
                    }
                    let number = |name: &str| given[name].as_f64().map(|value| value as f32);
                    if let Some(mask) = given.get("mask") {
                        key.mask = mask.as_bool().ok_or("Use true or false for mask")?;
                    }
                    if self.document.step_key_mask(key.shows).is_none() {
                        if given["mask"] == true {
                            return Err("Choose a step with a layer mask".into());
                        }
                        key.mask = false;
                    }
                    key.zoom = number("zoom").unwrap_or(key.zoom);
                    key.travel = number("travel").unwrap_or(key.travel);
                    key.hold = number("hold").unwrap_or(key.hold);
                    key.before = number("before").unwrap_or(key.before);
                    if let Some(made) = given.get("settings_made") {
                        key.settings_made = match made.as_u64() {
                            Some(made) => Some(made.min(u64::from(u32::MAX)) as u32),
                            None if made.is_null() => None,
                            None => return Err(
                                "settings_made is a whole number from 0, or null for every change"
                                    .to_string(),
                            ),
                        };
                    }
                    keys.push(key);
                }
                if keys.is_empty() {
                    return Err("a steps video has one key frame at least".to_string());
                }
                if keys.len() > StepsVideo::MOST_KEYS {
                    return Err(format!(
                        "a steps video has {} key frames at most",
                        StepsVideo::MOST_KEYS
                    ));
                }
                Some(keys)
            }
            None => None,
        };
        self.edit_steps_video(|video| {
            video.detail = detail;
            if let Some(frame) = frame {
                video.frame = frame;
            }
            if let Some(fps) = fps {
                video.fps = fps;
            }
            if let Some(change) = change {
                video.change = change;
            }
            if let Some(on) = params["titles"].as_bool() {
                video.titles = on;
            }
            if let Some(settings) = settings {
                video.settings = settings;
            }
            if let Some(each_setting) = each_setting {
                video.each_setting = each_setting;
            }
            if let Some(words) = params.get("watermark") {
                video.watermark = words.as_str().map(str::to_string);
            }
            if let Some(keys) = keys.or(planned) {
                video.keys = keys;
            }
        });
        // A key frame that is gone is no longer the selected one.
        let now = self.steps_video_now();
        if self
            .video
            .selected_key
            .is_none_or(|id| now.position(id).is_none())
        {
            self.video.selected_key = now.keys.first().map(|key| key.id);
            self.video.head = Head::Seconds(0.0);
        }
        Ok(())
    }

    /// Draws one frame of the video that shows to a PNG file, for the
    /// control socket: the frame at `seconds`, or the one in which the
    /// video reaches the stop or key frame `stop`, an id or a place
    /// counted from 1. Returns the file and what the frame is.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_video_frame(&mut self, params: &Value) -> Result<Value, String> {
        let prepared = self.video.scene_now().ok_or(
            "The video's scene is not ready yet. Open the video, wait until Studio is idle, and ask again.",
        )?;
        let video = self.any_video_now();
        let marks = match &video {
            AnyVideo::Fly(video) => video.stops.len(),
            AnyVideo::Steps(video, _) => video.keys.len(),
        };
        let side = params["side"].as_u64().unwrap_or(1280).clamp(320, 3840) as usize;
        let film = prepared
            .scene
            .film(&video, FilmSize::Preview(side), &|| false)?;
        let times = film.times();
        let seconds = match (&params["stop"], params["seconds"].as_f64()) {
            (Value::Null, seconds) => seconds.unwrap_or(0.0),
            (stop, _) => {
                let at = match stop {
                    Value::String(id) => Uuid::parse_str(id)
                        .ok()
                        .and_then(|id| video.position(id))
                        .ok_or_else(|| format!("the video has no stop or key frame {id}"))?,
                    other => other
                        .as_u64()
                        .and_then(|place| (place as usize).checked_sub(1))
                        .filter(|at| *at < marks)
                        .ok_or(
                            "`stop` is the id of a stop or a key frame, or its place counted from 1",
                        )?,
                };
                // A key frame that shows a before is drawn once the
                // picture is its own, unless the before is asked for.
                let shown = match params["before"].as_bool() {
                    Some(true) => 0.0,
                    _ => video.until_shown(at),
                };
                times.get(at).map_or(0.0, |(arrive, _)| *arrive + shown)
            }
        };
        let frame = film.frame_at(seconds);
        let (width, height, rgb) = film.frame(frame);
        let path = match params["path"].as_str() {
            Some(path) => PathBuf::from(path),
            None => {
                let folder = std::env::temp_dir().join("psf-studio-video");
                std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
                folder.join(format!("frame-{}.png", Uuid::new_v4().simple()))
            }
        };
        image::save_buffer(
            &path,
            &rgb,
            width as u32,
            height as u32,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|error| format!("the frame could not be saved: {error}"))?;
        Ok(json!({
            "png": path,
            "width": width,
            "height": height,
            "frame": frame,
            "frames": film.frames(),
            "seconds": frame as f64 / f64::from(film.fps().max(1)),
            "length_seconds": film.seconds(),
            "stop_times": times,
            "notes": film.notes(),
        }))
    }

    /// Starts writing the video, for the control socket: to the video
    /// file `path`, or as PNG frames into `frames_folder`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_export_video(&mut self, params: &Value) -> Result<Value, String> {
        let file = match (params["path"].as_str(), params["frames_folder"].as_str()) {
            (Some(path), None) => {
                let format = match params["format"].as_str() {
                    Some(key) => VideoFormat::from_key(key)
                        .ok_or_else(|| format!("`{key}` is no format: give h264, hevc or hdr"))?,
                    // `hevc` is the earlier way to ask for HEVC.
                    None if params["hevc"].as_bool() == Some(true) => VideoFormat::Hevc,
                    None => VideoFormat::H264,
                };
                let encoder = match params["encoder"].as_str() {
                    Some(key) => Some(VideoEncoder::from_key(key).ok_or_else(|| {
                        format!("`{key}` is no encoder: give ffmpeg or computer")
                    })?),
                    None => None,
                };
                self.video_file(PathBuf::from(path), format, encoder)?
            }
            (None, Some(folder)) => VideoFile::Frames {
                folder: PathBuf::from(folder),
            },
            _ => {
                return Err(
                    "give `path`, a video file, or `frames_folder`, a folder for PNG frames"
                        .to_string(),
                )
            }
        };
        self.start_video_export(file)?;
        Ok(json!({ "writing": true }))
    }
}

/// The places of a tour as a control request gives them: a list, each
/// with `x` and `y`, and optionally a `radius`, or a `width` and `height`
/// to take it from, and a `title`.
fn tour_places(given: &Value) -> Result<Vec<TourPlace>, String> {
    const WANTED: &str =
        "`places` is a list of places, each with `x` and `y` in the picture's pixels";
    let places = given
        .as_array()
        .filter(|places| !places.is_empty())
        .ok_or(WANTED)?;
    if places.len() > 24 {
        return Err("a tour visits at most 24 places".to_string());
    }
    places
        .iter()
        .map(|place| {
            let number = |name: &str| place[name].as_f64().filter(|value| value.is_finite());
            let (x, y) = number("x").zip(number("y")).ok_or(WANTED)?;
            // A part's shorter side is what the frame has to show.
            let radius = number("radius")
                .or_else(|| Some(number("width")?.min(number("height")?) / 2.0))
                .unwrap_or(0.0);
            Ok(TourPlace {
                at: [x as f32, y as f32],
                radius: radius.max(0.0) as f32,
                name: place["title"]
                    .as_str()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                    .map(str::to_string),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tour_s_places_are_read_from_a_request() {
        let places = tour_places(&json!([
            { "x": 1200, "y": 400.5, "radius": 160, "title": " The rim " },
            { "x": 300, "y": 900, "width": 400, "height": 250 },
            { "x": 10, "y": 20, "title": "" },
        ]))
        .unwrap();
        assert_eq!(places[0].at, [1200.0, 400.5]);
        assert_eq!(places[0].radius, 160.0);
        assert_eq!(places[0].name.as_deref(), Some("The rim"));
        // A part's radius is half its shorter side.
        assert_eq!(places[1].radius, 125.0);
        assert_eq!(places[1].name, None);
        assert_eq!((places[2].radius, places[2].name.clone()), (0.0, None));
        // No places, a place without both of x and y, and too many are
        // refused.
        assert!(tour_places(&json!([])).is_err());
        assert!(tour_places(&json!({ "x": 1, "y": 2 })).is_err());
        assert!(tour_places(&json!([{ "x": 1 }])).is_err());
        let many: Vec<Value> = (0..25).map(|at| json!({ "x": at, "y": at })).collect();
        assert!(tour_places(&json!(many)).is_err());
    }

    #[test]
    fn a_time_reads_as_minutes_and_seconds_to_a_tenth() {
        assert_eq!(clock(0.0), "0:00.0");
        assert_eq!(clock(7.44), "0:07.4");
        assert_eq!(clock(67.36), "1:07.4");
        assert_eq!(clock(59.96), "1:00.0");
        assert_eq!(clock(-3.0), "0:00.0");
    }

    #[test]
    fn a_video_file_is_written_by_the_computer_s_encoder_unless_another_is_chosen() {
        use VideoEncoder::{Computer, Ffmpeg};
        // Nothing chosen: the computer's own, else ffmpeg.
        assert_eq!(encoder_used(None, true, true), Some(Computer));
        assert_eq!(encoder_used(None, false, true), Some(Computer));
        assert_eq!(encoder_used(None, true, false), Some(Ffmpeg));
        assert_eq!(encoder_used(None, false, false), None);
        // The one chosen, when this computer has it.
        assert_eq!(encoder_used(Some(Ffmpeg), true, true), Some(Ffmpeg));
        assert_eq!(encoder_used(Some(Computer), true, false), Some(Ffmpeg));
        assert_eq!(encoder_used(Some(Ffmpeg), false, true), Some(Computer));
        for encoder in [Ffmpeg, Computer] {
            assert_eq!(VideoEncoder::from_key(encoder.key()), Some(encoder));
        }
        assert_eq!(VideoEncoder::from_key("system"), None);
    }

    #[test]
    fn a_video_the_computer_s_encoder_cannot_write_goes_to_ffmpeg_unless_it_was_chosen() {
        use VideoEncoder::{Computer, Ffmpeg};
        let (can, cannot) = (|| true, || false);
        // Nothing chosen: the computer's encoder when it can write the
        // video, else ffmpeg.
        assert_eq!(encoder_for_file(None, true, true, can), Some(Computer));
        assert_eq!(encoder_for_file(None, true, true, cannot), Some(Ffmpeg));
        // Without ffmpeg the computer's encoder is kept, to say why.
        assert_eq!(encoder_for_file(None, false, true, cannot), Some(Computer));
        // The computer's encoder, chosen, is kept too.
        assert_eq!(
            encoder_for_file(Some(Computer), true, true, cannot),
            Some(Computer)
        );
        // It is asked only when it would write the file.
        let never = || -> bool { panic!("not asked") };
        assert_eq!(
            encoder_for_file(Some(Ffmpeg), true, true, never),
            Some(Ffmpeg)
        );
        assert_eq!(encoder_for_file(None, true, false, never), Some(Ffmpeg));
        assert_eq!(encoder_for_file(None, false, false, never), None);
    }

    #[test]
    fn a_fly_through_without_its_distance_catalogs_says_which_to_install() {
        let one = distances_needed(&["Star distances"]);
        assert!(one.contains("and Star distances is not installed on this computer"));
        assert!(one.contains("Install it in Settings"));
        let two = distances_needed(&["Star distances", "Object distances"]);
        assert!(two.contains("Star distances and Object distances are not installed"));
        assert!(two.contains("Install them in Settings"));
        let three = distances_needed(&["Star distances", "Object distances", "Object catalog"]);
        assert!(three.contains("Star distances, Object distances and Object catalog are"));
        // The video mode offers Settings for this reason.
        assert!(super::super::settings::settings_installs_for_video(&three));
    }

    #[test]
    fn a_kind_of_video_is_read_from_the_name_the_control_socket_gives_it() {
        for kind in VideoKind::ALL {
            assert_eq!(VideoKind::from_key(kind.key()), Some(kind));
        }
        assert_eq!(VideoKind::from_key("parallax"), None);
        assert_eq!(VideoKind::default(), VideoKind::FlyThrough);
    }

    #[test]
    fn a_video_of_either_kind_answers_for_its_stops_or_its_key_frames() {
        let fly = ParallaxVideo::starting();
        let stop = fly.stops[1].id;
        let any = AnyVideo::Fly(fly.clone());
        assert_eq!(any.position(stop), Some(1));
        assert_eq!(any.fps(), fly.fps);
        assert_eq!(any.seconds(), fly.seconds());
        assert!(!any.looped());
        let mut looped = fly.clone();
        looped.looped = true;
        assert!(AnyVideo::Fly(looped).looped());

        let steps = StepsVideo::planned(&crate::studio_model::Document::new("test"));
        let key = steps
            .keys
            .last()
            .expect("a planned video has key frames")
            .id;
        let document = crate::studio_model::Document::new("test");
        let shown = steps.keys_shown(&document);
        let any = AnyVideo::Steps(steps.clone(), shown.clone());
        assert_eq!(any.position(key), Some(steps.keys.len() - 1));
        assert_eq!(any.seconds(), steps.seconds());
        assert_eq!(any.frame(), steps.frame);
        // A steps video never loops, and one with other titles is another
        // video, so the preview films it again.
        assert!(!any.looped());
        let mut retitled = shown.clone();
        retitled.titles[0] = Some("Start".to_string());
        assert!(any != AnyVideo::Steps(steps, retitled));
        // The pictures hash the same in any order and however often each
        // is shown, so a copy of a key frame prepares nothing.
        let (stacks, finished) = (
            KeyPicture::Whole(ShownUpTo::Stacks),
            KeyPicture::Whole(ShownUpTo::Finished),
        );
        assert_eq!(
            pictures_hashed(&[stacks.clone(), finished.clone()]),
            pictures_hashed(&[finished.clone(), stacks.clone(), finished.clone()])
        );
        assert_ne!(pictures_hashed(&[stacks]), pictures_hashed(&[finished]));
    }

    #[test]
    fn a_file_is_named_for_the_picture() {
        assert_eq!(file_name("Nebula A: wide"), "Nebula A- wide");
        assert_eq!(file_name("  "), "Video");
    }

    #[test]
    fn a_frame_is_handed_to_the_window_in_its_byte_order() {
        // One red pixel and one blue.
        let image = render_image((2, 1, vec![255, 0, 0, 0, 0, 255])).unwrap();
        assert_eq!(image.size(0).width.0, 2);
        assert_eq!(
            image.as_bytes(0).unwrap(),
            &[0, 0, 255, 255, 255, 0, 0, 255]
        );
        // A frame with too few bytes is not shown.
        assert!(render_image((2, 2, vec![0; 6])).is_none());
    }
}
