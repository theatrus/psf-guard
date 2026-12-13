//! A fly-through video of a picture, drawn by Seiza's parallax crate.
//!
//! Seiza films a stretched picture that is split into its starless image
//! and its stars. The starless image becomes a plane at the main nebula's
//! distance, the depth planes are lifted off it to their own distances,
//! and each star is cut out and placed at the distance Gaia measured for
//! it. A camera then glides through the stops the document keeps
//! ([`ParallaxVideo`]).
//!
//! The work is in two parts, because the first is slow and the second is
//! not:
//!
//! - [`prepare_video`] renders the picture with and without its star
//!   layers, makes both smaller, and has Seiza cut the scene into depths.
//!   It gives a [`VideoScene`], which holds for as long as the picture's
//!   pixels do.
//! - [`VideoScene::film`] fits a camera to the document's stops. It gives
//!   a [`Film`], which draws any frame on request and writes the video.
//!   Changing a stop films the same scene again.
//!
//! Stops are in the document's pixels. The scene is of the part of the
//! frame the picture keeps, made smaller by a whole number; this module
//! converts between the two.

use std::path::{Path, PathBuf};

use psf_studio_core::sky_objects::{picture_wcs, wcs_of_part, wcs_of_smaller};
use seiza_parallax::{
    AutoTour, Codec, Event, FfmpegSink, FrameSink, Parallax, ParallaxOptions, PngSequence, Quality,
    SceneOptions, TourStop, VideoOptions,
};
use uuid::Uuid;

use crate::depth_planes::{smaller_part, DepthCatalogs};
use crate::render::{
    render_document, LateResults, LayerFiles, Progress, RenderDocument, RenderRegion,
};
use crate::studio_model::{Document, ParallaxVideo, Place, VideoStop};

/// The least long side, in pixels, of the picture Seiza films. Below this
/// it finds too few stars to place the dust.
pub const LEAST_SIDE: usize = 4096;

/// The long side of the picture Seiza films for frames of `frame` pixels:
/// twice the frame's long side, so a camera that has flown in still shows
/// the picture's own detail, and [`LEAST_SIDE`] at least.
pub fn source_side(frame: (usize, usize)) -> usize {
    (frame.0.max(frame.1) * 2).max(LEAST_SIDE)
}

/// What preparing a video needs beside the document and its store.
pub struct PrepareVideo<'a> {
    /// The folder of the store's sources, which holds the plate solve.
    pub sources: &'a Path,
    pub catalogs: DepthCatalogs<'a>,
    /// Whether Seiza may ask Gaia's archive for star distances it lacks.
    pub online: bool,
    /// The long side of the picture Seiza films: [`source_side`].
    pub side: usize,
    /// A way to stop, and to follow the two renders.
    pub render: RenderDocument,
}

/// A picture cut into depths, ready to be filmed.
pub struct VideoScene {
    parallax: Parallax,
    /// How many of the document's pixels one of the scene's is across.
    factor: usize,
    /// Where the scene begins in the document, in its pixels.
    origin: [usize; 2],
    /// The size of the part of the document the scene shows, in the
    /// document's pixels.
    pub picture: (usize, usize),
    /// The long side asked for.
    pub side: usize,
    /// What Seiza did and chose as it cut the scene, in its words.
    pub notes: Vec<String>,
    /// What Seiza went without.
    pub warnings: Vec<String>,
    /// What the document asks for that the renders did not have.
    pub not_drawn: Vec<String>,
}

/// The words for a document whose stars cannot be told from its nebula.
pub const NO_STAR_LAYERS: &str = "This picture has no layer of removed stars, so its stars cannot \
     be placed at their own distances. Add star removal to the picture, with the stars on a \
     layer of their own, and open the video again.";

/// Cuts the picture `document` describes into depths.
///
/// `store`, `files` and `late` are as [`render_document`] takes them. The
/// picture is rendered twice, whole and upright: as it is, and with its
/// star layers hidden. The stars are what the first holds over the second
/// when the two are combined as a screen blend, so the video's first
/// frame is the picture.
///
/// Refused, with the reason in words for a person, for a picture with no
/// star layer, one without a plate solve, and when neither the catalog
/// nor Gaia gives the main nebula a distance.
pub fn prepare_video(
    document: &Document,
    store: &Path,
    files: &dyn LayerFiles,
    late: &dyn LateResults,
    prepare: &PrepareVideo,
) -> Result<VideoScene, String> {
    let starless_document = document.without_stars().ok_or(NO_STAR_LAYERS)?;
    // Each render is half of the progress told.
    let half = |first: bool| {
        let told = prepare.render.progress.clone();
        RenderDocument {
            region: RenderRegion::Frame,
            stop: prepare.render.stop.clone(),
            progress: told.map(|told| {
                Progress::new(move |share| {
                    told.set(if first {
                        share / 2.0
                    } else {
                        0.5 + share / 2.0
                    })
                })
            }),
        }
    };
    let stopped = || {
        prepare
            .render
            .stop
            .as_ref()
            .is_some_and(|stop| stop.is_cancelled())
    };
    let whole = render_document(document, store, files, late, &Place::Final, &half(true))?;
    if whole.image.channels != 3 {
        return Err("the picture was not rendered in color".to_string());
    }
    let size = (whole.image.width, whole.image.height);
    let kept = whole.kept;
    let peak = whole.peak.max(1.0);
    let (picture, factor) = smaller_part(&whole.image.data, size, kept, prepare.side, peak)?;
    let picture = as_video_shows(picture, peak);
    let not_drawn = whole.not_drawn;
    drop(whole.image);
    let starless = render_document(
        &starless_document,
        store,
        files,
        late,
        &Place::Final,
        &half(false),
    )?;
    let (starless, _) = smaller_part(&starless.image.data, size, kept, prepare.side, peak)?;
    // Both on the same curve, so the stars are their difference alone.
    let starless = as_video_shows(starless, peak);
    let stars = unscreened(&picture, &starless);
    drop(picture);

    let wcs = picture_wcs(prepare.sources, size.0, size.1)
        .map_err(|why| format!("the picture's place on the sky is not known: {why}"))?;
    let wcs = wcs_of_smaller(
        &wcs_of_part(&wcs, kept[0] as f64, kept[1] as f64),
        factor as f64,
    );
    let given =
        |source: &psf_studio_core::calibration::GaiaSource| source.given().map(Path::to_path_buf);
    // The planes a person gave a distance keep it.
    let distance_overrides = document
        .depth
        .iter()
        .flat_map(|depth| &depth.planes)
        .filter(|plane| plane.basis == "given")
        .filter_map(|plane| {
            Some(seiza_parallax::DistanceOverride {
                object: plane.object.clone()?,
                distance_pc: plane.distance_pc,
            })
        })
        .collect();
    let options = ParallaxOptions {
        scene: SceneOptions {
            auto_planes: true,
            online: prepare.online,
            objects: given(prepare.catalogs.objects),
            object_distances: given(prepare.catalogs.object_distances),
            star_distances: given(prepare.catalogs.star_distances),
            distance_overrides,
            ..SceneOptions::default()
        },
        // The scene is filmed anew for the document's stops.
        video: VideoOptions::default(),
    };
    let (mut warnings, mut notes) = (Vec::new(), Vec::new());
    let mut report = |event: Event| match event {
        Event::Warning(words) => warnings.push(words.to_string()),
        Event::Note(words) => notes.push(words.to_string()),
        Event::Frame { .. } => {}
    };
    let parallax = Parallax::prepare(&starless, &stars, &wcs, &options, &mut report, &stopped)
        .map_err(|error| match error {
            seiza_parallax::pipeline::Error::NoDistance => {
                "neither the object catalog nor Gaia's star distances place this picture's main \
                 nebula, so nothing can be placed in front of it. Install Object catalog, Object \
                 distances and Star distances in Settings, under Catalogs and models."
                    .to_string()
            }
            seiza_parallax::pipeline::Error::Stopped => "stopped".to_string(),
            other => other.to_string(),
        })?;
    Ok(VideoScene {
        parallax,
        factor,
        origin: [kept[0], kept[1]],
        picture: (kept[2], kept[3]),
        side: prepare.side,
        notes,
        warnings,
        not_drawn,
    })
}

/// A picture in the working space as an SDR video shows it: in sRGB, which
/// players take a video tagged BT.709 to be in, from 0 to 1. Values above
/// SDR white, up to `peak`, roll off into the top of the range as they do
/// in a preview, so an HDR picture's highlights keep their shape.
fn as_video_shows(image: image::Rgb32FImage, peak: f32) -> image::Rgb32FImage {
    let (width, height) = image.dimensions();
    let mut values = image.into_raw();
    if peak > 1.0 {
        for value in &mut values {
            *value = crate::export::roll_off(*value, peak);
        }
    }
    let values = crate::export::for_display(&values, seiza_compose::space::OutputSpace::Srgb)
        .into_iter()
        .map(|value| value.clamp(0.0, 1.0))
        .collect();
    image::Rgb32FImage::from_raw(width, height, values).expect("as many samples as before")
}

/// The stars of `picture` over `starless`: for each sample, what a screen
/// blend over the starless sample needs to give the picture's.
fn unscreened(picture: &image::Rgb32FImage, starless: &image::Rgb32FImage) -> image::Rgb32FImage {
    let data = picture
        .as_raw()
        .iter()
        .zip(starless.as_raw())
        .map(|(&picture, &starless)| {
            // A star cannot darken the picture, and nothing shows over
            // a starless sample that is white already.
            if starless >= 1.0 || picture <= starless {
                0.0
            } else {
                (1.0 - (1.0 - picture) / (1.0 - starless)).clamp(0.0, 1.0)
            }
        })
        .collect();
    image::Rgb32FImage::from_raw(picture.width(), picture.height(), data)
        .expect("as many samples as the picture has")
}

/// How a film is drawn: for the canvas, small and quick, or as the
/// document asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilmSize {
    /// The document's frame.
    Whole,
    /// The document's frame made smaller to fit inside this many pixels
    /// on its longer side, and drawn at standard quality.
    Preview(usize),
}

impl VideoScene {
    /// A place in the document's pixels as a place in the scene's.
    fn in_scene(&self, at: [f32; 2]) -> (f64, f64) {
        let factor = self.factor as f64;
        // A scene pixel's center lies between the pixels it is made of.
        let shift = (factor - 1.0) / 2.0;
        (
            (f64::from(at[0]) - self.origin[0] as f64 - shift) / factor,
            (f64::from(at[1]) - self.origin[1] as f64 - shift) / factor,
        )
    }

    /// A place in the scene's pixels as a place in the document's.
    fn in_document(&self, (x, y): (f64, f64)) -> [f32; 2] {
        let factor = self.factor as f64;
        let shift = (factor - 1.0) / 2.0;
        [
            (x * factor + shift + self.origin[0] as f64) as f32,
            (y * factor + shift + self.origin[1] as f64) as f32,
        ]
    }

    /// The main nebula's distance, in parsecs, and how it was found.
    pub fn nebula(&self) -> (f64, String) {
        let summary = self.parallax.summary();
        (
            summary.background_distance_pc,
            summary.background_basis.clone(),
        )
    }

    /// How many stars fly at distances of their own, and the names and
    /// distances of the depth planes.
    pub fn depths(&self) -> (usize, Vec<(String, f64)>) {
        let summary = self.parallax.summary();
        (
            summary.flying_stars,
            summary
                .planes
                .iter()
                .map(|plane| (plane.name.clone(), plane.distance_pc))
                .collect(),
        )
    }

    /// The frame of `video` at `size`, in pixels.
    pub fn frame_size(&self, video: &ParallaxVideo, size: FilmSize) -> (usize, usize) {
        let whole = video.frame.size(self.picture);
        match size {
            FilmSize::Whole => whole,
            FilmSize::Preview(side) => {
                let scale = (side as f64 / whole.0.max(whole.1) as f64).min(1.0);
                let even =
                    |length: usize| (((length as f64 * scale) / 2.0).round() as usize * 2).max(16);
                (even(whole.0), even(whole.1))
            }
        }
    }

    fn options(&self, video: &ParallaxVideo, size: FilmSize) -> VideoOptions {
        let tour = video
            .stops
            .iter()
            .map(|stop| TourStop {
                pull_back_to_whole_image: stop.pull_back,
                focus: stop.aim.map(|aim| self.in_scene(aim)),
                dolly: f64::from(stop.fly_in),
                zoom: f64::from(stop.zoom),
                rotate_deg: f64::from(stop.turn),
                pan: f64::from(stop.pan),
                travel: f64::from(stop.travel),
                hold: f64::from(stop.hold),
                spin_deg: f64::from(stop.spin),
                push: f64::from(stop.push),
                title: stop.title.clone(),
                card: None,
                depth_pc: stop.depth_pc,
            })
            .collect();
        VideoOptions {
            tour,
            tour_loop: video.looped,
            tour_titles: video.titles,
            overlay: video.labels,
            watermark: video.watermark.clone(),
            quality: if video.fine && size == FilmSize::Whole {
                Quality::High
            } else {
                Quality::Standard
            },
            size: self.frame_size(video, size),
            fps: video.fps,
            ..VideoOptions::default()
        }
    }

    /// Fits a camera to `video`'s stops. Nothing of the scene is prepared
    /// again. `stopped` is asked through the fit.
    pub fn film(
        &self,
        video: &ParallaxVideo,
        size: FilmSize,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Film, String> {
        let options = self.options(video, size);
        let (mut warnings, mut notes) = (Vec::new(), Vec::new());
        let mut report = |event: Event| match event {
            Event::Warning(words) => warnings.push(words.to_string()),
            Event::Note(words) => notes.push(words.to_string()),
            Event::Frame { .. } => {}
        };
        let parallax = self
            .parallax
            .reconfigure(&options, &mut report, stopped)
            .map_err(|error| error.to_string())?;
        Ok(Film {
            parallax,
            notes,
            warnings,
        })
    }

    /// A tour of the catalog's objects on the picture, as Seiza plans it
    /// for `video`'s frame: from the whole picture to each object and
    /// back. `objects` is how many to visit; `None` is every one worth a
    /// visit.
    pub fn planned_tour(
        &self,
        video: &ParallaxVideo,
        objects: Option<usize>,
    ) -> Result<Vec<VideoStop>, String> {
        let auto = AutoTour {
            targets: objects,
            ..AutoTour::default()
        };
        let planned = self
            .parallax
            .plan_tour(&auto, self.frame_size(video, FilmSize::Whole))
            .map_err(|error| error.to_string())?;
        Ok(planned
            .stops
            .into_iter()
            .map(|planned| {
                let stop = planned.stop;
                // A planned stop reads as a person would set it: a whole
                // percent, a tenth of a second or of a degree.
                let to = |value: f64, steps: f64| ((value * steps).round() / steps) as f32;
                VideoStop {
                    id: Uuid::new_v4(),
                    aim: stop
                        .focus
                        .map(|focus| self.in_document(focus).map(f32::round)),
                    fly_in: to(stop.dolly, 100.0),
                    zoom: to(stop.zoom, 100.0),
                    turn: to(stop.rotate_deg, 10.0),
                    travel: to(stop.travel, 10.0),
                    hold: to(stop.hold, 10.0),
                    spin: stop.spin_deg as f32,
                    push: stop.push as f32,
                    pan: stop.pan as f32,
                    pull_back: stop.pull_back_to_whole_image,
                    title: stop.title.or(planned.name),
                    depth_pc: stop.depth_pc,
                }
                .within_limits()
            })
            .collect())
    }
}

/// A scene with a camera fitted to a video's stops.
pub struct Film {
    parallax: Parallax,
    /// What Seiza changed of the stops so the camera stays inside the
    /// picture, in its words.
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
}

/// Where a video is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoFile {
    /// A video file through the ffmpeg `program`: MP4, MOV or Matroska by
    /// the file's extension, as H.264, or as HEVC when `hevc` is true.
    Ffmpeg {
        program: PathBuf,
        file: PathBuf,
        hevc: bool,
    },
    /// Numbered PNG files, `frame-00000.png` onward, in a folder.
    Frames { folder: PathBuf },
}

/// The ffmpeg on this computer: on the `PATH`, or where Homebrew and
/// MacPorts install it, which an app opened from the Finder does not have
/// on its `PATH`.
pub fn ffmpeg_program() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    let usual = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/usr/bin",
    ]
    .map(PathBuf::from);
    on_path
        .into_iter()
        .chain(usual)
        .map(|folder| folder.join(name))
        .find(|program| program.is_file() && FfmpegSink::available(program))
}

impl Film {
    pub fn frames(&self) -> usize {
        self.parallax.frames()
    }

    pub fn fps(&self) -> u32 {
        self.parallax.fps()
    }

    /// The frame's width and height, in pixels.
    pub fn size(&self) -> (usize, usize) {
        self.parallax.size()
    }

    /// The video's length, in seconds.
    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.fps().max(1))
    }

    /// When the camera reaches each stop and leaves it, in seconds from
    /// the start. A looped video has one more than the document's stops:
    /// its return to the first.
    pub fn stop_times(&self) -> Vec<(f64, f64)> {
        self.parallax.shot().stop_times()
    }

    /// The frame nearest `seconds` from the start.
    pub fn frame_at(&self, seconds: f64) -> usize {
        let frame = (seconds.max(0.0) * f64::from(self.fps())).round() as usize;
        frame.min(self.frames().saturating_sub(1))
    }

    /// Frame `index` as display red, green and blue, 8 bits each, with
    /// its width and height.
    pub fn frame(&self, index: usize) -> (usize, usize, Vec<u8>) {
        let image = self
            .parallax
            .frame(index.min(self.frames().saturating_sub(1)));
        (
            image.width() as usize,
            image.height() as usize,
            image.into_raw(),
        )
    }

    /// The pixel of the document, on the main nebula, that frame `index`
    /// shows at `at`: a place in the frame as shares of its width and
    /// height, from its top left corner.
    pub fn aim_at(&self, scene: &VideoScene, index: usize, at: [f64; 2]) -> [f32; 2] {
        let (width, height) = self.size();
        let shot = self.parallax.shot();
        let view = shot.view(self.parallax.scene(), index);
        let distance = self.parallax.scene().background_distance_pc;
        scene.in_document(view.unproject(at[0] * width as f64, at[1] * height as f64, distance))
    }

    /// Where frame `index` shows the document pixel `aim` on the main
    /// nebula, as shares of the frame's width and height. `None` when the
    /// camera has passed it.
    pub fn where_shown(&self, scene: &VideoScene, index: usize, aim: [f32; 2]) -> Option<[f64; 2]> {
        let (width, height) = self.size();
        let view = self.parallax.shot().view(self.parallax.scene(), index);
        let (x, y) = scene.in_scene(aim);
        let distance = self.parallax.scene().background_distance_pc;
        let (u, v, _) = view.project(x, y, distance)?;
        Some([u / width as f64, v / height as f64])
    }

    /// Draws every frame and writes the video to `file`. `progress` hears
    /// how many frames of the total are written; `stopped` is asked
    /// before each frame. A video file that is stopped or fails is removed;
    /// the PNG frames written before a stop stay in their folder.
    pub fn write(
        &self,
        file: &VideoFile,
        progress: &mut dyn FnMut(usize, usize),
        stopped: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let settings = self.parallax.video_settings();
        let sink: Box<dyn FrameSink> = match file {
            VideoFile::Ffmpeg {
                program,
                file,
                hevc,
            } => {
                let codec = if *hevc { Codec::Hevc } else { Codec::H264 };
                FfmpegSink::check(program, file, codec).map_err(|error| error.to_string())?;
                Box::new(
                    FfmpegSink::start(program, file, settings, codec)
                        .map_err(|error| error.to_string())?,
                )
            }
            VideoFile::Frames { folder } => {
                Box::new(PngSequence::new(folder, settings).map_err(|error| error.to_string())?)
            }
        };
        let mut report = |event: Event| {
            if let Event::Frame { done, total } = event {
                progress(done, total);
            }
        };
        self.parallax
            .render(sink, &mut report, stopped)
            .map_err(|error| match error {
                seiza_parallax::pipeline::Error::Stopped => "stopped".to_string(),
                other => other.to_string(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stars_are_what_a_screen_blend_needs_over_the_starless_picture() {
        let image = |values: [f32; 6]| image::Rgb32FImage::from_raw(2, 1, values.to_vec()).unwrap();
        let starless = image([0.2, 0.5, 0.0, 1.0, 0.4, 0.3]);
        let stars_were = [0.5, 0.0, 1.0, 0.7, 0.25, 0.0];
        // The picture is the stars screened over the starless picture.
        let mut picture = [0.0; 6];
        for at in 0..6 {
            picture[at] = 1.0 - (1.0 - starless.as_raw()[at]) * (1.0 - stars_were[at]);
        }
        let stars = unscreened(&image(picture), &starless);
        for (at, (&found, was)) in stars.as_raw().iter().zip(stars_were).enumerate() {
            // Over white nothing shows, so no star is found there.
            let expected = if starless.as_raw()[at] >= 1.0 {
                0.0
            } else {
                was
            };
            assert!((found - expected).abs() < 1e-6, "sample {at}: {found}");
        }
        // A picture darker than its starless version has no stars there.
        let darker = unscreened(&image([0.1; 6]), &image([0.3; 6]));
        assert!(darker.as_raw().iter().all(|&value| value == 0.0));
    }

    #[test]
    fn a_video_shows_the_picture_in_srgb_with_hdr_highlights_rolled_off() {
        let image = |values: [f32; 6]| image::Rgb32FImage::from_raw(2, 1, values.to_vec()).unwrap();
        // Gray is gray in every space, and SDR values keep their level.
        let sdr = as_video_shows(image([0.5, 0.5, 0.5, 0.0, 0.0, 0.0]), 1.0);
        for value in &sdr.as_raw()[..3] {
            assert!((value - 0.5).abs() < 1e-3, "{value}");
        }
        assert!(sdr.as_raw()[3..].iter().all(|value| value.abs() < 1e-6));
        // A saturated working-space red is outside sRGB: it stays inside
        // 0 to 1 rather than being written as the working space's values.
        let red = as_video_shows(image([0.8, 0.1, 0.1, 0.0, 0.0, 0.0]), 1.0);
        assert!(red.as_raw().iter().all(|value| (0.0..=1.0).contains(value)));
        assert!(red.as_raw()[0] > 0.8, "{:?}", red.as_raw());
        // Above SDR white the values rise to 1 at the peak, in order.
        let hdr = as_video_shows(image([2.0, 2.0, 2.0, 4.0, 4.0, 4.0]), 4.0);
        let (bright, peak) = (hdr.as_raw()[0], hdr.as_raw()[3]);
        assert!(bright > 0.8 && bright < peak, "{bright} {peak}");
        assert!((peak - 1.0).abs() < 1e-3, "{peak}");
    }

    #[test]
    fn a_film_s_source_is_twice_its_frame_and_never_too_small_for_stars() {
        assert_eq!(source_side((1920, 1080)), LEAST_SIDE);
        assert_eq!(source_side((1080, 1920)), LEAST_SIDE);
        assert_eq!(source_side((3840, 2160)), 7680);
    }
}
