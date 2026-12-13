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
//!
//! An SDR picture is filmed in sRGB, as an SDR video shows it. An HDR
//! picture, one with highlights above SDR white, is filmed in the working
//! space with its highlights, so the same scene writes an HDR video
//! ([`VideoFormat::Hdr`]) and, with the highlights rolled off, an SDR
//! one.

use std::path::Path;

use psf_studio_core::sky_objects::{picture_wcs, wcs_of_part, wcs_of_smaller};
use seiza_parallax::tour::Target;
use seiza_parallax::{
    unscreened, AutoTour, DisplayFn, DisplayRange, Event, Parallax, ParallaxOptions, PlannedStop,
    Quality, SceneOptions, TourStop, VideoOptions,
};
use uuid::Uuid;

use crate::depth_planes::{smaller_part, DepthCatalogs};
use crate::interest::{detailed_parts, small_lights, Part};
use crate::render::{
    render_document, LateResults, LayerFiles, Progress, RenderDocument, RenderRegion,
};
use crate::studio_model::{Document, ParallaxVideo, Place, VideoStop};
pub use crate::video_writer::{
    computer_can_write, computer_encoder, computer_extensions, ffmpeg_program, VideoFile,
    VideoFormat, NOT_AN_HDR_PICTURE,
};
use crate::video_writer::{start_writing, Written};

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
    /// The picture's brightest value when it is HDR: above 1, which is SDR
    /// white. The scene is then in the working space and keeps the
    /// highlights. `None` for an SDR picture, whose scene is in sRGB.
    pub hdr_peak: Option<f32>,
    /// What Seiza did and chose as it cut the scene, in its words.
    pub notes: Vec<String>,
    /// What Seiza went without.
    pub warnings: Vec<String>,
    /// What the document asks for that the renders did not have.
    pub not_drawn: Vec<String>,
    /// The light of the picture without its stars, made small, with its
    /// width and height: where the picture's detail is measured.
    detail: (usize, usize, Vec<f32>),
}

/// A place for a planned tour to visit.
#[derive(Clone, Debug, PartialEq)]
pub struct TourPlace {
    /// The pixel of the document at the place's middle.
    pub at: [f32; 2],
    /// How far the place reaches from its middle, in the document's
    /// pixels. The camera flies near enough that it fills about three
    /// fifths of the frame's shorter side.
    pub radius: f32,
    /// The title of the place's stop.
    pub name: Option<String>,
}

/// How a planned tour moves. What is not given is as Seiza plans it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TourPace {
    /// Seconds the camera stays at each place. The first three places
    /// stay half as long again.
    pub hold: Option<f32>,
    /// How much the camera turns and pans on the way: 0 for none, 1 for
    /// Seiza's gentle turns, 2 for twice that.
    pub motion: Option<f32>,
}

impl TourPace {
    /// Seiza's plan for a tour of `targets` objects at this pace.
    fn auto(self, targets: Option<usize>) -> AutoTour {
        let planned = AutoTour::default();
        AutoTour {
            targets,
            hold: self.hold.map_or(planned.hold, f64::from),
            motion: self.motion.map_or(planned.motion, f64::from),
            ..planned
        }
    }
}

/// `places` as Seiza's planner takes the places to visit: in the scene's
/// pixels, which `in_scene` gives for a pixel of the document and of
/// which one is `factor` of the document's across.
///
/// Each is on the main nebula's plane. The order given is the order of
/// worth, which decides the three places that stay longest.
fn place_targets(
    places: &[TourPlace],
    in_scene: impl Fn([f32; 2]) -> (f64, f64),
    factor: f64,
) -> Vec<Target> {
    places
        .iter()
        .enumerate()
        .map(|(at, place)| {
            let (x, y) = in_scene(place.at);
            Target {
                name: place.name.clone().unwrap_or_default(),
                x,
                y,
                radius: f64::from(place.radius.max(0.0)) / factor,
                prominence: 1.0 - at as f64 / places.len() as f64,
                depth: 1.0,
                distance_pc: None,
            }
        })
        .collect()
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
    // An HDR picture is filmed as it is, in the working space, and each
    // frame is converted for the video it is written to. An SDR picture
    // is converted once, here.
    let range = DisplayRange::hdr(peak);
    let filmed = |image: image::Rgb32FImage| {
        if range.is_hdr() {
            image
        } else {
            as_video_shows(image, peak)
        }
    };
    let (picture, factor) = smaller_part(&whole.image.data, size, kept, prepare.side, peak)?;
    let picture = filmed(picture);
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
    let starless = filmed(starless);
    let detail = small_lights(&starless);
    let stars = unscreened(&picture, &starless, range);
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
            // As faint as the installed star distances reach.
            gaia_max_mag: psf_studio_core::calibration::StarDistanceFile::match_magnitude(
                prepare.catalogs.star_distances,
                SceneOptions::default().gaia_max_mag,
            ),
            distance_overrides,
            range,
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
        hdr_peak: range.is_hdr().then_some(range.peak()),
        notes,
        warnings,
        not_drawn,
        detail,
    })
}

/// A picture in the working space as an SDR video shows it: in sRGB, which
/// players take a video tagged BT.709 to be in, from 0 to 1. Values above
/// SDR white, up to `peak`, roll off into the top of the range as they do
/// in a preview, so an HDR picture's highlights keep their shape.
pub(crate) fn as_video_shows(image: image::Rgb32FImage, peak: f32) -> image::Rgb32FImage {
    let (width, height) = image.dimensions();
    use rayon::prelude::*;
    /// Values to a piece of work: enough that handing it out costs little.
    const PIECE: usize = 48 * 1024;
    let mut values = image.into_raw();
    if peak > 1.0 {
        values.par_chunks_mut(PIECE).for_each(|piece| {
            for value in piece {
                *value = crate::export::roll_off(*value, peak);
            }
        });
    }
    let mut values = crate::export::for_display(&values, seiza_compose::space::OutputSpace::Srgb);
    values.par_chunks_mut(PIECE).for_each(|piece| {
        for value in piece {
            *value = value.clamp(0.0, 1.0);
        }
    });
    image::Rgb32FImage::from_raw(width, height, values).expect("as many samples as before")
}

/// A frame of an HDR scene, in the working space with its highlights up
/// to `peak`, as an SDR video shows it: 8 bits of sRGB.
fn sdr_frame(frame: image::Rgb32FImage, peak: f32) -> image::RgbImage {
    let (width, height) = frame.dimensions();
    use rayon::prelude::*;
    let bytes = as_video_shows(frame, peak)
        .into_raw()
        .into_par_iter()
        .map(|value| (value * 255.0 + 0.5) as u8)
        .collect();
    image::RgbImage::from_raw(width, height, bytes).expect("as many samples as the frame has")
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

/// A frame of `whole` pixels drawn at `size`: as it is, or made smaller to
/// fit a preview, with even sides.
pub(crate) fn sized(whole: (usize, usize), size: FilmSize) -> (usize, usize) {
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

    /// How many of the picture's stars the star distances hold, and how
    /// many of those have a measured distance. The other stars fly at one
    /// distance, behind the stars that have their own.
    pub fn measured_stars(&self) -> (usize, usize) {
        let summary = self.parallax.summary();
        (summary.gaia_matches, summary.with_distance)
    }

    /// The frame of `video` at `size`, in pixels.
    pub fn frame_size(&self, video: &ParallaxVideo, size: FilmSize) -> (usize, usize) {
        sized(video.frame.size(self.picture), size)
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
        pace: TourPace,
    ) -> Result<Vec<VideoStop>, String> {
        let planned = self
            .parallax
            .plan_tour(&pace.auto(objects), self.frame_size(video, FilmSize::Whole))
            .map_err(|error| error.to_string())?;
        Ok(self.stops_of(planned.stops))
    }

    /// A tour of `places`, as Seiza plans one of the catalog's objects:
    /// from the whole picture to each place in a short round, and back.
    /// The first three places stay longest.
    ///
    /// Each place is framed as a part of the main nebula. A place on a
    /// cloud in front of it is framed a little wide.
    pub fn planned_tour_of(
        &self,
        video: &ParallaxVideo,
        places: &[TourPlace],
        pace: TourPace,
    ) -> Result<Vec<VideoStop>, String> {
        if places.is_empty() {
            return Err("a tour needs a place to visit".to_string());
        }
        let auto = pace.auto(Some(places.len()));
        auto.check()?;
        let targets = place_targets(places, |at| self.in_scene(at), self.factor as f64);
        let planned = seiza_parallax::tour::plan(
            &targets,
            self.parallax.source_size(),
            self.frame_size(video, FilmSize::Whole),
            &auto,
            1.0,
        );
        // Seiza leaves out a place the whole view already shows. A tour
        // of no place is the whole view twice.
        if planned.iter().all(|stop| stop.stop.focus.is_none()) {
            return Err(
                "each place is as large as the whole picture, so the camera has nowhere to fly to"
                    .to_string(),
            );
        }
        Ok(self.stops_of(planned))
    }

    /// Seiza's planned stops as the document keeps them.
    fn stops_of(&self, planned: Vec<PlannedStop>) -> Vec<VideoStop> {
        planned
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
                    // A place given no name has no title.
                    title: stop.title.or(planned.name).filter(|name| !name.is_empty()),
                    depth_pc: stop.depth_pc,
                }
                .within_limits()
            })
            .collect()
    }

    /// The `count` parts of the picture with the most detail, of the
    /// size a frame shows at `zoom`, the one with most first. The detail
    /// is measured on the picture without its stars, made small, so it
    /// is the nebula's.
    pub fn detailed_parts(&self, zoom: f32, count: usize) -> Vec<Part> {
        let (width, height, lights) = &self.detail;
        let (wide, high) = self.parallax.source_size();
        let factor = self.factor as f32;
        detailed_parts(lights, *width, *height, zoom, count)
            .into_iter()
            .map(|(at, size, score)| Part {
                at: self.in_document((at[0] * wide as f64 - 0.5, at[1] * high as f64 - 0.5)),
                size: [
                    size[0] as f32 * wide as f32 * factor,
                    size[1] as f32 * high as f32 * factor,
                ],
                score,
            })
            .collect()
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

    /// Frame `index` as an SDR display shows it: sRGB red, green and blue,
    /// 8 bits each, with its width and height.
    pub fn frame(&self, index: usize) -> (usize, usize, Vec<u8>) {
        let index = index.min(self.frames().saturating_sub(1));
        let range = self.parallax.range();
        let image = if range.is_hdr() {
            sdr_frame(self.parallax.frame_display(index), range.peak())
        } else {
            self.parallax.frame(index)
        };
        (
            image.width() as usize,
            image.height() as usize,
            image.into_raw(),
        )
    }

    /// The brightest value of an HDR picture's frames, where 1 is SDR
    /// white. `None` for an SDR picture.
    pub fn hdr_peak(&self) -> Option<f32> {
        let range = self.parallax.range();
        range.is_hdr().then(|| range.peak())
    }

    /// Frame `index` of an HDR picture with its highlights, for a display
    /// that shows them: red, green and blue in the working space on the
    /// picture's curve, where 1 is SDR white, with the frame's width and
    /// height. `None` for an SDR picture, which [`Self::frame`] shows in
    /// full.
    pub fn frame_display(&self, index: usize) -> Option<(usize, usize, Vec<f32>)> {
        self.hdr_peak()?;
        let index = index.min(self.frames().saturating_sub(1));
        let image = self.parallax.frame_display(index);
        Some((
            image.width() as usize,
            image.height() as usize,
            image.into_raw(),
        ))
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
    ///
    /// [`VideoFormat::Hdr`] is refused for a picture that is not HDR.
    /// Every other output is SDR, in sRGB, with an HDR picture's
    /// highlights rolled off.
    pub fn write(
        &self,
        file: &VideoFile,
        progress: &mut dyn FnMut(usize, usize),
        stopped: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let settings = self.parallax.video_settings();
        let range = self.parallax.range();
        let mut report = |event: Event| {
            if let Event::Frame { done, total } = event {
                progress(done, total);
            }
        };
        let written = match start_writing(file, settings, range)? {
            Written::Display(sink) => self.parallax.render_display(sink, &mut report, stopped),
            // Each frame of an HDR scene is converted for an SDR video on
            // its way out.
            Written::Bytes(mut sink) if range.is_hdr() => {
                let peak = range.peak();
                let converted = DisplayFn::new(|frame: &image::Rgb32FImage| {
                    sink.push(&sdr_frame(frame.clone(), peak))
                        .map_err(|error| error.to_string())
                });
                self.parallax
                    .render_display(Box::new(converted), &mut report, stopped)
                    .and_then(|()| Ok(sink.finish()?))
            }
            Written::Bytes(sink) => self.parallax.render(sink, &mut report, stopped),
        };
        written.map_err(|error| match error {
            seiza_parallax::pipeline::Error::Stopped => "stopped".to_string(),
            other => other.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn an_hdr_scene_s_frame_is_sdr_in_eight_bits_for_an_sdr_video() {
        // Gray at SDR white's half, a highlight, and the peak.
        let frame =
            image::Rgb32FImage::from_raw(3, 1, vec![0.5, 0.5, 0.5, 1.2, 1.2, 1.2, 1.8, 1.8, 1.8])
                .unwrap();
        let shown = sdr_frame(frame, 1.8);
        let gray = shown.get_pixel(0, 0).0;
        assert!(
            gray.iter().all(|&value| value.abs_diff(128) <= 1),
            "{gray:?}"
        );
        let (bright, peak) = (shown.get_pixel(1, 0)[0], shown.get_pixel(2, 0)[0]);
        assert!(bright > 204 && bright < peak, "{bright} {peak}");
        assert_eq!(peak, 255);
    }

    #[test]
    fn chosen_places_are_planned_as_a_tour_in_the_scene_s_pixels() {
        let places = [
            TourPlace {
                at: [1_200.0, 400.0],
                radius: 160.0,
                name: Some("The rim".to_string()),
            },
            TourPlace {
                at: [300.0, 900.0],
                radius: 80.0,
                name: None,
            },
        ];
        // A scene a quarter of the document's size, which begins at its
        // pixel 100, 60.
        let targets = place_targets(
            &places,
            |at| {
                (
                    f64::from(at[0] - 100.0) / 4.0,
                    f64::from(at[1] - 60.0) / 4.0,
                )
            },
            4.0,
        );
        assert_eq!((targets[0].x, targets[0].y), (275.0, 85.0));
        assert_eq!(targets[0].radius, 40.0);
        assert_eq!(targets[0].name, "The rim");
        assert_eq!(targets[1].name, "");
        assert!(targets[0].prominence > targets[1].prominence);
        assert!(targets.iter().all(|target| target.depth == 1.0));

        // The pace given is Seiza's but for what it sets.
        let pace = TourPace {
            hold: Some(3.0),
            motion: None,
        };
        let auto = pace.auto(Some(2));
        assert_eq!((auto.targets, auto.hold), (Some(2), 3.0));
        assert_eq!(auto.motion, AutoTour::default().motion);
        assert_eq!(TourPace::default().auto(None), AutoTour::default());

        // Seiza plans the whole view, each place, and the whole view
        // again. Between two places far apart it pulls back.
        let planned = seiza_parallax::tour::plan(&targets, (500, 300), (1920, 1080), &auto, 1.0);
        let (first, last) = (&planned[0], &planned[planned.len() - 1]);
        assert!(first.stop.focus.is_none() && last.stop.focus.is_none());
        let visits: Vec<_> = planned
            .iter()
            .filter_map(|stop| Some((stop.name.as_deref()?, stop.stop.hold)))
            .collect();
        assert_eq!(visits.len(), 2);
        assert!(visits.iter().any(|(name, _)| *name == "The rim"));
        // The first places stay half as long again.
        assert!(visits.iter().all(|(_, hold)| *hold == 4.5), "{visits:?}");

        // A place as large as the picture has no view of its own. Seiza
        // then plans the whole view alone, which is no tour.
        let whole = [TourPlace {
            at: [1_100.0, 660.0],
            radius: 4_000.0,
            name: None,
        }];
        let targets = place_targets(
            &whole,
            |at| {
                (
                    f64::from(at[0] - 100.0) / 4.0,
                    f64::from(at[1] - 60.0) / 4.0,
                )
            },
            4.0,
        );
        let planned = seiza_parallax::tour::plan(&targets, (500, 300), (1920, 1080), &auto, 1.0);
        assert!(planned.iter().all(|stop| stop.stop.focus.is_none()));
    }

    #[test]
    fn a_video_format_is_read_back_from_its_key() {
        for format in [VideoFormat::H264, VideoFormat::Hevc, VideoFormat::Hdr] {
            assert_eq!(VideoFormat::from_key(format.key()), Some(format));
        }
        assert_eq!(VideoFormat::from_key("cinema"), None);
        assert_eq!(VideoFormat::default(), VideoFormat::H264);
    }

    #[test]
    fn a_film_s_source_is_twice_its_frame_and_never_too_small_for_stars() {
        assert_eq!(source_side((1920, 1080)), LEAST_SIDE);
        assert_eq!(source_side((1080, 1920)), LEAST_SIDE);
        assert_eq!(source_side((3840, 2160)), 7680);
    }
}
