//! The video mode: a fly-through video of the open picture, edited as a
//! timeline of camera stops.
//!
//! The document keeps the stops ([`ParallaxVideo`]). Seiza draws the
//! frames, through `psf_studio_scene::parallax_video`, in three kinds of
//! work that each run on a thread of their own, so the window never waits:
//!
//! - Preparing the scene. The picture is rendered with and without its
//!   stars and cut into depths, which takes many seconds. It is done when
//!   the mode opens, and again when the picture's pixels change.
//! - Drawing frames for the preview. One thread keeps a camera fitted to
//!   the stops, draws the frame last asked for, and plays the video at
//!   its own pace. A change to a stop fits the camera again, which is
//!   quick, so the preview follows a slider.
//! - Writing the video to a file.
//!
//! The window's tick takes in what each has done. `video_view.rs` draws
//! the mode.

use super::tools::PictureId;
use super::{Studio, TickWake};
use crate::studio_model::{ParallaxVideo, VideoFrame, VideoStop};
use gpui::{Bounds, FocusHandle, Pixels, RenderImage};
use psf_studio_core::calibration::GaiaSource;
use psf_studio_scene::depth_planes::DepthCatalogs;
use psf_studio_scene::parallax_video::{
    ffmpeg_program, prepare_video, source_side, Film, FilmSize, PrepareVideo, VideoFile,
    VideoFormat, VideoScene, LEAST_SIDE, NOT_AN_HDR_PICTURE,
};
use psf_studio_scene::render::{
    pixel_document, FilesFolder, LayerFiles, NoFiles, Progress, RenderDocument, ResultsBeside,
};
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

/// What a prepared scene is of: the picture, and the pixels its document
/// gives. A scene is used only while both are as they were.
#[derive(Clone, PartialEq)]
struct SceneKey {
    picture: PictureId,
    /// A hash of the document without what changes no pixel.
    pixels: u64,
}

/// A scene that is being prepared.
struct Preparing {
    key: SceneKey,
    stop: AtomicBool,
    /// Thousandths of the two renders done.
    rendered: AtomicU32,
    done: Mutex<Option<Result<VideoScene, String>>>,
    started: Instant,
}

/// A scene ready to be filmed.
struct Prepared {
    key: SceneKey,
    /// Counts the scenes prepared, so the preview knows a new one.
    serial: u64,
    scene: Arc<VideoScene>,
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
        let files: Box<dyn LayerFiles> = match &self.files {
            Some(folder) => Box::new(FilesFolder(folder.clone())),
            None => Box::new(NoFiles),
        };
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
}

/// Which frame the preview shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Head {
    /// The frame this many seconds from the start.
    Seconds(f64),
    /// The frame in which the camera reaches this stop, wherever a change
    /// to the stops moves it in time.
    Stop(Uuid),
}

/// Which frame the preview thread is asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Seconds(f64),
    /// The stop at this place among the stops.
    Stop(usize),
    /// Every frame from this many seconds on, at the video's pace.
    Play(f64),
}

/// What the preview thread is asked to draw. The newest request replaces
/// one it has not started on.
struct Ask {
    serial: u64,
    scene: Arc<VideoScene>,
    scene_serial: u64,
    video: ParallaxVideo,
    /// The long side of the preview, in pixels.
    side: usize,
    at: At,
    /// A place in the frame, as shares of its width and height: the
    /// answer says which pixel of the document the frame shows there.
    aim: Option<[f64; 2]>,
}

/// A frame the preview thread drew.
struct Drawn {
    image: Arc<RenderImage>,
    seconds: f64,
    frame: usize,
    facts: FilmFacts,
}

/// What is known of the video once a camera is fitted to its stops.
#[derive(Clone)]
pub(super) struct FilmFacts {
    /// The video the camera was fitted to.
    of: ParallaxVideo,
    pub(super) seconds: f64,
    pub(super) frames: usize,
    pub(super) fps: u32,
    pub(super) size: (usize, usize),
    /// When the camera reaches each stop and leaves it, in seconds.
    pub(super) stop_times: Vec<(f64, f64)>,
    /// What Seiza changed of the stops so the camera stays in the picture.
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
}

/// The thread that draws the preview's frames. It ends when this is
/// dropped.
struct Preview {
    shared: Arc<PreviewShared>,
    started: bool,
}

impl Preview {
    fn new(tick: TickWake) -> Self {
        Self {
            shared: Arc::new(PreviewShared {
                ask: Mutex::new(None),
                wake: Condvar::new(),
                reply: Mutex::new(None),
                closed: AtomicBool::new(false),
                tick,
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

fn facts_of(film: &Film, video: &ParallaxVideo) -> FilmFacts {
    FilmFacts {
        of: video.clone(),
        seconds: film.seconds(),
        frames: film.frames(),
        fps: film.fps(),
        size: film.size(),
        stop_times: film.stop_times(),
        notes: film.notes.iter().chain(&film.warnings).cloned().collect(),
    }
}

/// The preview thread: fits a camera to the stops of the newest request,
/// draws the frame it asks for, and plays on from there when asked.
fn draw_previews(shared: &PreviewShared) {
    struct Filmed {
        scene: Arc<VideoScene>,
        scene_serial: u64,
        video: ParallaxVideo,
        side: usize,
        film: Film,
        facts: FilmFacts,
    }
    struct Playing {
        serial: u64,
        from: f64,
        started: Instant,
        last: Option<usize>,
    }
    let mut filmed: Option<Filmed> = None;
    let mut playing: Option<Playing> = None;
    loop {
        let ask = {
            let mut slot = shared.ask.lock().expect("video request");
            loop {
                if shared.closed.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(ask) = slot.take() {
                    break Some(ask);
                }
                if playing.is_some() {
                    // Time enough to look for a request between frames.
                    let (guard, _) = shared
                        .wake
                        .wait_timeout(slot, Duration::from_millis(4))
                        .expect("video request");
                    slot = guard;
                    if slot.is_none() {
                        break None;
                    }
                } else {
                    slot = shared.wake.wait(slot).expect("video request");
                }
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
                At::Stop(stop) => filmed
                    .facts
                    .stop_times
                    .get(stop)
                    .map_or(0.0, |(arrive, _)| *arrive),
                At::Play(from) => {
                    // Play from the end starts over.
                    let from = if from >= filmed.facts.seconds - 0.05 {
                        0.0
                    } else {
                        from
                    };
                    playing = Some(Playing {
                        serial: ask.serial,
                        from,
                        started: Instant::now(),
                        last: None,
                    });
                    continue;
                }
            };
            let frame = filmed.film.frame_at(seconds);
            let aimed = ask
                .aim
                .map(|at| filmed.film.aim_at(&filmed.scene, frame, at));
            let drawn = render_image(filmed.film.frame(frame))
                .map(|image| Drawn {
                    image,
                    seconds: frame as f64 / f64::from(filmed.facts.fps.max(1)),
                    frame,
                    facts: filmed.facts.clone(),
                })
                .ok_or_else(|| "the frame could not be shown".to_string());
            reply(Reply {
                serial: ask.serial,
                drawn,
                aimed,
                ended: false,
            });
            continue;
        }
        // No request: the next frame of a video that is playing.
        let (Some(filmed), Some(play)) = (&filmed, &mut playing) else {
            playing = None;
            continue;
        };
        let length = filmed.facts.seconds;
        let mut seconds = play.from + play.started.elapsed().as_secs_f64();
        let mut ended = false;
        if seconds >= length {
            if filmed.video.looped && length > 0.0 {
                seconds %= length;
                play.from = seconds;
                play.started = Instant::now();
                play.last = None;
            } else {
                seconds = length;
                ended = true;
            }
        }
        let frame = filmed.film.frame_at(seconds);
        if play.last == Some(frame) && !ended {
            continue;
        }
        play.last = Some(frame);
        let serial = play.serial;
        let drawn = render_image(filmed.film.frame(frame))
            .map(|image| Drawn {
                image,
                seconds: frame as f64 / f64::from(filmed.facts.fps.max(1)),
                frame,
                facts: filmed.facts.clone(),
            })
            .ok_or_else(|| "the frame could not be shown".to_string());
        if ended {
            playing = None;
        }
        reply(Reply {
            serial,
            drawn,
            aimed: None,
            ended,
        });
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
}

/// The frame the preview shows.
pub(super) struct Shown {
    pub(super) image: Arc<RenderImage>,
    pub(super) seconds: f64,
    pub(super) frame: usize,
}

/// The video mode of a window.
pub(super) struct VideoMode {
    pub(super) open: bool,
    /// The picture the mode is open on.
    picture: Option<PictureId>,
    /// The stop whose settings show.
    pub(super) selected: Option<Uuid>,
    scene: Option<Prepared>,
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
    played: Option<ParallaxVideo>,
    asked: u64,
    answered: u64,
    last_ask: Option<(u64, ParallaxVideo, At, usize)>,
    /// Whether a click in the preview sets where the selected stop looks.
    pub(super) aiming: bool,
    /// Whether Plan a tour waits for a yes before it replaces the stops.
    pub(super) tour_asked: bool,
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
}

impl VideoMode {
    pub(super) fn new(tick: TickWake) -> Self {
        Self {
            open: false,
            picture: None,
            selected: None,
            scene: None,
            scenes: 0,
            preparing: None,
            refused: None,
            seen: 0,
            key: None,
            preview: Preview::new(tick),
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
            aiming: false,
            tour_asked: false,
            writing: None,
            line: String::new(),
            format: VideoFormat::H264,
            typing: None,
            focus: None,
            track: Rc::default(),
            screen: Rc::default(),
            ffmpeg: None,
        }
    }

    /// The frames the window no longer shows, to be forgotten by it.
    pub(super) fn take_stale(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.stale)
    }

    /// Whether a video file can be written: ffmpeg was found.
    pub(super) fn has_ffmpeg(&self) -> bool {
        matches!(self.ffmpeg, Some(Some(_)))
    }

    /// The share of the scene's two renders done, and how long the scene
    /// has been in the making, while one is.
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
        self.scene
            .as_ref()
            .filter(|prepared| Some(&prepared.key) == self.key.as_ref())
    }

    pub(super) fn scene_ready(&self) -> bool {
        self.scene_now().is_some()
    }

    /// The main nebula's distance and how it was found, how many stars
    /// have a distance of their own, and the depth planes.
    pub(super) fn scene_facts(&self) -> Option<SceneFacts> {
        let scene = &self.scene_now()?.scene;
        let (nebula_pc, basis) = scene.nebula();
        let (stars, planes) = scene.depths();
        Some(SceneFacts {
            nebula_pc,
            basis,
            stars,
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
        let now = if run.filming.load(Ordering::Relaxed) {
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
}

pub(super) struct SceneFacts {
    pub(super) nebula_pc: f64,
    pub(super) basis: String,
    pub(super) stars: usize,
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
        self.follow_video();
    }

    /// Shows the picture again. A scene that is being prepared is
    /// stopped; one that is ready is kept for the next time.
    pub(super) fn close_video(&mut self) {
        self.pause_video();
        self.video.open = false;
        self.video.aiming = false;
        self.video.tour_asked = false;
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
        let fps = f64::from(self.video_now().fps.max(1));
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

    /// What a camera fitted to the video's stops knows: its length, its
    /// frames, and when the camera reaches each stop. `None` until one
    /// has been fitted to the video as it is now.
    pub(super) fn video_facts(&self) -> Option<&FilmFacts> {
        let facts = self.video.facts.as_ref()?;
        (facts.of == self.video_now()).then_some(facts)
    }

    /// The frame the video is written in, in pixels.
    pub(super) fn video_frame_size(&self) -> Option<(usize, usize)> {
        let picture = self.video.scene_now()?.scene.picture;
        Some(self.video_now().frame.size(picture))
    }

    /// The video's length in seconds: as filmed when that is known, else
    /// as its stops give it.
    pub(super) fn video_length(&self) -> f64 {
        self.video_facts()
            .map(|facts| facts.seconds)
            .filter(|seconds| *seconds > 0.0)
            .unwrap_or_else(|| f64::from(self.video_now().seconds()))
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
        let video = self.video_now();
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
        let video = self.video_now();
        let at = match self.video.head {
            Head::Seconds(seconds) => At::Seconds(seconds),
            Head::Stop(id) => match video.position(id) {
                Some(stop) => At::Stop(stop),
                None => At::Seconds(0.0),
            },
        };
        let side = self.video_preview_side();
        let wanted = (scene_serial, video.clone(), at, side);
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
        };
        self.video.preview.ask(ask);
    }

    /// Asks which pixel of the document the frame shown has at `at`, a
    /// place as shares of the frame's width and height. The answer
    /// becomes where the selected stop looks.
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
            video: self.video_now(),
            side: self.video_preview_side(),
            at: At::Seconds(seconds),
            aim: Some(at),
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

    /// Starts preparing the scene of the picture as it is now.
    fn prepare_video_scene(&mut self, key: SceneKey) {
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
        let tick = self.canvas.read(|shared| shared.tick_wake.clone());
        std::thread::spawn(move || {
            let (stopping, telling) = (run.clone(), run.clone());
            let scene = inputs.prepare(
                LEAST_SIDE,
                move || stopping.stop.load(Ordering::Relaxed),
                move |share| {
                    telling
                        .rendered
                        .store((share * 1000.0) as u32, Ordering::Relaxed);
                },
            );
            *run.done.lock().expect("video scene") = Some(scene);
            tick.wake();
        });
    }

    /// Prepares the scene again, as the button of a refusal asks.
    pub(super) fn prepare_video_again(&mut self) {
        self.video.refused = None;
        self.follow_video();
    }

    /// Takes in what the video's threads have done, and keeps the scene
    /// and the frame shown current while the mode is open.
    pub(super) fn follow_video(&mut self) {
        // The mode is of one picture: another picture closes it.
        let picture = self.picture_id();
        if self.video.picture.as_ref() != Some(&picture) {
            if self.video.picture.is_some() {
                self.close_video();
                self.video.selected = None;
                if let Some(old) = self.video.shown.take() {
                    self.video.stale.push(old.image);
                }
                // The other picture's scene is of no use here.
                self.video.scene = None;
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
            self.video.key = Some(SceneKey {
                picture,
                pixels: hashed(&pixel_document(&self.document).to_string()),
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
        // A change to the stops ends the playing of the stops as they
        // were.
        if self.video.playing && self.video.played.as_ref() != Some(&self.video_now()) {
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
                self.video.scene = Some(Prepared {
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
                    seconds: drawn.seconds,
                    frame: drawn.frame,
                }) {
                    self.video.stale.push(old.image);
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
            self.edit_video_stop(|stop| {
                stop.aim = Some(aim);
                // The place is on the picture, at the distance of
                // whatever the picture shows there.
                stop.depth_pc = None;
            });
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

    /// Replaces the stops with a tour of the objects on the picture.
    pub(super) fn plan_video_tour(&mut self, objects: Option<usize>) -> Result<usize, String> {
        let prepared = self
            .video
            .scene_now()
            .ok_or("The video's scene is not ready yet.")?;
        let stops = prepared
            .scene
            .planned_tour(&self.video_now(), objects)
            .map_err(|why| format!("No tour could be planned: {why}"))?;
        let count = stops.len();
        if count < 2 {
            return Err(
                "No tour could be planned: the catalog has no object on this picture that the camera can visit."
                    .to_string(),
            );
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
        if scene.hdr_peak.is_none()
            && matches!(
                file,
                VideoFile::Ffmpeg {
                    format: VideoFormat::Hdr,
                    ..
                }
            )
        {
            return Err(NOT_AN_HDR_PICTURE.to_string());
        }
        let video = self.video_now();
        let side = source_side(video.frame.size(scene.picture));
        let inputs = if side > scene.side {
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
                        Arc::new(larger)
                    }
                    None => scene,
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
                Ok(facts_of(&film, &video))
            })();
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
            VideoFile::Ffmpeg { file, .. } => file.display().to_string(),
            VideoFile::Frames { folder } => folder.display().to_string(),
        };
        let line = match done {
            // A video that was written whole before the stop was heard is
            // saved.
            Err(_) if run.stop.load(Ordering::Relaxed) => match &run.file {
                VideoFile::Ffmpeg { .. } => "Stopped. No video was saved.".to_string(),
                VideoFile::Frames { .. } => {
                    format!("Stopped. The frames written before that are in {place}.")
                }
            },
            done => match done {
                Ok(facts) => match &run.file {
                    VideoFile::Ffmpeg { format, .. } => format!(
                        "Saved {place}: {}, {}, {} × {} at {} frames a second, in {:.0} s.",
                        format.name(),
                        clock(facts.seconds),
                        facts.size.0,
                        facts.size.1,
                        facts.fps,
                        run.started.elapsed().as_secs_f64()
                    ),
                    VideoFile::Frames { .. } => format!(
                        "Saved {} frames in {place}, {} × {}, for {} frames a second.",
                        facts.frames, facts.size.0, facts.size.1, facts.fps
                    ),
                },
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
        format!("{}.mp4", file_name(&self.document.name))
    }

    /// The folder the picture's frames go in, inside `folder`.
    pub(super) fn video_frames_folder(&self, folder: &Path) -> PathBuf {
        folder.join(format!("{} frames", file_name(&self.document.name)))
    }

    /// The format a video file is exported in: the one chosen, or H.264
    /// when HDR was chosen and the picture is no longer HDR.
    pub(super) fn video_format(&self) -> VideoFormat {
        let hdr_picture = self
            .video
            .scene_now()
            .is_some_and(|prepared| prepared.scene.hdr_peak.is_some());
        match self.video.format {
            VideoFormat::Hdr if !hdr_picture => VideoFormat::H264,
            format => format,
        }
    }

    /// A video file at `path`, written by the ffmpeg found, in `format`.
    pub(super) fn video_file(
        &self,
        path: PathBuf,
        format: VideoFormat,
    ) -> Result<VideoFile, String> {
        let program = self
            .video
            .ffmpeg
            .clone()
            .flatten()
            .or_else(ffmpeg_program)
            .ok_or("ffmpeg was not found on this computer. Install ffmpeg to export a video file, or export the frames as PNG files.")?;
        // A name without an extension is an MP4's.
        let file = if path.extension().is_some() {
            path
        } else {
            path.with_extension("mp4")
        };
        Ok(VideoFile::Ffmpeg {
            program,
            file,
            format,
        })
    }

    /// The video and what is known of it, for the control socket.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_video(&self) -> Value {
        let video = self.video_now();
        let scene = if let Some(why) = self.video.refusal() {
            json!({ "state": "refused", "why": why })
        } else if let Some((share, elapsed)) = self.video.preparing() {
            json!({ "state": "preparing", "rendered": share, "seconds": elapsed.as_secs_f32() })
        } else if let Some(facts) = self.video.scene_facts() {
            json!({
                "state": "ready",
                "main_nebula_pc": facts.nebula_pc,
                "main_nebula_basis": facts.basis,
                "stars_at_their_distance": facts.stars,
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
            "notes": self.video_facts().map(|facts| facts.notes.clone()),
            "camera_refused": self.video.film_refused,
            "ffmpeg": self.video.has_ffmpeg(),
            "export": match self.video.writing() {
                Some((WritingNow::Frames(frame, frames), _)) => json!({
                    "writing": true, "frame": frame, "frames": frames,
                }),
                Some((WritingNow::Scene(share), _)) => json!({
                    "writing": true, "scene_rendered": share,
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

    /// Draws one frame of the video to a PNG file, for the control
    /// socket: the frame at `seconds`, or the one in which the camera
    /// reaches the stop `stop`, an id or a place counted from 1. Returns
    /// the file and what the frame is.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) fn control_video_frame(&mut self, params: &Value) -> Result<Value, String> {
        let prepared = self.video.scene_now().ok_or(
            "The video's scene is not ready yet. Open the video, wait until Studio is idle, and ask again.",
        )?;
        let video = self.video_now();
        let side = params["side"].as_u64().unwrap_or(1280).clamp(320, 3840) as usize;
        let film = prepared
            .scene
            .film(&video, FilmSize::Preview(side), &|| false)?;
        let times = film.stop_times();
        let seconds = match (&params["stop"], params["seconds"].as_f64()) {
            (Value::Null, seconds) => seconds.unwrap_or(0.0),
            (stop, _) => {
                let at = match stop {
                    Value::String(id) => Uuid::parse_str(id)
                        .ok()
                        .and_then(|id| video.position(id))
                        .ok_or_else(|| format!("the video has no stop {id}"))?,
                    other => other
                        .as_u64()
                        .and_then(|place| (place as usize).checked_sub(1))
                        .filter(|at| *at < video.stops.len())
                        .ok_or("`stop` is a stop's id, or its place counted from 1")?,
                };
                times.get(at).map_or(0.0, |(arrive, _)| *arrive)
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
            "notes": film.notes,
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
                self.video_file(PathBuf::from(path), format)?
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_reads_as_minutes_and_seconds_to_a_tenth() {
        assert_eq!(clock(0.0), "0:00.0");
        assert_eq!(clock(7.44), "0:07.4");
        assert_eq!(clock(67.36), "1:07.4");
        assert_eq!(clock(59.96), "1:00.0");
        assert_eq!(clock(-3.0), "0:00.0");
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
