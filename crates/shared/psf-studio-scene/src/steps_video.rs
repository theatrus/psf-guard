//! A video of a picture's processing: the picture as it was stacked, then
//! with each of its steps, up to the finished picture.
//!
//! The document keeps the video as key frames ([`StepsVideo`]). Each shows
//! the picture up to one step. This module renders the picture each key
//! frame shows, and draws every frame from two of those pictures: the one
//! the video is leaving and the one it is coming to.
//!
//! - **The whole picture up to a step** is the document with every later
//!   step turned off (`Document::shown_up_to`), rendered as an export
//!   renders the document. A channel that no step has stretched yet is
//!   drawn with the automatic stretch the canvas uses, so the first
//!   pictures are not black. The finished picture is the document as it
//!   is. The picture a key frame of a stretch shows first is drawn
//!   without the automatic stretch ([`KeyPicture::Unstretched`]), so the
//!   video goes from the input as it was to the input stretched.
//! - A key frame of one changed setting shows the document with only the
//!   changes up to that one made ([`KeyPicture::SettingsMade`]). The video
//!   lists the settings of a key frame's steps above the title
//!   ([`crate::settings_card`]), and a setting's value moves from its
//!   start to its end as the video comes to the key frame that changes
//!   it.
//! - **What a step edits** is the place a canvas pane shows while a
//!   person edits the step: one input in gray up to the step, or one
//!   layer alone ([`KeyPicture::Place`]). It is rendered as that pane's
//!   view.
//! - **A frame** shows the picture inside the video's frame, whole at a
//!   zoom of 1. A key frame may center another place and magnify. Between
//!   two key frames the view moves and the picture changes: the next one
//!   fades in, or a line crosses the picture with the next one behind it.
//! - **A before** is the picture a key frame shows first, when its
//!   `before` is set: the same view before the key frame's steps. The
//!   video comes to that picture, stays for the before's seconds, and
//!   changes to the picture with the steps without moving.
//! - **Titles and the watermark** are drawn by Seiza, as a fly-through
//!   video's are.
//!
//! The work is in two parts, as a fly-through's is:
//!
//! - [`prepare_steps`] renders the pictures the key frames show and keeps
//!   each small, in 8 bits. It gives a [`StepsScene`], which holds for as
//!   long as the picture's pixels do and the key frames show the same
//!   pictures. A scene for other key frames keeps the pictures the one
//!   before it drew. [`StepsScene::film`] then draws any frame of the
//!   key frames on request, for the preview.
//! - [`write_steps_video`] writes the video file. It renders each picture
//!   at the size the file needs when the video reaches it, and lets it go
//!   once the video has passed it, so a long video needs no more memory
//!   than a short one.
//!
//! An HDR picture is written as HDR with its highlights
//! ([`VideoFormat::Hdr`]). Every other file, and the preview, is SDR in
//! sRGB with the highlights rolled off.

mod comparison;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rayon::prelude::*;
use seiza_parallax::{title_shares, Corner, DisplayRange, Lettering, VideoSettings};
use seiza_stretch::StretchModel;

use crate::interest::{detailed_parts, part_size, Part, Spread, DETAIL_SIDE};
use crate::parallax_video::{
    as_video_shows, sized, FilmSize, VideoFile, VideoFormat, NOT_AN_HDR_PICTURE,
};
use crate::render::{
    pixel_document, LateResults, LayerFiles, OpenedStore, Progress, RenderDocument, RenderRegion,
    Rendered, STOPPED,
};
use crate::settings_card::{CardLine, SettingsCard};
use crate::studio_model::{
    Document, KeyMeasure, KeyPicture, KeySetting, KeysShown, Place, ShownUpTo, StepChange, StepKey,
    StepsVideo, View,
};
use crate::video_writer::{start_writing, Written};
use std::path::Path;

/// What a picture draws an input with that none of its steps has
/// stretched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unstretched {
    /// Nothing more: the finished picture is rendered as an export
    /// renders it.
    AsExported,
    /// The automatic stretch the canvas uses.
    Automatic,
    /// The input as it is ([`KeyPicture::Unstretched`]).
    AsItIs,
}

impl Unstretched {
    /// The view stretch a render of the picture takes.
    fn view_stretch(self) -> Vec<StretchModel> {
        match self {
            Unstretched::AsExported => Vec::new(),
            Unstretched::Automatic => vec![StretchModel::AutoMtf(Default::default())],
            Unstretched::AsItIs => vec![StretchModel::Identity],
        }
    }
}

/// How opaque the watermark is, as a fly-through's.
const WATERMARK_OPACITY: f32 = 0.8;

/// A sample of a picture kept for a video: 8 bits for the preview of an
/// SDR picture, 16 for the preview of an HDR one, and a float for a video
/// file.
pub trait Sample: Copy + Send + Sync + 'static {
    /// The sample as light, where 1 is SDR white.
    fn light(self) -> f32;
    fn of(light: f32) -> Self;
}

impl Sample for u8 {
    fn light(self) -> f32 {
        f32::from(self) / 255.0
    }

    fn of(light: f32) -> Self {
        (light.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    }
}

/// A sample of an HDR picture in 16 bits: 4096 is SDR white, so
/// highlights up to 16 times SDR white are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wide(u16);

impl Wide {
    const WHITE: f32 = 4096.0;
}

impl Sample for Wide {
    fn light(self) -> f32 {
        f32::from(self.0) / Self::WHITE
    }

    fn of(light: f32) -> Self {
        // A value that is not a number is black.
        Self((light.max(0.0) * Self::WHITE + 0.5).min(f32::from(u16::MAX)) as u16)
    }
}

impl Sample for f32 {
    fn light(self) -> f32 {
        self
    }

    fn of(light: f32) -> Self {
        light
    }
}

/// A picture at one size: red, green and blue interleaved.
struct Level<S> {
    width: usize,
    height: usize,
    rgb: Vec<S>,
}

impl<S: Sample> Level<S> {
    /// The color at a place given as shares of the width and the height,
    /// between the four pixels around it.
    fn at(&self, across: f64, down: f64) -> [f32; 3] {
        let x = (across * self.width as f64 - 0.5).clamp(0.0, (self.width - 1) as f64);
        let y = (down * self.height as f64 - 0.5).clamp(0.0, (self.height - 1) as f64);
        let (left, top) = (x as usize, y as usize);
        let (right, bottom) = (
            (left + 1).min(self.width - 1),
            (top + 1).min(self.height - 1),
        );
        let (share_x, share_y) = ((x - left as f64) as f32, (y - top as f64) as f32);
        let pixel = |x: usize, y: usize| {
            let at = (y * self.width + x) * 3;
            [
                self.rgb[at].light(),
                self.rgb[at + 1].light(),
                self.rgb[at + 2].light(),
            ]
        };
        // A place on a pixel's center, as every place is at a zoom of 1,
        // is that pixel.
        if share_x == 0.0 && share_y == 0.0 {
            return pixel(left, top);
        }
        let upper = mixed(pixel(left, top), pixel(right, top), share_x);
        let lower = mixed(pixel(left, bottom), pixel(right, bottom), share_x);
        mixed(upper, lower, share_y)
    }

    /// The picture at half the size: each pixel the mean of four.
    fn halved(&self) -> Self {
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            let rows = [y * 2, (y * 2 + 1).min(self.height - 1)];
            for x in 0..width {
                let columns = [x * 2, (x * 2 + 1).min(self.width - 1)];
                for channel in 0..3 {
                    let mut sum = 0.0;
                    for row in rows {
                        for column in columns {
                            sum += self.rgb[(row * self.width + column) * 3 + channel].light();
                        }
                    }
                    rgb.push(S::of(sum / 4.0));
                }
            }
        }
        Self { width, height, rgb }
    }
}

/// `first` with `share` of `second` in its place.
fn mixed(first: [f32; 3], second: [f32; 3], share: f32) -> [f32; 3] {
    [
        first[0] + (second[0] - first[0]) * share,
        first[1] + (second[1] - first[1]) * share,
        first[2] + (second[2] - first[2]) * share,
    ]
}

/// One of a video's pictures, at the size it is kept at and at each half
/// of that, for a frame that shows it smaller.
pub struct Shown<S> {
    levels: Vec<Level<S>>,
}

/// A picture read at one scale: from the size nearest above the frame's
/// and, between two sizes, from both.
struct Reader<'a, S> {
    fine: &'a Level<S>,
    coarse: Option<(&'a Level<S>, f32)>,
}

impl<S: Sample> Reader<'_, S> {
    fn at(&self, across: f64, down: f64) -> [f32; 3] {
        let fine = self.fine.at(across, down);
        match self.coarse {
            Some((coarse, share)) => mixed(fine, coarse.at(across, down), share),
            None => fine,
        }
    }
}

impl<S: Sample> Shown<S> {
    /// The picture kept at `values`' size and at `levels` sizes in all,
    /// each half the one before.
    fn new(width: usize, height: usize, values: &[f32], levels: usize) -> Self {
        let mut all = vec![Level {
            width,
            height,
            rgb: values.iter().map(|value| S::of(*value)).collect(),
        }];
        while all.len() < levels.max(1) {
            let last = all.last().expect("the picture's own size");
            if last.width.max(last.height) <= 1 {
                break;
            }
            all.push(last.halved());
        }
        Self { levels: all }
    }

    /// The size the picture is kept at.
    fn size(&self) -> Option<(usize, usize)> {
        self.levels.first().map(|level| (level.width, level.height))
    }

    /// A reader for a frame that draws the whole picture `across` pixels
    /// wide.
    fn reader(&self, across: f64) -> Reader<'_, S> {
        // How many of the picture's pixels one of the frame's covers.
        let covered = self.levels[0].width as f64 / across.max(f64::EPSILON);
        let depth = covered.log2().clamp(0.0, (self.levels.len() - 1) as f64);
        let fine = depth.floor() as usize;
        let share = (depth - fine as f64) as f32;
        Reader {
            fine: &self.levels[fine],
            coarse: (share > 1e-3)
                .then(|| self.levels.get(fine + 1).map(|level| (level, share)))
                .flatten(),
        }
    }
}

/// One of a preview's pictures. Every picture of a scene is kept alike:
/// an SDR picture's as an SDR video shows them, and an HDR picture's in
/// the working space with their highlights.
#[derive(Clone)]
enum Picture {
    Sdr(Arc<Shown<u8>>),
    Hdr(Arc<Shown<Wide>>),
}

impl Picture {
    /// The long side the picture is kept at, in pixels.
    fn long_side(&self) -> usize {
        let side =
            |level: Option<(usize, usize)>| level.map_or(0, |(width, height)| width.max(height));
        match self {
            Picture::Sdr(shown) => side(shown.size()),
            Picture::Hdr(shown) => side(shown.size()),
        }
    }

    /// The size the picture is kept at.
    fn size(&self) -> (usize, usize) {
        match self {
            Picture::Sdr(shown) => shown.size(),
            Picture::Hdr(shown) => shown.size(),
        }
        .unwrap_or_default()
    }

    /// The color of each pixel of the picture `width` across and `height`
    /// down, each of red, green and blue held to white.
    ///
    /// A size the picture is kept at is read as it is. Any other is read
    /// as a frame of that size reads the picture.
    fn colors(&self, width: usize, height: usize) -> Vec<[f32; 3]> {
        fn light(rgb: [f32; 3]) -> [f32; 3] {
            rgb.map(|value| value.clamp(0.0, 1.0))
        }
        fn of<S: Sample>(shown: &Shown<S>, width: usize, height: usize) -> Vec<[f32; 3]> {
            let kept = shown
                .levels
                .iter()
                .find(|level| (level.width, level.height) == (width, height));
            if let Some(level) = kept {
                return level
                    .rgb
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|rgb| light(rgb.map(Sample::light)))
                    .collect();
            }
            let reader = shown.reader(width as f64);
            let mut colors = Vec::with_capacity(width * height);
            for y in 0..height {
                let down = (y as f64 + 0.5) / height as f64;
                for x in 0..width {
                    colors.push(light(reader.at((x as f64 + 0.5) / width as f64, down)));
                }
            }
            colors
        }
        match self {
            Picture::Sdr(shown) => of(shown, width, height),
            Picture::Hdr(shown) => of(shown, width, height),
        }
    }

    /// Whether the two are one picture in memory.
    fn same(&self, other: &Picture) -> bool {
        match (self, other) {
            (Picture::Sdr(one), Picture::Sdr(other)) => Arc::ptr_eq(one, other),
            (Picture::Hdr(one), Picture::Hdr(other)) => Arc::ptr_eq(one, other),
            _ => false,
        }
    }

    /// Draws one frame from this picture and, on the way to the next
    /// key frame, from `to`: see [`draw`].
    fn draw(
        &self,
        out: &mut [f32],
        geometry: &Geometry,
        shot: &Shot,
        change: StepChange,
        to: Option<&Picture>,
    ) {
        match (self, to) {
            (Picture::Sdr(from), Some(Picture::Sdr(to))) => {
                draw(
                    out,
                    geometry,
                    shot,
                    change,
                    from.as_ref(),
                    Some(to.as_ref()),
                );
            }
            (Picture::Hdr(from), Some(Picture::Hdr(to))) => {
                draw(
                    out,
                    geometry,
                    shot,
                    change,
                    from.as_ref(),
                    Some(to.as_ref()),
                );
            }
            (Picture::Sdr(from), _) => draw(out, geometry, shot, change, from.as_ref(), None),
            (Picture::Hdr(from), _) => draw(out, geometry, shot, change, from.as_ref(), None),
        }
    }
}

/// How a picture's values are kept for a video.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Light {
    /// In sRGB from 0 to 1, as an SDR video shows it. Values above SDR
    /// white, up to `peak`, are rolled off.
    Sdr { peak: f32 },
    /// In the working space with its highlights, up to `peak`.
    Hdr { peak: f32 },
}

impl Light {
    fn peak(self) -> f32 {
        match self {
            Light::Sdr { peak } | Light::Hdr { peak } => peak.max(1.0),
        }
    }
}

/// The part of an interleaved RGB image `part` gives as x, y, width and
/// height, made `target` pixels in size: each pixel the mean of the part
/// of the image it covers, with a pixel it covers in part counted by that
/// part. Values are kept from 0 to `most`, and a value that is not a
/// number counts as 0.
fn resized(
    rgb: &[f32],
    width: usize,
    [left, top, part_width, part_height]: [usize; 4],
    (target_width, target_height): (usize, usize),
    most: f32,
) -> Vec<f32> {
    // For each pixel of the target along one side, the first pixel of the
    // part it covers and the share of its light each one gives.
    let covered = |length: usize, target: usize| -> Vec<(usize, Vec<f32>)> {
        let ratio = length as f64 / target as f64;
        (0..target)
            .map(|at| {
                let (from, to) = (at as f64 * ratio, (at + 1) as f64 * ratio);
                let first = (from.floor() as usize).min(length - 1);
                let last = (to.ceil() as usize).clamp(first + 1, length);
                let shares = (first..last)
                    .map(|pixel| {
                        let part = (to.min((pixel + 1) as f64) - from.max(pixel as f64)).max(0.0);
                        (part / (to - from)) as f32
                    })
                    .collect();
                (first, shares)
            })
            .collect()
    };
    let columns = covered(part_width, target_width);
    let rows = covered(part_height, target_height);
    let mut small = vec![0.0_f32; target_width * target_height * 3];
    small
        .par_chunks_mut(target_width * 3)
        .zip(rows.par_iter())
        .for_each(|(out, (first_row, row_shares))| {
            for (row, row_share) in row_shares.iter().enumerate() {
                let start = ((top + first_row + row) * width + left) * 3;
                let line = &rgb[start..start + part_width * 3];
                for (pixel, (first, shares)) in out.as_chunks_mut::<3>().0.iter_mut().zip(&columns)
                {
                    for (column, share) in shares.iter().enumerate() {
                        let at = (first + column) * 3;
                        for channel in 0..3 {
                            let value = line[at + channel];
                            if value.is_finite() {
                                pixel[channel] += value.clamp(0.0, most) * share * row_share;
                            }
                        }
                    }
                }
            }
        });
    small
}

/// The picture a render gave, kept `target` pixels in size as `light`
/// says, at `levels` sizes.
fn shown<S: Sample>(
    rendered: &Rendered,
    target: (usize, usize),
    light: Light,
    levels: usize,
) -> Result<Shown<S>, String> {
    let image = &rendered.image;
    let [left, top, width, height] = rendered.kept;
    let inside = left + width <= image.width && top + height <= image.height;
    if image.channels != 3 || width == 0 || height == 0 || !inside {
        return Err("the picture was not rendered in color".to_string());
    }
    let values = resized(
        &image.data,
        image.width,
        rendered.kept,
        target,
        light.peak(),
    );
    let values = match light {
        Light::Sdr { peak } => {
            let image = image::Rgb32FImage::from_raw(target.0 as u32, target.1 as u32, values)
                .ok_or("the picture is too large for a video")?;
            as_video_shows(image, peak.max(1.0)).into_raw()
        }
        Light::Hdr { .. } => values,
    };
    Ok(Shown::new(target.0, target.1, &values, levels))
}

/// One picture a video shows, as the document and the view that render
/// it.
struct Variant {
    comparison: Option<ShownUpTo>,
    document: Document,
    /// What of the document the picture shows: the final picture, or a
    /// place of the canvas.
    view: View,
    /// What it is, for a line that says what is being rendered.
    name: String,
    /// What an input it has not stretched is drawn with.
    unstretched: Unstretched,
}

/// The picture every scene and every video file has: the document as it
/// is.
const FINISHED: KeyPicture = KeyPicture::Whole(ShownUpTo::Finished);

impl Variant {
    /// A brightness mask depends on the composite immediately below the
    /// adjustment. The canvas mask view only draws static coverage.
    fn render(
        &self,
        opened: &mut OpenedStore,
        options: &RenderDocument,
    ) -> Result<Rendered, String> {
        use crate::studio_model::Subject;
        if let Some(shows) = self.comparison {
            return comparison::render(&self.document, shows, opened, options);
        }
        let stretch = self.unstretched.view_stretch();
        let layers = self.document.layers();
        if let Subject::LayerMask(id) = self.view.subject
            && let Some(at) = layers.iter().position(|layer| layer.id == id)
            && let Some(range) = crate::scene::range_of(&layers[at].mask)
        {
            let view = self
                .document
                .view_beneath_layer(at)
                .ok_or_else(|| format!("No picture beneath {}", layers[at].name))?;
            let mut rendered = opened.render(&self.document, &view, &stretch, options)?;
            rendered.image.data.par_chunks_exact_mut(3).for_each(|rgb| {
                let weight =
                    range.weight(crate::canvas::WORKING_SPACE.luma([rgb[0], rgb[1], rgb[2]]));
                rgb.fill(weight);
            });
            rendered.gray = true;
            return Ok(rendered);
        }
        opened.render(&self.document, &self.view, &stretch, options)
    }
}

/// The pictures `wanted` are drawn from, each once: the finished picture
/// first, whether or not it is wanted, then the others. Two that render
/// the same are one. The second list is each wanted picture's place in
/// the first.
fn variants(document: &Document, wanted: &[KeyPicture]) -> (Vec<Variant>, Vec<usize>) {
    let finished = Place::Final.view();
    let mut pictures = vec![Variant {
        comparison: None,
        document: document.clone(),
        view: finished.clone(),
        name: "the finished picture".to_string(),
        unstretched: Unstretched::AsExported,
    }];
    let whole = pixel_document(document);
    // What each picture is rendered from. A picture of the whole document
    // is the finished picture whichever of the two it is asked as, and
    // one drawn without the automatic stretch is a picture of its own.
    let mut drawn = vec![(whole.clone(), finished.clone(), false)];
    let points = document.step_points();
    let places = wanted
        .iter()
        .map(|picture| {
            let (picture, unstretched) = match picture {
                KeyPicture::Unstretched(picture) => (picture.as_ref(), Unstretched::AsItIs),
                picture => (picture, Unstretched::Automatic),
            };
            // A picture of some changed settings is of the document with
            // the others as a new step has them.
            let (picture, as_started) = match picture {
                KeyPicture::SettingsMade {
                    picture,
                    steps,
                    made,
                } => (
                    picture.as_ref(),
                    Some(document.with_setting_changes(steps, *made as usize)),
                ),
                picture => (picture, None),
            };
            let document = as_started.as_ref().unwrap_or(document);
            let (variant, pixels) = match picture {
                // The finished picture is the document as it is, and one
                // inside another is not made.
                KeyPicture::Whole(ShownUpTo::Finished)
                | KeyPicture::Unstretched(_)
                | KeyPicture::SettingsMade { .. } => return 0,
                KeyPicture::Comparison(shows) => (
                    Variant {
                        comparison: Some(*shows),
                        document: document.clone(),
                        view: finished.clone(),
                        name: "Comparison".into(),
                        unstretched,
                    },
                    serde_json::json!({"comparison":shows}),
                ),
                KeyPicture::Stars { layer, up_to } => {
                    let earlier = document.shown_up_to(*up_to);
                    let pixels = pixel_document(&earlier);
                    let place = Place::Layer {
                        layer: *layer,
                        alone: true,
                    };
                    (
                        Variant {
                            comparison: None,
                            document: earlier,
                            view: place.view(),
                            name: place.name(document),
                            unstretched,
                        },
                        pixels,
                    )
                }
                KeyPicture::Whole(shows) => {
                    let earlier = document.shown_up_to(*shows);
                    let name = match shows {
                        ShownUpTo::Step(step) => points
                            .iter()
                            .find(|point| point.steps.contains(step))
                            .map_or("a step".to_string(), |point| point.name.clone()),
                        _ => "the stacked picture".to_string(),
                    };
                    let pixels = pixel_document(&earlier);
                    (
                        Variant {
                            comparison: None,
                            document: earlier,
                            view: finished.clone(),
                            name,
                            unstretched,
                        },
                        pixels,
                    )
                }
                // A place is of the document as it is: its view leaves
                // out the steps after it.
                KeyPicture::Place(place) => (
                    Variant {
                        comparison: None,
                        document: document.clone(),
                        view: place.view(),
                        name: place.name(document),
                        unstretched,
                    },
                    match &as_started {
                        Some(document) => pixel_document(document),
                        None => whole.clone(),
                    },
                ),
            };
            let key = (
                pixels,
                variant.view.clone(),
                unstretched == Unstretched::AsItIs,
            );
            match drawn.iter().position(|other| *other == key) {
                Some(at) => at,
                None => {
                    drawn.push(key);
                    pictures.push(variant);
                    pictures.len() - 1
                }
            }
        })
        .collect();
    (pictures, places)
}

/// How much the video magnifies each of the pictures [`variants`] gave:
/// the largest of `zooms`, one for each wanted picture, among the wanted
/// pictures at each of `places`, and 1 at least.
fn magnified(count: usize, places: &[usize], zooms: &[f32]) -> Vec<f32> {
    let mut most = vec![1.0_f32; count];
    for (place, zoom) in places.iter().zip(zooms) {
        if let Some(most) = most.get_mut(*place)
            && zoom.is_finite()
        {
            *most = most.max(*zoom);
        }
    }
    most
}

/// The long side a preview keeps a picture at when a key frame magnifies
/// it `zoom` times and its other pictures are kept `side` long: `side` up
/// to a zoom of 2, twice that up to 4, and three times beyond. The steps
/// are few, so a zoom that changes a little keeps the picture it has.
fn magnified_side(side: usize, zoom: f32) -> usize {
    side * match zoom {
        zoom if zoom <= 2.0 => 1,
        zoom if zoom <= 4.0 => 2,
        _ => 3,
    }
}

/// The size a picture of `picture` pixels is kept at for a preview whose
/// pictures are `side` on their long side.
fn kept_size(picture: (usize, usize), side: usize) -> (usize, usize) {
    let (width, height) = picture;
    let scale = (side.max(16) as f64 / width.max(height).max(1) as f64).min(1.0);
    let side = |length: usize| ((length as f64 * scale).round() as usize).max(1);
    (side(width), side(height))
}

/// Where the picture lies in the document, and the frame it is shown in.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    /// Where the picture begins in the document, in its pixels.
    origin: [usize; 2],
    /// The picture's size, in the document's pixels.
    picture: (usize, usize),
    /// The frame's size.
    frame: (usize, usize),
}

impl Geometry {
    /// The frame's pixels the whole picture is across and down at a zoom
    /// of 1, where it fits inside the frame.
    fn fit(&self) -> (f64, f64) {
        let (width, height) = (self.picture.0.max(1) as f64, self.picture.1.max(1) as f64);
        let scale = (self.frame.0 as f64 / width).min(self.frame.1 as f64 / height);
        (width * scale, height * scale)
    }

    /// A place in the document's pixels as shares of the picture's width
    /// and height. `None` is the picture's middle.
    fn share(&self, aim: Option<[f32; 2]>) -> [f64; 2] {
        match aim {
            None => [0.5, 0.5],
            Some([x, y]) => [
                ((f64::from(x) + 0.5 - self.origin[0] as f64) / self.picture.0.max(1) as f64)
                    .clamp(0.0, 1.0),
                ((f64::from(y) + 0.5 - self.origin[1] as f64) / self.picture.1.max(1) as f64)
                    .clamp(0.0, 1.0),
            ],
        }
    }

    /// [`Self::share`] the other way.
    fn in_document(&self, share: [f64; 2]) -> [f32; 2] {
        [
            (share[0] * self.picture.0 as f64 - 0.5 + self.origin[0] as f64) as f32,
            (share[1] * self.picture.1 as f64 - 0.5 + self.origin[1] as f64) as f32,
        ]
    }

    /// `center` moved so that a frame at `zoom` shows nothing beyond the
    /// picture's edge. A side the frame shows whole is centered.
    fn inside(&self, center: [f64; 2], zoom: f64) -> [f64; 2] {
        let (across, down) = self.fit();
        let along = |center: f64, fit: f64, frame: usize| {
            // The share of the picture's side the frame shows.
            let seen = frame as f64 / (fit * zoom);
            if seen >= 1.0 {
                0.5
            } else {
                center.clamp(seen / 2.0, 1.0 - seen / 2.0)
            }
        };
        [
            along(center[0], across, self.frame.0),
            along(center[1], down, self.frame.1),
        ]
    }

    /// The size a picture is kept at for frames that magnify it up to
    /// `sharp` times without showing its pixels: that many times its size
    /// in the frame, and never more than its own.
    fn kept(&self, sharp: f64) -> (usize, usize) {
        let (across, down) = self.fit();
        let (width, height) = (
            (across * sharp).round().max(1.0) as usize,
            (down * sharp).round().max(1.0) as usize,
        );
        if width > self.picture.0 || height > self.picture.1 {
            self.picture
        } else {
            (width, height)
        }
    }
}

/// One key frame as the frames are drawn from it.
#[derive(Clone, Debug, PartialEq)]
struct TimedKey {
    picture: usize,
    /// The place the frame centers, as shares of the picture.
    center: [f64; 2],
    zoom: f64,
    /// When the video reaches the key frame and when it leaves, in seconds.
    reached: f64,
    left: f64,
}

/// What one frame shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shot {
    /// The picture the frame shows, or the one it is leaving.
    from: usize,
    /// The picture it is coming to, and how far the change has got, from
    /// 0 to 1.
    to: Option<(usize, f32)>,
    center: [f64; 2],
    zoom: f64,
}

/// Where each key frame's pictures are among the pictures drawn.
#[derive(Clone, Debug, Default, PartialEq)]
struct KeyPlaces {
    /// The picture each key frame shows.
    pictures: Vec<usize>,
    /// The picture each key frame shows first, when it shows a before.
    befores: Vec<Option<usize>>,
}

impl KeyPlaces {
    /// The places of what `shown` gives each key frame, where `place`
    /// says where a picture is. `None` when a picture has no place.
    fn of(shown: &KeysShown, place: impl Fn(&KeyPicture) -> Option<usize>) -> Option<Self> {
        Some(Self {
            pictures: shown.pictures.iter().map(&place).collect::<Option<_>>()?,
            befores: shown
                .befores
                .iter()
                .map(|before| match before {
                    Some(picture) => place(picture).map(Some),
                    None => Some(None),
                })
                .collect::<Option<_>>()?,
        })
    }
}

/// A steps video as times and places: what every frame is drawn from.
#[derive(Clone, Debug, PartialEq)]
struct Timeline {
    /// What the frames are drawn from, in the video's order: each key
    /// frame, and before it the picture a key frame shows first.
    keys: Vec<TimedKey>,
    /// The title the video shows at each of `keys`, when it shows titles.
    titles: Vec<Option<String>>,
    /// The settings shown at each key, including the starting values
    /// while the video holds the picture before the edit.
    settings: Vec<Vec<KeySetting>>,
    /// When the video reaches each of the video's key frames and when it
    /// leaves it, in seconds: a key frame is reached when its before
    /// shows.
    spans: Vec<(f64, f64)>,
    change: StepChange,
    fps: u32,
    frames: usize,
    geometry: Geometry,
}

/// A change that starts and ends slowly.
fn eased(share: f64) -> f64 {
    let share = share.clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

impl Timeline {
    /// `shown` gives each key frame's titles, as `StepsVideo::keys_shown`
    /// gives them, and `places` the place of each key frame's pictures
    /// among the pictures drawn. A key frame without one shows the first,
    /// the finished picture.
    fn new(video: &StepsVideo, shown: &KeysShown, places: &KeyPlaces, geometry: Geometry) -> Self {
        let spans = video.key_times();
        let mut keys = Vec::with_capacity(video.keys.len());
        let mut titles = Vec::with_capacity(video.keys.len());
        let mut settings = Vec::with_capacity(video.keys.len());
        for (at, (key, (reached, left))) in video.keys.iter().zip(&spans).enumerate() {
            let zoom = f64::from(key.zoom).max(1.0);
            let center = geometry.inside(geometry.share(key.aim), zoom);
            let picture = places.pictures.get(at).copied().unwrap_or(0);
            let title = shown.titles.get(at).cloned().flatten();
            let mut lines = shown.settings.get(at).cloned().unwrap_or_default();
            let before = f64::from(key.before_seconds());
            let mut shown_from = *reached;
            if before > 0.0 {
                // The picture before the key frame's steps, from the same
                // place. A key frame whose step is gone has none, and
                // shows its own picture for that time.
                let earlier = places.befores.get(at).copied().flatten();
                keys.push(TimedKey {
                    picture: earlier.unwrap_or(picture),
                    center,
                    zoom,
                    reached: *reached,
                    left: reached + before,
                });
                titles.push(match earlier {
                    Some(_) => shown.before_titles.get(at).cloned().flatten(),
                    None => title.clone(),
                });
                // Both halves use the same rows and slider ranges. A whole
                // step moves all changed controls together. For a single
                // setting, keep the changes already made in earlier frames.
                if earlier.is_some() {
                    use crate::studio_model::SettingState;
                    let mut initial = lines.clone();
                    for (start, end) in initial.iter_mut().zip(&mut lines) {
                        if end.state == SettingState::Changing
                            || (key.settings_made.is_none() && end.state == SettingState::Changed)
                        {
                            start.state = SettingState::NotYet;
                            end.state = SettingState::Changing;
                        }
                    }
                    settings.push(initial);
                } else {
                    settings.push(Vec::new());
                }
                shown_from = reached + before + f64::from(StepKey::CHANGE);
            }
            keys.push(TimedKey {
                picture,
                center,
                zoom,
                reached: shown_from,
                left: *left,
            });
            titles.push(title);
            settings.push(lines);
        }
        let fps = video.fps.max(1);
        let seconds = keys.last().map_or(0.0, |key| key.left);
        Self {
            keys,
            titles,
            settings,
            spans,
            change: video.change,
            fps,
            frames: ((seconds * f64::from(fps)).round() as usize).max(1),
            geometry,
        }
    }

    fn seconds_at(&self, frame: usize) -> f64 {
        frame as f64 / f64::from(self.fps)
    }

    fn shot(&self, frame: usize) -> Shot {
        let now = self.seconds_at(frame);
        let last = self.keys.len() - 1;
        let at = self
            .keys
            .iter()
            .position(|key| now <= key.left)
            .unwrap_or(last);
        let key = &self.keys[at];
        if at == 0 || now >= key.reached {
            return Shot {
                from: key.picture,
                to: None,
                center: key.center,
                zoom: key.zoom,
            };
        }
        let before = &self.keys[at - 1];
        let share = eased((now - before.left) / (key.reached - before.left).max(f64::EPSILON));
        // A zoom changes by the same factor in the same time.
        let zoom = before.zoom * (key.zoom / before.zoom).powf(share);
        let center = [
            before.center[0] + (key.center[0] - before.center[0]) * share,
            before.center[1] + (key.center[1] - before.center[1]) * share,
        ];
        Shot {
            from: before.picture,
            to: (before.picture != key.picture).then_some((key.picture, share as f32)),
            center: self.geometry.inside(center, zoom),
            zoom,
        }
    }

    /// The titles frame `frame` shows, each with how much of it shows.
    fn titles(&self, frame: usize) -> Vec<(&str, f32)> {
        let times: Vec<(f64, f64)> = self
            .keys
            .iter()
            .map(|key| (key.reached, key.left))
            .collect();
        let titled: Vec<bool> = self.titles.iter().map(Option::is_some).collect();
        title_shares(&times, &titled, false, self.seconds_at(frame))
            .into_iter()
            .filter_map(|(at, share)| Some((self.titles.get(at)?.as_deref()?, share)))
            .collect()
    }

    /// The settings frame `frame` lists, and how much of the list shows,
    /// from 0 to 1. `None` for a frame that lists none.
    ///
    /// On the way to a key frame, a setting that key frame changes has a
    /// value between its start and its end. Two key frames that list the
    /// same settings keep the list between them; any other list fades.
    fn settings(&self, frame: usize) -> Option<(Vec<CardLine>, f32)> {
        let now = self.seconds_at(frame);
        let last = self.keys.len() - 1;
        let at = self
            .keys
            .iter()
            .position(|key| now <= key.left)
            .unwrap_or(last);
        let key = &self.keys[at];
        let lines = |at: usize, share: f32| -> Vec<CardLine> {
            self.settings[at]
                .iter()
                .map(|setting| CardLine::of(setting, share))
                .collect()
        };
        let listed = |lines: Vec<CardLine>, alpha: f32| {
            (!lines.is_empty() && alpha > 0.0).then_some((lines, alpha))
        };
        if at == 0 || now >= key.reached {
            return listed(lines(at, 1.0), 1.0);
        }
        let before = &self.keys[at - 1];
        let share =
            eased((now - before.left) / (key.reached - before.left).max(f64::EPSILON)) as f32;
        let (was, will) = (&self.settings[at - 1], &self.settings[at]);
        let same = was.len() == will.len()
            && was
                .iter()
                .zip(will)
                .all(|(was, will)| was.label == will.label);
        match (was.is_empty(), will.is_empty()) {
            (true, true) => None,
            (false, true) => listed(lines(at - 1, 1.0), 1.0 - share),
            (true, false) => listed(lines(at, share), share),
            (false, false) if same => listed(lines(at, share), 1.0),
            (false, false) if share < 0.5 => listed(lines(at - 1, 1.0), 1.0 - 2.0 * share),
            (false, false) => listed(lines(at, share), 2.0 * share - 1.0),
        }
    }

    /// The place in the document frame `frame` shows at `at`: a place in
    /// the frame as shares of its width and height.
    fn aim_at(&self, frame: usize, at: [f64; 2]) -> [f32; 2] {
        let shot = self.shot(frame);
        let (across, down) = self.geometry.fit();
        let (width, height) = self.geometry.frame;
        self.geometry.in_document([
            (shot.center[0] + (at[0] - 0.5) * width as f64 / (across * shot.zoom)).clamp(0.0, 1.0),
            (shot.center[1] + (at[1] - 0.5) * height as f64 / (down * shot.zoom)).clamp(0.0, 1.0),
        ])
    }

    /// Where frame `frame` shows the document's pixel `aim`, as shares of
    /// the frame. `None` when it is outside the frame.
    fn where_shown(&self, frame: usize, aim: [f32; 2]) -> Option<[f64; 2]> {
        let shot = self.shot(frame);
        let (across, down) = self.geometry.fit();
        let (width, height) = self.geometry.frame;
        let share = self.geometry.share(Some(aim));
        let at = [
            0.5 + (share[0] - shot.center[0]) * across * shot.zoom / width as f64,
            0.5 + (share[1] - shot.center[1]) * down * shot.zoom / height as f64,
        ];
        at.iter()
            .all(|side| (0.0..=1.0).contains(side))
            .then_some(at)
    }

    /// The warnings for text the video's typeface cannot draw.
    fn unwritable(&self, lettering: &Lettering, watermark: Option<&str>) -> Vec<String> {
        let mut labels: Vec<&str> = Vec::new();
        for setting in self.settings.iter().flatten() {
            if !labels.contains(&setting.label.as_str()) {
                labels.push(&setting.label);
            }
        }
        self.titles
            .iter()
            .flatten()
            .map(String::as_str)
            .chain(watermark)
            .chain(labels)
            .filter_map(|text| {
                let missing = lettering.missing_glyphs(text);
                (!missing.is_empty()).then(|| {
                    let missing: Vec<String> = missing.iter().map(char::to_string).collect();
                    format!(
                        "The video's typeface cannot draw {} in “{text}”, so the video leaves a \
                         gap there.",
                        missing.join(" ")
                    )
                })
            })
            .collect()
    }
}

/// How bright the line of a wipe is, and how much of what is under it it
/// covers.
const WIPE_LINE: (f32, f32) = (1.0, 0.8);

/// Draws one frame into `out`: red, green and blue interleaved, in the
/// pictures' own values. What lies outside the picture is black.
fn draw<S: Sample>(
    out: &mut [f32],
    geometry: &Geometry,
    shot: &Shot,
    change: StepChange,
    from: &Shown<S>,
    to: Option<&Shown<S>>,
) {
    let (width, height) = geometry.frame;
    let (across, down) = geometry.fit();
    let (across, down) = (across * shot.zoom, down * shot.zoom);
    // Where the picture's left and top edges are in the frame.
    let left = width as f64 / 2.0 - shot.center[0] * across;
    let top = height as f64 / 2.0 - shot.center[1] * down;
    let mix = shot.to.map_or(0.0, |(_, share)| share);
    let to = to.filter(|_| shot.to.is_some());
    // A wipe's line crosses the part of the picture the frame shows.
    let line = {
        let (start, end) = (left.max(0.0), (left + across).min(width as f64));
        start + f64::from(mix) * (end - start)
    };
    let line_width = (height as f64 / 540.0).max(2.0);
    let drawn_line = to.is_some() && change == StepChange::Wipe && mix > 0.0 && mix < 1.0;
    let first = from.reader(across);
    let second = to.map(|to| to.reader(across));
    out.par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(row, values)| {
            let y = (row as f64 + 0.5 - top) / down;
            if !(0.0..1.0).contains(&y) {
                values.fill(0.0);
                return;
            }
            for (column, pixel) in values.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let middle = column as f64 + 0.5;
                let x = (middle - left) / across;
                if !(0.0..1.0).contains(&x) {
                    pixel.fill(0.0);
                    continue;
                }
                let color = match (&second, change) {
                    (None, _) => first.at(x, y),
                    (Some(second), StepChange::Fade) => mixed(first.at(x, y), second.at(x, y), mix),
                    (Some(second), StepChange::Wipe) => {
                        if middle < line {
                            second.at(x, y)
                        } else {
                            first.at(x, y)
                        }
                    }
                };
                let color = if drawn_line && (middle - line).abs() <= line_width / 2.0 {
                    mixed(color, [WIPE_LINE.0; 3], WIPE_LINE.1)
                } else {
                    color
                };
                pixel.copy_from_slice(&color);
            }
        });
}

/// A frame's values, from 0 to 1, as 8 bits.
fn as_bytes(values: &[f32], (width, height): (usize, usize)) -> image::RgbImage {
    let bytes = values.par_iter().map(|value| u8::of(*value)).collect();
    image::RgbImage::from_raw(width as u32, height as u32, bytes)
        .expect("as many samples as the frame has")
}

/// What to prepare of a picture for a steps video's preview.
pub struct PrepareSteps<'a> {
    /// The long side, in pixels, each picture is kept at: twice the
    /// preview's long side, so a key frame that magnifies still shows
    /// detail. A picture a key frame magnifies more than twice is kept
    /// larger ([`magnified_side`]).
    pub side: usize,
    /// A way to stop, and to follow the renders.
    pub render: RenderDocument,
    /// The pictures the video's key frames show
    /// ([`KeysShown::all_pictures`]). The finished picture is drawn too.
    pub pictures: &'a [KeyPicture],
    /// How much the video magnifies each of `pictures` at the most
    /// ([`KeysShown::zooms`]). A picture with none here is not magnified.
    pub zooms: &'a [f32],
    /// A scene of the same document's pixels, whose pictures are kept
    /// and not rendered again. One of another side is not used, and
    /// neither is a picture kept smaller than this video needs it.
    pub reuse: Option<&'a StepsScene>,
}

/// The pictures a steps video's key frames show, ready to be shown as a
/// video.
pub struct StepsScene {
    pictures: Vec<Picture>,
    /// What each picture is of. Several may be of one picture.
    drawn: Vec<(KeyPicture, usize)>,
    /// Where the picture begins in the document, in its pixels.
    origin: [usize; 2],
    /// The picture's size, in the document's pixels.
    pub picture: (usize, usize),
    /// The long side asked for.
    pub side: usize,
    /// The finished picture's brightest value when it is HDR: above 1,
    /// which is SDR white. `None` for an SDR picture.
    pub hdr_peak: Option<f32>,
    /// What the document asks for that the renders did not have.
    pub not_drawn: Vec<String>,
    /// What [`Self::measure`] found, by the two pictures' places and the
    /// zoom's bits, so each pair is measured once.
    measured: Mutex<HashMap<(usize, usize, u32), Option<KeyMeasure>>>,
}

/// How far each pixel's color moves from `before` to `own`: the mean of
/// how far its red, green and blue move.
fn changes(before: &[[f32; 3]], own: &[[f32; 3]]) -> Vec<f32> {
    before
        .iter()
        .zip(own)
        .map(|(before, own)| {
            ((own[0] - before[0]).abs() + (own[1] - before[1]).abs() + (own[2] - before[2]).abs())
                / 3.0
        })
        .collect()
}

/// How much a picture changes from `before` to `own`, two lists of the
/// color of each pixel of pictures `width` across and `height` down: the
/// mean change, and for a `zoom` above 1 the middle of the part that
/// changes most, as shares of the width and the height.
///
/// A pixel's change is as [`changes`] gives it, so a change of color
/// counts though the pixel is as bright as before.
///
/// The part is as large as a frame of the picture's shape shows at
/// `zoom`. Each pixel counts for at most four times the mean change, so a
/// part with much changed detail is chosen over a part with one changed
/// star. No part is given when none changes more than the middle by a
/// sixth, since the middle is where a key frame looks unless told.
fn changed(
    before: &[[f32; 3]],
    own: &[[f32; 3]],
    width: usize,
    height: usize,
    zoom: f32,
) -> (f32, Option<[f64; 2]>) {
    let spread = Spread::of(&changes(before, own), width, height);
    let mean = spread.mean;
    if zoom <= 1.0 || mean <= 0.0 || width == 0 || height == 0 {
        return (mean, None);
    }
    let part = part_size(width, height, zoom);
    let middle = spread.over(spread.middle(part), part);
    let at = spread
        .most(part, 1)
        .first()
        .filter(|(_, sum)| *sum > middle * 7.0 / 6.0)
        .map(|(at, sum)| spread.shares(*at, part, *sum).0);
    (mean, at)
}

/// `words` with each of `more` it does not have yet.
fn with_new(words: &mut Vec<String>, more: &[String]) {
    for word in more {
        if !words.contains(word) {
            words.push(word.clone());
        }
    }
}

/// How many pictures a scene keeps from the scene before it beyond those
/// its key frames show.
const MOST_SPARE: usize = 12;

/// What [`StepsScene::film`] answers for key frames whose pictures the
/// scene does not hold.
pub const NOT_DRAWN_YET: &str = "The pictures of these key frames are not drawn yet.";

/// Renders the pictures the key frames of `document`'s steps video show.
///
/// `store`, `files` and `late` are as [`crate::render::render_document`]
/// takes them. The store is read once, and each picture is one render of
/// the whole frame, so a video of many steps takes a while: the progress
/// of `prepare.render` runs from the first render to the last. A picture
/// `prepare.reuse` holds is not rendered.
pub fn prepare_steps(
    document: &Document,
    store: &Path,
    files: &dyn LayerFiles,
    late: &dyn LateResults,
    prepare: &PrepareSteps,
) -> Result<StepsScene, String> {
    let (pictures, places) = variants(document, prepare.pictures);
    // What each picture is of, the finished one first.
    let mut drawn = vec![(FINISHED, 0)];
    for (picture, place) in prepare.pictures.iter().zip(&places) {
        if !drawn.iter().any(|(other, _)| other == picture) {
            drawn.push((picture.clone(), *place));
        }
    }
    // A scene of this side that has the finished picture, which sets what
    // the others share.
    let reuse = prepare.reuse.filter(|scene| {
        scene.side == prepare.side && scene.drawn.iter().any(|(picture, _)| *picture == FINISHED)
    });
    // The size each picture is kept at.
    let zooms = magnified(pictures.len(), &places, prepare.zooms);
    let target_of = |at: usize, picture: (usize, usize)| {
        kept_size(picture, magnified_side(prepare.side, zooms[at]))
    };
    let mut kept: Vec<Option<Picture>> = (0..pictures.len())
        .map(|at| {
            let scene = reuse?;
            let (width, height) = target_of(at, scene.picture);
            drawn
                .iter()
                .filter(|(_, place)| *place == at)
                .find_map(|(picture, _)| {
                    let (_, held) = scene.drawn.iter().find(|(other, _)| other == picture)?;
                    scene.pictures.get(*held).cloned()
                })
                // One kept smaller than a key frame now magnifies it is
                // rendered again.
                .filter(|held| held.long_side() >= width.max(height))
        })
        .collect();
    let to_render: Vec<usize> = (0..pictures.len())
        .filter(|at| kept[*at].is_none())
        .collect();
    let count = to_render.len().max(1);
    let part = |number: usize| RenderDocument {
        region: RenderRegion::Frame,
        stop: prepare.render.stop.clone(),
        progress: prepare.render.progress.clone().map(|told| {
            Progress::new(move |share| told.set((number as f32 + share) / count as f32))
        }),
    };
    let mut not_drawn = reuse.map_or(Vec::new(), |scene| scene.not_drawn.clone());
    let mut frame = reuse.map(|scene| (scene.origin, scene.picture, scene.hdr_peak.unwrap_or(1.0)));
    if !to_render.is_empty() {
        let mut opened = OpenedStore::open(document, store, files, late, &part(0))?;
        for (number, at) in to_render.into_iter().enumerate() {
            let variant = &pictures[at];
            let mut rendered = variant.render(&mut opened, &part(number))?;
            with_new(&mut not_drawn, &rendered.not_drawn);
            // The finished picture is the first rendered when no scene is
            // reused.
            let (origin, picture, peak) = *frame.get_or_insert_with(|| {
                let [left, top, width, height] = rendered.kept;
                ([left, top], (width, height), rendered.peak.max(1.0))
            });
            // A crop is not a step, so every picture keeps the same part.
            if !matches!(variant.comparison, Some(ShownUpTo::Step(_))) {
                rendered.kept = [origin[0], origin[1], picture.0, picture.1];
            }
            let target = target_of(at, picture);
            // Down to a size no preview is smaller than.
            let levels = (target.0.max(target.1) as f64 / 128.0)
                .log2()
                .ceil()
                .max(0.0) as usize
                + 1;
            // An HDR picture's pictures keep their highlights, so a
            // display that shows them can.
            kept[at] = Some(if peak > 1.0 {
                Picture::Hdr(Arc::new(shown(
                    &rendered,
                    target,
                    Light::Hdr { peak },
                    levels,
                )?))
            } else {
                Picture::Sdr(Arc::new(shown(
                    &rendered,
                    target,
                    Light::Sdr { peak },
                    levels,
                )?))
            });
        }
    }
    let (origin, picture, peak) = frame.ok_or("the picture has nothing to show")?;
    let mut pictures = kept
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("a picture of the video was not rendered")?;
    // A few pictures of the scene before that these key frames do not
    // show stay, so a key frame set back to one shows it at once.
    if let Some(scene) = reuse {
        let mut spare = MOST_SPARE;
        for (picture, held) in &scene.drawn {
            if drawn.iter().any(|(other, _)| other == picture) {
                continue;
            }
            let Some(held) = scene.pictures.get(*held) else {
                continue;
            };
            let at = match pictures.iter().position(|other| other.same(held)) {
                Some(at) => at,
                None if spare == 0 => continue,
                None => {
                    spare -= 1;
                    pictures.push(held.clone());
                    pictures.len() - 1
                }
            };
            drawn.push((picture.clone(), at));
        }
    }
    Ok(StepsScene {
        pictures,
        drawn,
        origin,
        picture,
        side: prepare.side,
        hdr_peak: (peak > 1.0).then_some(peak),
        not_drawn,
        measured: Mutex::default(),
    })
}

impl StepsScene {
    /// The frame of `video` at `size`, in pixels.
    pub fn frame_size(&self, video: &StepsVideo, size: FilmSize) -> (usize, usize) {
        sized(video.frame.size(self.picture), size)
    }

    /// How much a key frame's steps change its picture: `own` against
    /// `before`, the same view before the steps, for a key frame at
    /// `zoom`. `None` when the scene does not hold both pictures.
    ///
    /// The two are compared at the smaller of the sizes they are kept
    /// at. A pair is measured once: asking again is a lookup.
    pub fn measure(&self, before: &KeyPicture, own: &KeyPicture, zoom: f32) -> Option<KeyMeasure> {
        let held = |picture: &KeyPicture| {
            self.drawn
                .iter()
                .find(|(drawn, _)| drawn == picture)
                .map(|(_, at)| *at)
        };
        let (before, own) = (held(before)?, held(own)?);
        let key = (before, own, zoom.to_bits());
        if let Some(known) = self.measured.lock().expect("steps measures").get(&key) {
            return *known;
        }
        let measure = || {
            let (before, own) = (&self.pictures[before], &self.pictures[own]);
            if before.same(own) {
                return Some(KeyMeasure {
                    change: 0.0,
                    detail_at: None,
                });
            }
            // The smaller of the two sizes: a picture a key frame
            // magnifies is kept larger than one no key frame does.
            let (width, height) = [before.size(), own.size()]
                .into_iter()
                .min_by_key(|size| size.0)?;
            if width == 0 || height == 0 {
                return None;
            }
            let (change, at) = changed(
                &before.colors(width, height),
                &own.colors(width, height),
                width,
                height,
                zoom,
            );
            Some(KeyMeasure {
                change,
                detail_at: at.map(|share| {
                    [
                        (share[0] * self.picture.0 as f64 - 0.5 + self.origin[0] as f64) as f32,
                        (share[1] * self.picture.1 as f64 - 0.5 + self.origin[1] as f64) as f32,
                    ]
                }),
            })
        };
        let measure = measure();
        self.measured
            .lock()
            .expect("steps measures")
            .insert(key, measure);
        measure
    }

    /// A part given as shares of the picture, in the document's pixels.
    fn part((at, size, score): crate::interest::PartShares, geometry: &StepsScene) -> Part {
        Part {
            at: [
                (at[0] * geometry.picture.0 as f64 - 0.5 + geometry.origin[0] as f64) as f32,
                (at[1] * geometry.picture.1 as f64 - 0.5 + geometry.origin[1] as f64) as f32,
            ],
            size: [
                (size[0] * geometry.picture.0 as f64) as f32,
                (size[1] * geometry.picture.1 as f64) as f32,
            ],
            score,
        }
    }

    /// The `count` parts of the finished picture with the most detail,
    /// of the size a frame shows at `zoom`, the one with most first. The
    /// picture is measured small, so that its stars do not count as
    /// detail.
    pub fn detailed_parts(&self, zoom: f32, count: usize) -> Vec<Part> {
        let Some(finished) = self
            .drawn
            .iter()
            .find(|(drawn, _)| *drawn == FINISHED)
            .map(|(_, at)| &self.pictures[*at])
        else {
            return Vec::new();
        };
        let kept = finished.size();
        let scale = (DETAIL_SIDE as f64 / kept.0.max(kept.1).max(1) as f64).min(1.0);
        let small = |side: usize| ((side as f64 * scale).round() as usize).max(1);
        let (width, height) = (small(kept.0), small(kept.1));
        let lights: Vec<f32> = finished
            .colors(width, height)
            .iter()
            .map(|rgb| (rgb[0] + rgb[1] + rgb[2]) / 3.0)
            .collect();
        detailed_parts(&lights, width, height, zoom, count)
            .into_iter()
            .map(|part| Self::part(part, self))
            .collect()
    }

    /// The `count` parts of a key frame's picture that its steps change
    /// most, of the size a frame shows at `zoom`, the one that changes
    /// most first: `own` against `before`, as [`Self::measure`] compares
    /// them. `None` when the scene does not hold both pictures.
    pub fn changed_parts(
        &self,
        before: &KeyPicture,
        own: &KeyPicture,
        zoom: f32,
        count: usize,
    ) -> Option<Vec<Part>> {
        let held = |picture: &KeyPicture| {
            self.drawn
                .iter()
                .find(|(drawn, _)| drawn == picture)
                .map(|(_, at)| &self.pictures[*at])
        };
        let (before, own) = (held(before)?, held(own)?);
        if before.same(own) {
            return Some(Vec::new());
        }
        let (width, height) = [before.size(), own.size()]
            .into_iter()
            .min_by_key(|size| size.0)
            .filter(|size| size.0 > 0 && size.1 > 0)?;
        let changes = changes(&before.colors(width, height), &own.colors(width, height));
        let spread = Spread::of(&changes, width, height);
        let part = part_size(width, height, zoom);
        Some(
            spread
                .most(part, count)
                .into_iter()
                .map(|(at, sum)| Self::part(spread.shares(at, part, sum), self))
                .collect(),
        )
    }

    /// How many pictures the scene holds: the finished picture, and one
    /// for each picture of the key frames that differs from it and from
    /// the others.
    pub fn pictures(&self) -> usize {
        self.pictures.len()
    }

    /// Whether the scene holds every one of `pictures`, so a video whose
    /// key frames show them can be filmed.
    pub fn holds(&self, pictures: &[KeyPicture]) -> bool {
        pictures
            .iter()
            .all(|picture| self.drawn.iter().any(|(drawn, _)| drawn == picture))
    }

    /// The film of `video`: any frame of it, drawn on request. Nothing is
    /// rendered. `shown` is what the document gives each key frame, as
    /// `StepsVideo::keys_shown` gives it. Key frames that show a picture
    /// the scene does not hold are refused with [`NOT_DRAWN_YET`].
    pub fn film(
        &self,
        video: &StepsVideo,
        shown: &KeysShown,
        size: FilmSize,
    ) -> Result<StepsFilm, String> {
        let video = video.clone().within_limits();
        let places = KeyPlaces::of(shown, |picture| {
            self.drawn
                .iter()
                .find(|(drawn, _)| drawn == picture)
                .map(|(_, at)| *at)
        })
        .ok_or(NOT_DRAWN_YET)?;
        let geometry = Geometry {
            origin: self.origin,
            picture: self.picture,
            frame: self.frame_size(&video, size),
        };
        let timeline = Timeline::new(&video, shown, &places, geometry);
        let lettering = Lettering::new(
            geometry.frame,
            video.watermark.as_deref(),
            Corner::BottomRight,
            WATERMARK_OPACITY,
        )
        .map_err(|error| error.to_string())?;
        let warnings = timeline.unwritable(&lettering, video.watermark.as_deref());
        Ok(StepsFilm {
            timeline,
            pictures: self.pictures.clone(),
            hdr_peak: self.hdr_peak,
            lettering,
            card: SettingsCard::new(geometry.frame)?,
            warnings,
        })
    }
}

/// A steps video whose every frame can be drawn: the preview.
pub struct StepsFilm {
    timeline: Timeline,
    pictures: Vec<Picture>,
    /// The brightest value of an HDR picture's frames.
    hdr_peak: Option<f32>,
    lettering: Lettering,
    card: SettingsCard,
    /// What of the video's text cannot be drawn.
    pub warnings: Vec<String>,
}

impl StepsFilm {
    pub fn frames(&self) -> usize {
        self.timeline.frames
    }

    pub fn fps(&self) -> u32 {
        self.timeline.fps
    }

    /// The frame's width and height, in pixels.
    pub fn size(&self) -> (usize, usize) {
        self.timeline.geometry.frame
    }

    /// The video's length, in seconds.
    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.fps())
    }

    /// When the video reaches each key frame and leaves it, in seconds
    /// from the start. A key frame that shows a before is reached when
    /// the before shows.
    pub fn key_times(&self) -> Vec<(f64, f64)> {
        self.timeline.spans.clone()
    }

    /// The frame nearest `seconds` from the start.
    pub fn frame_at(&self, seconds: f64) -> usize {
        let frame = (seconds.max(0.0) * f64::from(self.fps())).round() as usize;
        frame.min(self.frames().saturating_sub(1))
    }

    /// Frame `index` without its titles, in its pictures' own values.
    fn drawn(&self, index: usize) -> Vec<f32> {
        let size = self.size();
        let shot = self.timeline.shot(index);
        let mut values = vec![0.0_f32; size.0 * size.1 * 3];
        self.pictures[shot.from].draw(
            &mut values,
            &self.timeline.geometry,
            &shot,
            self.timeline.change,
            shot.to.map(|(to, _)| &self.pictures[to]),
        );
        values
    }

    /// Frame `index` as an SDR display shows it: sRGB red, green and blue,
    /// 8 bits each, with its width and height. An HDR picture's highlights
    /// are rolled off below white, as an SDR video of it has them.
    pub fn frame(&self, index: usize) -> (usize, usize, Vec<u8>) {
        let index = index.min(self.frames().saturating_sub(1));
        let size = self.size();
        let values = self.drawn(index);
        let values = match self.hdr_peak {
            Some(peak) => {
                let image = image::Rgb32FImage::from_raw(size.0 as u32, size.1 as u32, values)
                    .expect("as many samples as the frame has");
                as_video_shows(image, peak).into_raw()
            }
            None => values,
        };
        let mut image = as_bytes(&values, size);
        if let Some((lines, alpha)) = self.timeline.settings(index) {
            self.card.draw(&mut image, &lines, alpha);
        }
        self.lettering
            .draw(&mut image, &self.timeline.titles(index));
        (size.0, size.1, image.into_raw())
    }

    /// The brightest value of an HDR picture's frames, where 1 is SDR
    /// white. `None` for an SDR picture.
    pub fn hdr_peak(&self) -> Option<f32> {
        self.hdr_peak
    }

    /// Frame `index` of an HDR picture with its highlights, for a display
    /// that shows them: red, green and blue in the working space on the
    /// picture's curve, where 1 is SDR white, with the frame's width and
    /// height. The titles and the settings are laid at SDR white. `None` for an SDR
    /// picture, which [`Self::frame`] shows in full.
    pub fn frame_display(&self, index: usize) -> Option<(usize, usize, Vec<f32>)> {
        self.hdr_peak?;
        let index = index.min(self.frames().saturating_sub(1));
        let size = self.size();
        let mut image =
            image::Rgb32FImage::from_raw(size.0 as u32, size.1 as u32, self.drawn(index))
                .expect("as many samples as the frame has");
        if let Some((lines, alpha)) = self.timeline.settings(index) {
            self.card.draw_display(&mut image, &lines, alpha);
        }
        self.lettering
            .draw_display(&mut image, &self.timeline.titles(index));
        Some((size.0, size.1, image.into_raw()))
    }

    /// The pixel of the document that frame `index` shows at `at`: a
    /// place in the frame as shares of its width and height, from its top
    /// left corner.
    pub fn aim_at(&self, index: usize, at: [f64; 2]) -> [f32; 2] {
        self.timeline.aim_at(index, at)
    }

    /// Where frame `index` shows the document's pixel `aim`, as shares of
    /// the frame's width and height. `None` when the frame does not show
    /// it.
    pub fn where_shown(&self, index: usize, aim: [f32; 2]) -> Option<[f64; 2]> {
        self.timeline.where_shown(index, aim)
    }
}

/// How far the writing of a steps video has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepsProgress<'a> {
    /// A picture is being rendered: its name, and its number among the
    /// pictures the video shows.
    Picture {
        name: &'a str,
        number: usize,
        of: usize,
    },
    /// This many of the video's frames are written.
    Frame { done: usize, total: usize },
}

/// What a written steps video left to say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepsWritten {
    pub frames: usize,
    /// The frame's width and height, in pixels.
    pub size: (usize, usize),
    /// What the document asks for that the renders did not have.
    pub not_drawn: Vec<String>,
    /// What of the video's text could not be drawn.
    pub warnings: Vec<String>,
}

/// What to write of a steps video, and where.
pub struct WriteSteps<'a> {
    pub video: &'a StepsVideo,
    pub file: &'a VideoFile,
    /// Gives a way to stop. Its region and its progress are not used.
    pub render: &'a RenderDocument,
}

/// Renders `document` up to each step its video shows and writes the
/// video to `write.file`.
///
/// `store`, `files` and `late` are as [`crate::render::render_document`]
/// takes them. `progress` hears each picture as its render starts and
/// each frame as it is written. A video file that is stopped or fails is
/// removed; the PNG frames written before a stop stay in their folder.
///
/// [`VideoFormat::Hdr`] is refused for a picture that is not HDR. Every
/// other output is SDR, in sRGB, with an HDR picture's highlights rolled
/// off.
pub fn write_steps_video(
    document: &Document,
    store: &Path,
    files: &dyn LayerFiles,
    late: &dyn LateResults,
    write: &WriteSteps,
    progress: &mut dyn FnMut(StepsProgress),
) -> Result<StepsWritten, String> {
    let WriteSteps {
        video,
        file,
        render,
    } = *write;
    let video = video.clone().within_limits();
    let shown_by_keys = video.keys_shown(document);
    let wanted = shown_by_keys.all_pictures();
    let (pictures, places_of_wanted) = variants(document, &wanted);
    let places = KeyPlaces::of(&shown_by_keys, |picture| {
        let at = wanted.iter().position(|other| other == picture)?;
        places_of_wanted.get(at).copied()
    })
    .ok_or("a picture of the video has no place among its pictures")?;
    let options = RenderDocument {
        region: RenderRegion::Frame,
        stop: render.stop.clone(),
        progress: None,
    };
    let stopped = || {
        options
            .stop
            .as_ref()
            .is_some_and(|stop| stop.is_cancelled())
    };
    // The pictures the key frames show, and the finished one, which sets
    // the size and the brightness of the rest.
    let of = pictures.len();
    let mut number = 0;
    let mut told = |name: &str, progress: &mut dyn FnMut(StepsProgress)| {
        number += 1;
        progress(StepsProgress::Picture {
            name,
            number: number.min(of),
            of,
        });
    };

    told(&pictures[0].name, progress);
    let mut opened = OpenedStore::open(document, store, files, late, &options)?;
    let finished = opened.render(&pictures[0].document, &pictures[0].view, &[], &options)?;
    let peak = finished.peak.max(1.0);
    let hdr = file.format() == Some(VideoFormat::Hdr);
    if hdr && peak <= 1.0 {
        return Err(NOT_AN_HDR_PICTURE.to_string());
    }
    let light = if hdr {
        Light::Hdr { peak }
    } else {
        Light::Sdr { peak }
    };
    let part = finished.kept;
    let picture = (part[2], part[3]);
    let geometry = Geometry {
        origin: [part[0], part[1]],
        picture,
        frame: video.frame.size(picture),
    };
    // A video that magnifies keeps its pictures at twice their size in
    // the frame, since the view moves over a picture on the way to a key
    // frame that magnifies. A picture a key frame magnifies more is kept
    // at that many times its size in the frame, so the frame shows the
    // picture's own pixels and not fewer made larger. Each is also kept
    // at every half of its size down to the frame's, for the frames that
    // show it smaller.
    let magnifies = video.keys.iter().any(|key| key.zoom > 1.0);
    let zooms = magnified(
        pictures.len(),
        &places_of_wanted,
        &shown_by_keys.zooms(&video.keys),
    );
    let kept_as = |at: usize| {
        let least = if magnifies { 2.0 } else { 1.0 };
        let target = geometry.kept(f64::from(zooms[at]).max(least));
        let larger = target.0 as f64 / (geometry.fit().0 * 1.01);
        let levels = larger.log2().ceil().max(0.0) as usize + 1;
        (target, levels)
    };
    let timeline = Timeline::new(&video, &shown_by_keys, &places, geometry);
    let lettering = Lettering::new(
        geometry.frame,
        video.watermark.as_deref(),
        Corner::BottomRight,
        WATERMARK_OPACITY,
    )
    .map_err(|error| error.to_string())?;
    let card = SettingsCard::new(geometry.frame)?;
    let mut written = StepsWritten {
        frames: timeline.frames,
        size: geometry.frame,
        not_drawn: finished.not_drawn.clone(),
        warnings: timeline.unwritable(&lettering, video.watermark.as_deref()),
    };

    let (width, height) = geometry.frame;
    let settings = VideoSettings {
        width: width as u32,
        height: height as u32,
        fps: timeline.fps,
        // Half a bit a pixel a frame, as a fly-through's.
        bitrate: (width * height * timeline.fps as usize / 2).min(u32::MAX as usize) as u32,
    };
    // The frames are in the working space, as a fly-through's are.
    let mut sink = start_writing(file, settings, DisplayRange::hdr(peak))?;
    let words = |error: seiza_parallax::encode::Error| error.to_string();

    let mut kept: Vec<Option<Shown<f32>>> = pictures.iter().map(|_| None).collect();
    let (target, levels) = kept_as(0);
    kept[0] = Some(shown(&finished, target, light, levels)?);
    drop(finished);
    let mut values = vec![0.0_f32; width * height * 3];
    let mut drawn: Option<Shot> = None;
    for frame in 0..timeline.frames {
        if stopped() {
            return Err(STOPPED.to_string());
        }
        let shot = timeline.shot(frame);
        let shown_now = [Some(shot.from), shot.to.map(|(to, _)| to)];
        for at in shown_now.into_iter().flatten() {
            if kept[at].is_some() {
                continue;
            }
            // The pictures the video has passed make room for this one.
            for (other, picture) in kept.iter_mut().enumerate() {
                if other != 0 && !shown_now.contains(&Some(other)) {
                    *picture = None;
                }
            }
            let variant = &pictures[at];
            told(&variant.name, progress);
            let mut rendered = variant.render(&mut opened, &options)?;
            with_new(&mut written.not_drawn, &rendered.not_drawn);
            // A crop is not a step, so every picture keeps the same part.
            if !matches!(variant.comparison, Some(ShownUpTo::Step(_))) {
                rendered.kept = part;
            }
            let (target, levels) = kept_as(at);
            kept[at] = Some(shown(&rendered, target, light, levels)?);
        }
        if drawn != Some(shot) {
            let picture = |at: usize| kept[at].as_ref().expect("the picture was just rendered");
            draw(
                &mut values,
                &geometry,
                &shot,
                timeline.change,
                picture(shot.from),
                shot.to.map(|(to, _)| picture(to)),
            );
            drawn = Some(shot);
        }
        let titles = timeline.titles(frame);
        let listed = timeline.settings(frame);
        match &mut sink {
            Written::Bytes(sink) => {
                let mut image = as_bytes(&values, geometry.frame);
                if let Some((lines, alpha)) = &listed {
                    card.draw(&mut image, lines, *alpha);
                }
                lettering.draw(&mut image, &titles);
                sink.push(&image).map_err(words)?;
            }
            Written::Display(sink) => {
                let mut image =
                    image::Rgb32FImage::from_raw(width as u32, height as u32, values.clone())
                        .expect("as many samples as the frame has");
                if let Some((lines, alpha)) = &listed {
                    card.draw_display(&mut image, lines, *alpha);
                }
                lettering.draw_display(&mut image, &titles);
                sink.push(&image).map_err(words)?;
            }
        }
        progress(StepsProgress::Frame {
            done: frame + 1,
            total: timeline.frames,
        });
    }
    match sink {
        Written::Bytes(sink) => sink.finish(),
        Written::Display(sink) => sink.finish(),
    }
    .map_err(words)?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{NoFiles, ResultsBeside};
    use crate::render_tests::{document, sky, write_store};
    use crate::studio_model::{KeyView, StepKey, VideoFrame};
    use uuid::Uuid;

    fn geometry(picture: (usize, usize), frame: (usize, usize)) -> Geometry {
        Geometry {
            origin: [0, 0],
            picture,
            frame,
        }
    }

    /// A picture of one color.
    fn flat(width: usize, height: usize, color: [f32; 3]) -> Shown<f32> {
        let values: Vec<f32> = (0..width * height).flat_map(|_| color).collect();
        Shown::new(width, height, &values, 1)
    }

    #[test]
    fn a_picture_is_made_smaller_as_the_mean_of_what_each_pixel_covers() {
        // 4 by 2, each pixel its column's number in red, inside a 6 by 4
        // image whose other pixels are bright.
        let (width, height) = (6, 4);
        let mut rgb = vec![9.0_f32; width * height * 3];
        for y in 1..3 {
            for x in 1..5 {
                let at = (y * width + x) * 3;
                rgb[at..at + 3].copy_from_slice(&[(x - 1) as f32, 0.5, f32::NAN]);
            }
        }
        let part = [1, 1, 4, 2];
        // Halved: the means of columns 0 and 1, and of 2 and 3.
        let half = resized(&rgb, width, part, (2, 1), 10.0);
        assert_eq!(half, [0.5, 0.5, 0.0, 2.5, 0.5, 0.0]);
        // To three columns: each covers one and a third of the part's.
        let thirds = resized(&rgb, width, part, (3, 2), 10.0);
        let reds: Vec<f32> = thirds
            .as_chunks::<3>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect();
        for (red, wanted) in reds.iter().zip([0.25, 1.5, 2.75, 0.25, 1.5, 2.75]) {
            assert!((red - wanted).abs() < 1e-5, "{reds:?}");
        }
        // Its own size is the part as it is, and values stop at the most.
        let same = resized(&rgb, width, part, (4, 2), 2.0);
        let reds: Vec<f32> = same
            .as_chunks::<3>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect();
        assert_eq!(reds, [0.0, 1.0, 2.0, 2.0, 0.0, 1.0, 2.0, 2.0]);
    }

    #[test]
    fn a_picture_fits_inside_the_frame_and_a_zoom_stays_inside_the_picture() {
        // A picture twice as wide as high in a square frame: bars above
        // and below.
        let wide = geometry((400, 200), (100, 100));
        assert_eq!(wide.fit(), (100.0, 50.0));
        // At a zoom of 1 the middle is centered whatever is aimed at.
        assert_eq!(wide.inside([0.0, 0.0], 1.0), [0.5, 0.5]);
        // At 4 the frame shows a quarter of the width and half the
        // height, so the center stays that far from each edge.
        assert_eq!(wide.inside([0.0, 1.0], 4.0), [0.125, 0.75]);
        assert_eq!(wide.inside([0.4, 0.5], 4.0), [0.4, 0.5]);
        // A place in the document is a share of the picture, and back.
        let cropped = Geometry {
            origin: [100, 50],
            ..wide
        };
        let share = cropped.share(Some([299.5, 99.5]));
        assert_eq!(share, [0.5, 0.25]);
        assert_eq!(cropped.in_document(share), [299.5, 99.5]);
        assert_eq!(cropped.share(None), [0.5, 0.5]);
        // Kept at its size in the frame, at twice that for a video that
        // magnifies, and never above its own size.
        assert_eq!(wide.kept(1.0), (100, 50));
        assert_eq!(wide.kept(2.0), (200, 100));
        assert_eq!(wide.kept(8.0), (400, 200));
    }

    fn key(shows: ShownUpTo, travel: f32, hold: f32) -> StepKey {
        StepKey {
            travel,
            hold,
            ..StepKey::of(shows)
        }
    }

    fn video(keys: Vec<StepKey>) -> StepsVideo {
        StepsVideo {
            keys,
            frame: VideoFrame::Square,
            fps: 10,
            change: StepChange::Fade,
            titles: true,
            watermark: None,
            detail: Default::default(),
            settings: Default::default(),
            each_setting: true,
        }
    }

    /// What a document gives key frames that show these pictures, with
    /// no titles.
    fn places(pictures: &[usize], befores: &[Option<usize>]) -> (KeysShown, KeyPlaces) {
        let none = vec![None; pictures.len()];
        (
            KeysShown {
                titles: none.clone(),
                pictures: vec![FINISHED; pictures.len()],
                befores: vec![None; pictures.len()],
                before_titles: none,
                settings: vec![Vec::new(); pictures.len()],
                compared: vec![None; pictures.len()],
            },
            KeyPlaces {
                pictures: pictures.to_vec(),
                befores: befores.to_vec(),
            },
        )
    }

    #[test]
    fn a_key_frame_with_a_before_shows_that_picture_and_then_its_own() {
        let step = Uuid::from_u128(7);
        let video = video(vec![
            key(ShownUpTo::Stacks, 1.0, 1.0),
            // A second on the way, two seconds of the before, the change,
            // and a second of the picture with the step.
            StepKey {
                before: 2.0,
                ..key(ShownUpTo::Step(step), 1.0, 1.0)
            },
            key(ShownUpTo::Finished, 1.0, 1.0),
        ]);
        let (mut shown, key_places) = places(&[1, 3, 0], &[None, Some(2), None]);
        shown.titles[1] = Some("Stretch".to_string());
        shown.before_titles[1] = Some("Stretch · before".to_string());
        let timeline = Timeline::new(
            &video,
            &shown,
            &key_places,
            geometry((100, 100), (100, 100)),
        );
        let change = f64::from(StepKey::CHANGE);
        assert_eq!(timeline.spans, video.key_times());
        assert_eq!(timeline.spans[1], (2.0, 5.0 + change));
        assert_eq!(timeline.frames, ((7.0 + change) * 10.0).round() as usize);
        // On the way there the stacks change to the picture before.
        assert_eq!(timeline.shot(15).to.map(|(to, _)| to), Some(2));
        // The before is held, under its own title.
        let before = timeline.shot(30);
        assert_eq!((before.from, before.to), (2, None));
        assert_eq!(timeline.titles(30), [("Stretch · before", 1.0)]);
        // It changes to the picture with the step without moving.
        let changing = timeline.shot(40 + (change * 5.0) as usize);
        assert_eq!(changing.from, 2);
        assert_eq!(changing.to.map(|(to, _)| to), Some(3));
        assert_eq!((changing.center, changing.zoom), (before.center, 1.0));
        let after = timeline.shot(40 + (change * 10.0) as usize + 5);
        assert_eq!((after.from, after.to), (3, None));
        assert_eq!(
            timeline.titles(40 + (change * 10.0) as usize + 5),
            [("Stretch", 1.0)]
        );
        // A key frame whose step is gone has no picture before it: it
        // shows its own for that time, under its own title.
        let (mut shown, key_places) = places(&[1, 3, 0], &[None, None, None]);
        shown.titles[1] = Some("Stretch".to_string());
        let gone = Timeline::new(
            &video,
            &shown,
            &key_places,
            geometry((100, 100), (100, 100)),
        );
        assert_eq!(gone.frames, timeline.frames);
        assert_eq!((gone.shot(30).from, gone.shot(45).to), (3, None));
        assert_eq!(gone.titles(30), [("Stretch", 1.0)]);
    }

    #[test]
    fn before_holds_the_starting_sliders_then_moves_them_with_the_picture() {
        use crate::studio_model::{SettingState, SettingValue};
        let number = |value| SettingValue::Number {
            value,
            min: -1.0,
            max: 1.0,
            decimals: 2,
            unit: String::new(),
            signed: false,
            percent: false,
        };
        let line = |label: &str, value, state| KeySetting {
            label: label.into(),
            from: number(0.0),
            to: number(value),
            state,
        };
        let mut video = video(vec![StepKey {
            before: 1.0,
            ..key(ShownUpTo::Step(Uuid::from_u128(7)), 1.0, 1.0)
        }]);
        let (mut shown, places) = places(&[1], &[Some(0)]);
        shown.settings[0] = vec![
            line("Shadows", 0.6, SettingState::Changed),
            line("Highlights", -0.4, SettingState::Changed),
        ];
        let timeline = |video: &StepsVideo, shown: &KeysShown| {
            Timeline::new(video, shown, &places, geometry((100, 100), (100, 100)))
        };
        let values = |t: &Timeline, frame| {
            let (lines, alpha) = t.settings(frame).unwrap();
            assert_eq!(alpha, 1.0);
            lines.into_iter().map(|l| l.value).collect::<Vec<_>>()
        };
        for change in [StepChange::Fade, StepChange::Wipe] {
            video.change = change;
            let t = timeline(&video, &shown);
            assert_eq!(values(&t, 5), ["0.00", "0.00"]);
            assert_eq!(values(&t, 15), ["0.30", "-0.20"]);
            assert_eq!(values(&t, 25), ["0.60", "-0.40"]);
            for frame in 11..20 {
                let share = t.shot(frame).to.unwrap().1;
                let lines = t.settings(frame).unwrap().0;
                assert!((lines[0].place.unwrap() - (0.5 + 0.3 * share)).abs() < 1e-6);
                assert!((lines[1].place.unwrap() - (0.5 - 0.2 * share)).abs() < 1e-6);
            }
        }
        // The second change starts with the first already applied.
        video.keys[0].settings_made = Some(2);
        shown.settings[0][1].state = SettingState::Changing;
        shown.settings[0].push(line("Whites", 0.8, SettingState::NotYet));
        let t = timeline(&video, &shown);
        assert_eq!(values(&t, 5), ["0.60", "0.00", "0.00"]);
        assert_eq!(values(&t, 15), ["0.60", "-0.20", "0.00"]);
        assert_eq!(values(&t, 25), ["0.60", "-0.40", "0.00"]);
        shown.settings[0].clear();
        let off = timeline(&video, &shown);
        assert!(off.settings(5).is_none() && off.settings(15).is_none());
    }

    #[test]
    fn a_frame_lists_its_key_frame_s_settings_and_a_change_moves_to_its_value() {
        use crate::studio_model::{SettingState, SettingValue};
        let step = Uuid::from_u128(7);
        // A second at each key frame and a second between them.
        let made = |made| StepKey {
            settings_made: Some(made),
            ..key(ShownUpTo::Step(step), 1.0, 1.0)
        };
        let video = video(vec![
            key(ShownUpTo::Stacks, 1.0, 1.0),
            made(0),
            made(1),
            key(ShownUpTo::Finished, 1.0, 1.0),
        ]);
        let slider = |value: f64| SettingValue::Number {
            value,
            min: 0.0,
            max: 0.5,
            decimals: 2,
            unit: String::new(),
            signed: false,
            percent: false,
        };
        let line = |state| KeySetting {
            label: "Sky floor".to_string(),
            from: slider(0.0),
            to: slider(0.06),
            state,
        };
        let (mut shown, key_places) = places(&[1, 2, 3, 0], &[None; 4]);
        shown.settings[1] = vec![line(SettingState::NotYet)];
        shown.settings[2] = vec![line(SettingState::Changing)];
        let timeline = Timeline::new(
            &video,
            &shown,
            &key_places,
            geometry((100, 100), (100, 100)),
        );
        let listed = |frame: usize| {
            timeline
                .settings(frame)
                .map(|(lines, alpha)| (lines[0].value.clone(), lines[0].state, alpha))
        };
        // The stacks list nothing, and the list comes in on the way to
        // the step as it was added.
        assert_eq!(listed(5), None);
        assert_eq!(
            listed(15),
            Some(("0.00".to_string(), SettingState::NotYet, 0.5))
        );
        assert_eq!(
            listed(25),
            Some(("0.00".to_string(), SettingState::NotYet, 1.0))
        );
        // On the way to the key frame that changes it, the list stays
        // and the value moves.
        assert_eq!(
            listed(35),
            Some(("0.03".to_string(), SettingState::Changing, 1.0))
        );
        let early = timeline.settings(32).unwrap().0[0].place.unwrap();
        let late = timeline.settings(38).unwrap().0[0].place.unwrap();
        assert!(0.0 < early && early < late && late < 0.12, "{early} {late}");
        assert_eq!(
            listed(45),
            Some(("0.06".to_string(), SettingState::Changing, 1.0))
        );
        // The list goes on the way to the finished picture.
        assert_eq!(
            listed(55),
            Some(("0.06".to_string(), SettingState::Changing, 0.5))
        );
        assert_eq!(listed(65), None);

        // Two key frames with other settings: the one list goes before
        // the other comes.
        shown.settings[2] = vec![KeySetting {
            label: "Amount".to_string(),
            ..line(SettingState::Changed)
        }];
        let other = Timeline::new(
            &video,
            &shown,
            &key_places,
            geometry((100, 100), (100, 100)),
        );
        let label = |frame: usize| {
            other
                .settings(frame)
                .map(|(lines, alpha)| (lines[0].label.clone(), alpha))
        };
        assert_eq!(label(32).unwrap().0, "Sky floor");
        assert_eq!(label(35), None);
        assert_eq!(label(38).unwrap().0, "Amount");
        assert!(label(32).unwrap().1 < 1.0 && label(38).unwrap().1 < 1.0);
    }

    #[test]
    fn a_frame_holds_a_key_frame_s_picture_and_changes_on_the_way_to_the_next() {
        let step = Uuid::from_u128(7);
        // The picture of each key frame below, among the pictures drawn.
        let pictures = [1, 2, 2, 0];
        let mut second = key(ShownUpTo::Step(step), 2.0, 1.0);
        second.zoom = 4.0;
        second.aim = Some([0.0, 0.0]);
        let video = video(vec![
            key(ShownUpTo::Stacks, 1.0, 1.0),
            second,
            // The same picture again, from the middle: the view moves and
            // nothing changes.
            StepKey {
                zoom: 4.0,
                ..key(ShownUpTo::Step(step), 1.0, 0.0)
            },
            // The finished picture, the first of the pictures drawn.
            key(ShownUpTo::Finished, 1.0, 1.0),
        ]);
        let (shown, key_places) = places(&pictures, &[None; 4]);
        let timeline = Timeline::new(
            &video,
            &shown,
            &key_places,
            geometry((100, 100), (100, 100)),
        );
        // 1 held, 2 on the way, 1 held, 1 on the way, 1 on the way, 1 held.
        assert_eq!(timeline.frames, 70);
        let held = timeline.shot(5);
        assert_eq!((held.from, held.to, held.zoom), (1, None, 1.0));
        // Halfway there: half changed, and the zoom at its geometric
        // middle.
        let halfway = timeline.shot(20);
        assert_eq!(halfway.from, 1);
        assert_eq!(halfway.to, Some((2, 0.5)));
        assert!((halfway.zoom - 2.0).abs() < 1e-9, "{}", halfway.zoom);
        // The aim at the corner is held inside the picture.
        let reached = timeline.shot(35);
        assert_eq!((reached.from, reached.to), (2, None));
        assert_eq!(reached.center, [0.125, 0.125]);
        let moving = timeline.shot(45);
        assert_eq!((moving.from, moving.to), (2, None));
        assert!(moving.center[0] > 0.125 && moving.center[0] < 0.5);
        assert_eq!(timeline.shot(69).from, 0);
        // The change starts and ends slowly.
        let early = timeline.shot(12).to.unwrap().1;
        assert!(early > 0.0 && early < 0.1, "{early}");
    }

    #[test]
    fn a_frame_is_the_picture_pixel_for_pixel_at_a_zoom_of_one_with_black_around_it() {
        // 4 by 2, each pixel its own number, in a 4 by 4 frame.
        let values: Vec<f32> = (0..8).flat_map(|at| [at as f32 / 10.0; 3]).collect();
        let picture = Shown::<f32>::new(4, 2, &values, 1);
        let geometry = geometry((40, 20), (4, 4));
        let shot = Shot {
            from: 0,
            to: None,
            center: [0.5, 0.5],
            zoom: 1.0,
        };
        let mut out = vec![1.0_f32; 4 * 4 * 3];
        draw(&mut out, &geometry, &shot, StepChange::Fade, &picture, None);
        let reds: Vec<f32> = out
            .as_chunks::<3>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect();
        let mut wanted = vec![0.0; 4];
        wanted.extend((0..8).map(|at| at as f32 / 10.0));
        wanted.extend([0.0; 4]);
        assert_eq!(reds, wanted);
    }

    #[test]
    fn a_fade_mixes_two_pictures_and_a_wipe_shows_the_next_behind_its_line() {
        let (dark, bright) = (flat(8, 8, [0.2; 3]), flat(8, 8, [0.8; 3]));
        let geometry = geometry((8, 8), (8, 8));
        let shot = Shot {
            from: 0,
            to: Some((1, 0.25)),
            center: [0.5, 0.5],
            zoom: 1.0,
        };
        let mut out = vec![0.0_f32; 8 * 8 * 3];
        draw(
            &mut out,
            &geometry,
            &shot,
            StepChange::Fade,
            &dark,
            Some(&bright),
        );
        assert!(out.iter().all(|value| (value - 0.35).abs() < 1e-6));
        // The line is a quarter of the way across: the next picture to
        // its left, the line itself, and the first picture to its right.
        draw(
            &mut out,
            &geometry,
            &shot,
            StepChange::Wipe,
            &dark,
            Some(&bright),
        );
        let row: Vec<f32> = out[..8 * 3]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect();
        assert!((row[0] - 0.8).abs() < 1e-6, "{row:?}");
        assert!(row[1] > 0.9 && row[2] > 0.8, "{row:?}");
        assert!((row[3] - 0.2).abs() < 1e-6, "{row:?}");
        assert!(row[4..].iter().all(|value| (value - 0.2).abs() < 1e-6));
        // With no change under way the frame is the first picture.
        let held = Shot { to: None, ..shot };
        draw(
            &mut out,
            &geometry,
            &held,
            StepChange::Wipe,
            &dark,
            Some(&bright),
        );
        assert!(out.iter().all(|value| (value - 0.2).abs() < 1e-6));
    }

    #[test]
    fn a_frame_that_shows_a_picture_smaller_reads_its_smaller_sizes() {
        // A checkerboard of single pixels: at half size it is even gray.
        let values: Vec<f32> = (0..16 * 16)
            .flat_map(|at| [((at % 16 + at / 16) % 2) as f32; 3])
            .collect();
        let picture = Shown::<f32>::new(16, 16, &values, 3);
        assert_eq!(picture.levels.len(), 3);
        assert_eq!((picture.levels[2].width, picture.levels[2].height), (4, 4));
        let geometry = geometry((16, 16), (8, 8));
        let shot = Shot {
            from: 0,
            to: None,
            center: [0.5, 0.5],
            zoom: 1.0,
        };
        let mut out = vec![0.0_f32; 8 * 8 * 3];
        draw(&mut out, &geometry, &shot, StepChange::Fade, &picture, None);
        assert!(out.iter().all(|value| (value - 0.5).abs() < 1e-6));
        // In 8 bits too.
        let bytes = Shown::<u8>::new(16, 16, &values, 2);
        draw(&mut out, &geometry, &shot, StepChange::Fade, &bytes, None);
        assert!(out.iter().all(|value| (value - 0.5).abs() < 0.01));
    }

    /// A document of two inputs with a step on the finished picture, and
    /// its store.
    fn picture_with_steps(folder: &Path) -> (Document, std::path::PathBuf) {
        let store = write_store(folder, 96, 64, &["ha", "oiii"], &sky(96, 64));
        (document(&["ha", "oiii"]), store)
    }

    #[test]
    fn brightness_mask_uses_the_picture_below_the_adjustment() {
        let folder = tempfile::tempdir().unwrap();
        let (mut document, store) = picture_with_steps(folder.path());
        let below = document.layers().last().unwrap().id;
        let layer = document.add_picture_step(crate::render_tests::picture_step(
            "Saturation",
            serde_json::json!({"amount":0.29}),
        ));
        document.layer_mut(layer).unwrap().mask = Some(crate::studio_model::MaskRecord::Range {
            low: 0.,
            high: 0.2,
            feather: 0.8,
        });
        let options = RenderDocument::default();
        let mut opened = OpenedStore::open(
            &document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            &options,
        )
        .unwrap();
        let (pictures, indices) = variants(
            &document,
            &[
                KeyPicture::Place(Place::Layer {
                    layer: below,
                    alone: false,
                }),
                KeyPicture::Place(Place::LayerMask(layer)),
            ],
        );
        let reference = pictures[indices[0]].render(&mut opened, &options).unwrap();
        let mask = pictures[indices[1]].render(&mut opened, &options).unwrap();
        assert!(mask.gray);
        assert!(mask.not_drawn.is_empty(), "{:?}", mask.not_drawn);
        assert!(mask.image.data.iter().any(|v| *v < 1.));
        let range = seiza_compose::picture::RangeMask {
            low: 0.,
            high: 0.2,
            feather: 0.8,
        };
        for (rgb, weight) in reference
            .image
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(mask.image.data.as_chunks::<3>().0)
        {
            assert_eq!(
                *weight,
                [range.weight(crate::canvas::WORKING_SPACE.luma(*rgb)); 3]
            );
        }
    }

    #[test]
    fn the_pictures_of_a_video_are_those_its_key_frames_show_each_once() {
        let folder = tempfile::tempdir().unwrap();
        let (document, _) = picture_with_steps(folder.path());
        let points = document.step_points();
        assert!(!points.is_empty(), "the document has steps to show");
        let video = document.steps_video_now();
        let wanted = video.keys_shown(&document).pictures;
        let (pictures, places) = variants(&document, &wanted);
        assert_eq!(places.len(), video.keys.len());
        // The finished picture is the first and is rendered as an export
        // renders it. The stacks are drawn with the automatic stretch.
        assert_eq!(pictures[0].unstretched, Unstretched::AsExported);
        assert_eq!(*places.last().unwrap(), 0);
        assert_eq!(places[0], 1);
        assert_eq!(pictures[1].unstretched, Unstretched::Automatic);
        assert_eq!(pictures[1].name, "the stacked picture");
        // The whole picture up to the last step is the finished picture,
        // so it is not rendered twice, and neither is a picture two key
        // frames show.
        let last = KeyPicture::Whole(ShownUpTo::Step(points.last().unwrap().last()));
        let twice = [wanted[0].clone(), last, wanted[0].clone(), FINISHED];
        let (pictures, places) = variants(&document, &twice);
        assert_eq!(pictures.len(), 2);
        assert_eq!(places, [1, 0, 1, 0]);
        // One input up to its step is that input's place on the canvas,
        // of the document as it is.
        let own = points
            .iter()
            .find_map(|point| point.place.clone())
            .expect("the document has a step of one input");
        let (pictures, places) = variants(&document, &[KeyPicture::Place(own.clone())]);
        assert_eq!(places, [1]);
        assert_eq!(pictures[1].view, own.view());
        assert_eq!(pictures[1].document, document);
        // A video of nothing still has the finished picture.
        assert_eq!(variants(&document, &[]).0.len(), 1);
    }

    #[test]
    fn an_hdr_picture_s_frames_keep_their_highlights_for_a_display_that_shows_them() {
        let folder = tempfile::tempdir().unwrap();
        let (mut document, store) = picture_with_steps(folder.path());
        let video = StepsVideo {
            titles: false,
            ..document.steps_video_now()
        };
        let shown = video.keys_shown(&document);
        let pictures = shown.all_pictures();
        let scene_of = |document: &Document| {
            prepare_steps(
                document,
                &store,
                &NoFiles,
                &ResultsBeside(store.clone()),
                &PrepareSteps {
                    side: 96,
                    render: RenderDocument::default(),
                    pictures: &pictures,
                    zooms: &[],
                    reuse: None,
                },
            )
            .unwrap()
        };
        // An SDR picture has no frames for an HDR display: its frames in
        // 8 bits are the picture in full.
        let film = scene_of(&document)
            .film(&video, &shown, FilmSize::Preview(48))
            .unwrap();
        assert_eq!(film.hdr_peak(), None);
        assert!(film.frame_display(0).is_none());

        document.headroom = Some(2.0);
        let scene = scene_of(&document);
        let peak = scene.hdr_peak.expect("a picture with headroom is HDR");
        assert!(peak > 1.0);
        let film = scene.film(&video, &shown, FilmSize::Preview(48)).unwrap();
        assert_eq!(film.hdr_peak(), Some(peak));
        let last = film.frames() - 1;
        let (width, height, values) = film.frame_display(last).unwrap();
        assert_eq!((width, height, values.len()), (48, 32, 48 * 32 * 3));
        // The finished picture's brightest pixels are above SDR white and
        // not above the peak.
        let brightest = values.iter().copied().fold(0.0_f32, f32::max);
        assert!(brightest > 1.0, "brightest {brightest}");
        assert!(brightest <= peak + 1e-3, "brightest {brightest} of {peak}");
        // The same frame in 8 bits is the frame an SDR video has: the
        // highlights rolled off below white, so where the frame is above
        // white its bytes are not all at white.
        let bytes = film.frame(last).2;
        assert_eq!(bytes.len(), values.len());
        let above: Vec<usize> = (0..values.len()).filter(|at| values[*at] > 1.0).collect();
        assert!(above.iter().any(|at| bytes[*at] < 255));
    }

    #[test]
    fn sixteen_bits_keep_an_hdr_picture_s_values() {
        for value in [0.0_f32, 0.25, 1.0, 3.999, 15.5] {
            assert!((Wide::of(value).light() - value).abs() < 1.0 / 4096.0);
        }
        // More than the 16 bits hold is their most, and a value that is
        // not a number is black.
        assert!(Wide::of(100.0).light() > 15.99);
        assert_eq!(Wide::of(f32::NAN).light(), 0.0);
        assert_eq!(Wide::of(-1.0).light(), 0.0);
    }

    #[test]
    fn a_scene_draws_each_key_frame_s_picture_and_the_change_between_them() {
        let folder = tempfile::tempdir().unwrap();
        let (document, store) = picture_with_steps(folder.path());
        // Without titles, so a frame is its picture alone, and without
        // the pictures before the steps, which have a test of their own.
        let planned = document.steps_video_now();
        let video = StepsVideo {
            titles: false,
            keys: planned
                .keys
                .iter()
                .map(|key| StepKey {
                    before: 0.0,
                    ..key.clone()
                })
                .collect(),
            ..planned.clone()
        };
        let shown = video.keys_shown(&document);
        let prepare = |pictures: &[KeyPicture], reuse: Option<&StepsScene>| {
            prepare_steps(
                &document,
                &store,
                &NoFiles,
                &ResultsBeside(store.clone()),
                &PrepareSteps {
                    side: 96,
                    render: RenderDocument::default(),
                    pictures,
                    zooms: &[],
                    reuse,
                },
            )
            .unwrap()
        };
        let scene = prepare(&shown.pictures, None);
        assert_eq!(scene.picture, (96, 64));
        assert_eq!(
            scene.pictures(),
            variants(&document, &shown.pictures).0.len()
        );
        assert!(scene.holds(&shown.pictures));
        assert_eq!(scene.hdr_peak, None);
        let film = scene.film(&video, &shown, FilmSize::Preview(48)).unwrap();
        assert_eq!(film.size(), (48, 32));
        assert_eq!(film.key_times().len(), video.keys.len());
        assert_eq!(film.frames(), (video.seconds() * 30.0).round() as usize);
        // The first frame is the stacks and the last the finished
        // picture, which differ; a frame on the way between two key
        // frames differs from both.
        let (width, height, first) = film.frame(0);
        assert_eq!((width, height, first.len()), (48, 32, 48 * 32 * 3));
        let last = film.frame(film.frames() - 1).2;
        assert_ne!(first, last);
        let times = film.key_times();
        let between = film.frame_at((times[0].1 + times[1].0) / 2.0);
        let middle = film.frame(between).2;
        assert_ne!(middle, first);
        // The same frame twice is the same bytes.
        assert_eq!(film.frame(between).2, middle);
        // A place in the frame is a place in the document, and back.
        let aim = film.aim_at(0, [0.25, 0.75]);
        assert!(
            (aim[0] - 23.5).abs() < 1e-3 && (aim[1] - 47.5).abs() < 1e-3,
            "{aim:?}"
        );
        let back = film.where_shown(0, aim).unwrap();
        assert!((back[0] - 0.25).abs() < 1e-6 && (back[1] - 0.75).abs() < 1e-6);

        // A key frame of one input shows that input in gray, where the
        // whole picture up to the same step is in color.
        let own = shown
            .pictures
            .iter()
            .position(|picture| matches!(picture, KeyPicture::Place(Place::Input { .. })))
            .expect("the document has a step of one input");
        let gray = film.frame(film.frame_at(times[own].0)).2;
        assert!(
            gray.as_chunks::<3>()
                .0
                .iter()
                .all(|pixel| pixel[0].abs_diff(pixel[1]) <= 1 && pixel[1].abs_diff(pixel[2]) <= 1),
            "an input is drawn in gray"
        );
        let mut whole = video.clone();
        whole.keys[own].view = KeyView::Picture;
        let whole_shown = whole.keys_shown(&document);
        assert!(matches!(whole_shown.pictures[own], KeyPicture::Whole(_)));
        // The scene does not hold that picture yet, so the film is
        // refused, and a scene that reuses this one renders only it.
        assert!(!scene.holds(&whole_shown.pictures));
        assert_eq!(
            scene
                .film(&whole, &whole_shown, FilmSize::Preview(48))
                .err()
                .as_deref(),
            Some(NOT_DRAWN_YET)
        );
        let next = prepare(&whole_shown.pictures, Some(&scene));
        assert!(next.holds(&whole_shown.pictures));
        // It keeps the input's picture too, for a key frame set back.
        assert!(next.holds(&shown.pictures));
        assert_eq!(next.pictures(), scene.pictures() + 1);
        let held = |scene: &StepsScene, picture: &KeyPicture| {
            let (_, at) = scene
                .drawn
                .iter()
                .find(|(drawn, _)| drawn == picture)
                .unwrap();
            scene.pictures[*at].clone()
        };
        assert!(held(&scene, &FINISHED).same(&held(&next, &FINISHED)));
        assert!(held(&scene, &shown.pictures[0]).same(&held(&next, &shown.pictures[0])));
        let color = next
            .film(&whole, &whole_shown, FilmSize::Preview(48))
            .unwrap()
            .frame(film.frame_at(times[own].0))
            .2;
        assert_ne!(color, gray);

        // The planned video shows the input before its step first: the
        // scene holds that picture too, and the frames differ.
        let before_shown = planned.keys_shown(&document);
        assert!(before_shown.befores[own].is_some());
        assert!(!next.holds(&before_shown.all_pictures()));
        let with_befores = prepare(&before_shown.all_pictures(), Some(&next));
        let film = with_befores
            .film(&planned, &before_shown, FilmSize::Preview(48))
            .unwrap();
        let times = film.key_times();
        assert_eq!(times, planned.key_times());
        let first = film.frame(film.frame_at(times[own].0 + 0.1)).2;
        let then = film.frame(film.frame_at(times[own].1 - 0.1)).2;
        assert_ne!(
            first, then,
            "the before differs from the picture with the step"
        );
    }

    /// The mean light of a picture as it is kept.
    fn mean_light(picture: &Picture) -> f32 {
        fn mean<S: Sample>(shown: &Shown<S>) -> f32 {
            let level = &shown.levels[0];
            level.rgb.iter().map(|sample| sample.light()).sum::<f32>() / level.rgb.len() as f32
        }
        match picture {
            Picture::Sdr(shown) => mean(shown),
            Picture::Hdr(shown) => mean(shown),
        }
    }

    #[test]
    fn a_before_is_drawn_unstretched_and_a_magnified_picture_is_kept_larger() {
        let folder = tempfile::tempdir().unwrap();
        let (document, store) = picture_with_steps(folder.path());
        let stacks = KeyPicture::Whole(ShownUpTo::Stacks);
        let unstretched = KeyPicture::Unstretched(Box::new(stacks.clone()));
        let wanted = [stacks.clone(), unstretched.clone()];
        // The same document drawn another way is a picture of its own.
        let (pictures, places) = variants(&document, &wanted);
        assert_eq!(places, [1, 2]);
        assert_eq!(pictures[1].unstretched, Unstretched::Automatic);
        assert_eq!(pictures[2].unstretched, Unstretched::AsItIs);
        assert_eq!(pictures[2].document, pictures[1].document);
        assert_eq!(Unstretched::AsItIs.view_stretch(), [StretchModel::Identity]);
        assert!(Unstretched::AsExported.view_stretch().is_empty());

        let prepare = |zooms: &[f32], reuse: Option<&StepsScene>| {
            prepare_steps(
                &document,
                &store,
                &NoFiles,
                &ResultsBeside(store.clone()),
                &PrepareSteps {
                    side: 16,
                    render: RenderDocument::default(),
                    pictures: &wanted,
                    zooms,
                    reuse,
                },
            )
            .unwrap()
        };
        let held = |scene: &StepsScene, picture: &KeyPicture| {
            let (_, at) = scene
                .drawn
                .iter()
                .find(|(drawn, _)| drawn == picture)
                .unwrap();
            scene.pictures[*at].clone()
        };
        let scene = prepare(&[], None);
        assert!(scene.holds(&wanted));
        // The stacks as they are differ from the stacks under the
        // automatic stretch, which makes a faint sky visible.
        let (automatic, as_it_is) = (held(&scene, &stacks), held(&scene, &unstretched));
        assert!(!automatic.same(&as_it_is));
        assert!(
            mean_light(&as_it_is) < mean_light(&automatic),
            "{} is not darker than {}",
            mean_light(&as_it_is),
            mean_light(&automatic)
        );

        // The picture is 96 pixels across. One that no key frame
        // magnifies more than twice is kept at the side asked for, one
        // magnified up to four times at twice that, and one magnified
        // more at three times.
        assert_eq!(automatic.long_side(), 16);
        let larger = prepare(&[3.0, 1.0], Some(&scene));
        assert_eq!(held(&larger, &stacks).long_side(), 32);
        // The other picture is the one the scene before had.
        assert!(held(&larger, &unstretched).same(&as_it_is));
        let largest = prepare(&[6.0, 1.0], Some(&larger));
        assert_eq!(held(&largest, &stacks).long_side(), 48);
        // A picture kept larger than a video needs is not drawn again.
        let again = prepare(&[1.0, 1.0], Some(&largest));
        assert!(held(&again, &stacks).same(&held(&largest, &stacks)));
        // A picture is never kept larger than it is.
        assert_eq!(kept_size((96, 64), magnified_side(64, 6.0)), (96, 64));
        // Two wanted pictures that are one render take the larger zoom.
        assert_eq!(magnified(3, &[1, 2, 1], &[1.0, 2.5, 4.0]), [1.0, 4.0, 2.5]);
        assert_eq!(magnified(2, &[1], &[f32::NAN]), [1.0, 1.0]);
    }

    #[test]
    fn a_change_is_its_mean_and_the_part_that_changes_most() {
        let (width, height) = (64, 48);
        let before = vec![[0.25_f32; 3]; width * height];
        // No change has no part.
        assert_eq!(changed(&before, &before, width, height, 4.0), (0.0, None));
        // Nor has a change that is the same everywhere.
        let even: Vec<[f32; 3]> = before
            .iter()
            .map(|rgb| rgb.map(|light| light + 0.1))
            .collect();
        let (mean, at) = changed(&before, &even, width, height, 4.0);
        assert!((mean - 0.1).abs() < 1e-6, "{mean}");
        assert_eq!(at, None);

        // Detail in a part as large as a frame shows at four times, and
        // one star elsewhere that changes far more than any of it.
        let mut own = before.clone();
        for y in 30..42 {
            for x in 40..56 {
                own[y * width + x] = [0.3; 3];
            }
        }
        own[5 * width + 5] = [1.0; 3];
        let (mean, at) = changed(&before, &own, width, height, 4.0);
        let sum = 16.0 * 12.0 * 0.05 + 0.75;
        assert!(
            (mean - sum / (width * height) as f32).abs() < 1e-6,
            "{mean}"
        );
        assert_eq!(at, Some([48.0 / 64.0, 36.0 / 48.0]));
        // A frame of the whole picture has no part to choose.
        assert_eq!(changed(&before, &own, width, height, 1.0).1, None);
        // The part is never placed beyond the picture's edge.
        let mut corner = before.clone();
        corner[(height - 1) * width + width - 1] = [1.0; 3];
        let (_, at) = changed(&before, &corner, width, height, 4.0);
        assert_eq!(at, Some([56.0 / 64.0, 42.0 / 48.0]));
        // A change of color counts where the pixel is as bright as it
        // was: a third of white moved from blue to red.
        let tinted = vec![[0.25 + 1.0 / 3.0, 0.25, 0.25 - 1.0 / 3.0]; width * height];
        let (mean, _) = changed(&before, &tinted, width, height, 1.0);
        assert!((mean - 2.0 / 9.0).abs() < 1e-6, "{mean}");
    }

    #[test]
    fn a_scene_measures_what_each_key_frame_s_steps_change() {
        let folder = tempfile::tempdir().unwrap();
        let (document, store) = picture_with_steps(folder.path());
        let video = document.steps_video_now();
        let shown = video.keys_shown(&document);
        let prepare = |zooms: &[f32]| {
            prepare_steps(
                &document,
                &store,
                &NoFiles,
                &ResultsBeside(store.clone()),
                &PrepareSteps {
                    side: 96,
                    render: RenderDocument::default(),
                    pictures: &shown.all_pictures(),
                    zooms,
                    reuse: None,
                },
            )
            .unwrap()
        };
        let scene = prepare(&shown.zooms(&video.keys));
        let measure =
            |before: &KeyPicture, own: &KeyPicture, zoom: f32| scene.measure(before, own, zoom);
        let measures = document.step_key_measures(&video, &measure);
        let last = video.keys.len() - 1;
        assert!(measures[0].is_none() && measures[last].is_none());
        assert!(
            measures[1..last].iter().all(Option::is_some),
            "{measures:?}"
        );
        // Some step of the picture changes it, and none by more than
        // black to white.
        let most = measures
            .iter()
            .flatten()
            .map(|measure| measure.change)
            .fold(0.0, f32::max);
        assert!(most > StepKey::LITTLE_CHANGE && most <= 1.0, "{most}");
        // A part to center is a pixel of the picture.
        for at in measures
            .iter()
            .flatten()
            .filter_map(|measure| measure.detail_at)
        {
            assert!(
                (0.0..96.0).contains(&at[0]) && (0.0..64.0).contains(&at[1]),
                "{at:?}"
            );
        }
        // The video with these measures is the one fitted to them.
        let fitted = document.steps_video_fitted(&measure);
        for ((key, planned), measure) in fitted.keys.iter().zip(&video.keys).zip(&measures) {
            match measure {
                Some(measure) => assert_eq!(*key, planned.clone().fitted(*measure)),
                None => assert_eq!(key, planned),
            }
        }

        // A picture is no different from itself, and a picture the scene
        // does not hold is not measured.
        let (before, own) = (
            shown.compared[1].clone().unwrap(),
            shown.pictures[1].clone(),
        );
        assert_eq!(
            scene.measure(&own, &own, 1.0),
            Some(KeyMeasure {
                change: 0.0,
                detail_at: None
            })
        );
        let unknown = KeyPicture::Whole(ShownUpTo::Step(uuid::Uuid::from_u128(77)));
        assert_eq!(scene.measure(&before, &unknown, 1.0), None);
        // The parts a step changes most are in the picture, the one
        // that changes most first, and that is where a magnified key
        // frame centers when a part stands out.
        let parts = scene.changed_parts(&before, &own, 2.0, 3).unwrap();
        assert!(!parts.is_empty());
        let in_picture = |part: &Part| {
            (0.0..96.0).contains(&part.at[0])
                && (0.0..64.0).contains(&part.at[1])
                && part.size == [48.0, 32.0]
        };
        assert!(parts.iter().all(in_picture), "{parts:?}");
        assert!(parts.windows(2).all(|pair| pair[0].score >= pair[1].score));
        if let Some(at) = scene.measure(&before, &own, 2.0).unwrap().detail_at {
            assert_eq!(parts[0].at, at);
        }
        assert_eq!(scene.changed_parts(&own, &own, 2.0, 3), Some(Vec::new()));
        assert_eq!(scene.changed_parts(&before, &unknown, 2.0, 3), None);
        // The finished picture's parts with the most detail.
        let detailed = scene.detailed_parts(2.0, 3);
        assert!(!detailed.is_empty());
        assert!(detailed.iter().all(in_picture), "{detailed:?}");
        assert!(detailed
            .windows(2)
            .all(|pair| pair[0].score >= pair[1].score));
        assert_eq!(scene.detailed_parts(1.0, 3).len(), 1);

        // Two pictures kept at different sizes are compared at the
        // smaller, and measure much the same as at one size.
        let zooms: Vec<f32> = shown
            .all_pictures()
            .iter()
            .map(|picture| if *picture == own { 6.0 } else { 1.0 })
            .collect();
        let uneven = prepare(&zooms);
        let (even, other) = (
            scene.measure(&before, &own, 1.0).unwrap().change,
            uneven.measure(&before, &own, 1.0).unwrap().change,
        );
        assert!(
            (even - other).abs() <= even * 0.25 + 0.002,
            "{even} {other}"
        );
    }

    #[test]
    fn a_key_frame_of_a_changed_setting_is_drawn_with_the_others_as_they_started() {
        use crate::studio_model::{set_control, shown_controls, StepKind};
        let folder = tempfile::tempdir().unwrap();
        let (mut document, store) = picture_with_steps(folder.path());
        // A much brighter background on one input's stretch.
        let point = document
            .step_points()
            .into_iter()
            .find(|point| point.name.starts_with("Stretch"))
            .expect("the document stretches its inputs");
        let id = point.last();
        let context = document.control_context(id);
        let StepKind::Operation {
            operation,
            settings,
            ..
        } = document.step(id).unwrap().1.kind.clone()
        else {
            unreachable!("a stretch is an operation");
        };
        let control = shown_controls(&operation, &settings, &context)
            .into_iter()
            .find(|control| control.label == "Background")
            .expect("the stretch has a background");
        let brighter =
            set_control(&operation, &settings, &control.path, &0.45.into(), &context).unwrap();
        assert!(document.set_step_settings(id, brighter));
        assert_eq!(document.setting_changes(&point.steps).len(), 1);

        // The planned video shows the step as it was added and then the
        // change, as two pictures of two documents.
        let video = StepsVideo {
            titles: false,
            ..document.steps_video_now()
        };
        let made: Vec<usize> = (0..video.keys.len())
            .filter(|at| video.keys[*at].settings_made.is_some())
            .collect();
        assert_eq!(made.len(), 2);
        let shown = video.keys_shown(&document);
        let (as_added, changed) = (&shown.pictures[made[0]], &shown.pictures[made[1]]);
        assert!(matches!(as_added, KeyPicture::SettingsMade { made: 0, .. }));
        let (pictures, places) = variants(&document, &[as_added.clone(), changed.clone()]);
        assert_ne!(places[0], places[1]);
        assert_ne!(pictures[places[0]].document, pictures[places[1]].document);

        let scene = prepare_steps(
            &document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            &PrepareSteps {
                side: 96,
                render: RenderDocument::default(),
                pictures: &shown.all_pictures(),
                zooms: &[],
                reuse: None,
            },
        )
        .unwrap();
        let held = |picture: &KeyPicture| {
            let (_, at) = scene
                .drawn
                .iter()
                .find(|(drawn, _)| drawn == picture)
                .unwrap();
            scene.pictures[*at].clone()
        };
        assert!(
            mean_light(&held(as_added)) < mean_light(&held(changed)),
            "{} is not darker than {}",
            mean_light(&held(as_added)),
            mean_light(&held(changed))
        );

        // The film lists the setting at those key frames, and not with
        // the list off.
        let film = scene.film(&video, &shown, FilmSize::Preview(480)).unwrap();
        let unlisted = StepsVideo {
            settings: crate::studio_model::SettingsShown::Off,
            ..video.clone()
        };
        let plain = scene
            .film(
                &unlisted,
                &unlisted.keys_shown(&document),
                FilmSize::Preview(480),
            )
            .unwrap();
        let at = film.frame_at(film.key_times()[made[1]].1 - 0.1);
        assert_ne!(film.frame(at).2, plain.frame(at).2);
        assert_eq!(film.frame(0).2, plain.frame(0).2);
        assert!(film.warnings.is_empty(), "{:?}", film.warnings);
    }

    #[test]
    fn a_video_is_written_as_frames_and_a_stop_ends_it() {
        let folder = tempfile::tempdir().unwrap();
        let (document, store) = picture_with_steps(folder.path());
        let video = StepsVideo {
            fps: 24,
            keys: vec![
                key(ShownUpTo::Stacks, 1.0, 0.25),
                StepKey {
                    zoom: 2.0,
                    title: Some("Done".to_string()),
                    ..key(ShownUpTo::Finished, 0.5, 0.25)
                },
            ],
            watermark: Some("A name".to_string()),
            ..document.steps_video_now()
        };
        let frames = folder.path().join("frames");
        let mut told = Vec::new();
        let written = write_steps_video(
            &document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            &WriteSteps {
                video: &video,
                file: &VideoFile::Frames {
                    folder: frames.clone(),
                },
                render: &RenderDocument::default(),
            },
            &mut |progress| {
                told.push(match progress {
                    StepsProgress::Picture { name, number, of } => format!("{name} {number}/{of}"),
                    StepsProgress::Frame { done, total } => format!("{done} of {total}"),
                })
            },
        )
        .unwrap();
        // A quarter second, half a second on the way, a quarter second.
        assert_eq!(written.frames, 24);
        assert_eq!(written.size.0, 1920);
        assert_eq!(std::fs::read_dir(&frames).unwrap().count(), 24);
        assert_eq!(told[0], "the finished picture 1/2");
        assert!(
            told.contains(&"the stacked picture 2/2".to_string()),
            "{told:?}"
        );
        assert_eq!(told.last().unwrap(), "24 of 24");

        // An HDR video of a picture that is not HDR is refused before
        // anything is written.
        let refused = write_steps_video(
            &document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            &WriteSteps {
                video: &video,
                file: &VideoFile::Ffmpeg {
                    program: "ffmpeg".into(),
                    file: folder.path().join("video.mp4"),
                    format: VideoFormat::Hdr,
                },
                render: &RenderDocument::default(),
            },
            &mut |_| {},
        );
        assert_eq!(refused.unwrap_err(), NOT_AN_HDR_PICTURE);

        // A stop asked for before the first frame.
        let stop = psf_studio_core::tools::host::CancelSignal::new(|| true);
        let stopped = write_steps_video(
            &document,
            &store,
            &NoFiles,
            &ResultsBeside(store.clone()),
            &WriteSteps {
                video: &video,
                file: &VideoFile::Frames { folder: frames },
                render: &RenderDocument {
                    stop: Some(stop),
                    ..RenderDocument::default()
                },
            },
            &mut |_| {},
        );
        assert_eq!(stopped.unwrap_err(), STOPPED);
    }
}
