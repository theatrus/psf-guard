//! Match at the edge: the Background of a layer's second stretch, set so
//! that the layer is as bright as the picture beneath it where the layer's
//! mask fades out.
//!
//! A layer that shows its input before the input's stretch, with a Masked
//! stretch of its own, gives a bright core a gentler curve behind a mask
//! (`psf_studio_core::studio::second_stretch`). Where the mask is weak
//! the picture is mostly the first stretch, and where it is strong, the
//! second. When the two differ in brightness in between, the join shows
//! as a ring around the core.
//!
//! [`match_at_edge`] finds the pixels where the layer's mask is between
//! [`EDGE`]'s limits, and renders the parts of the picture that have the
//! most of them: once with the layer left out, and then with the layer
//! over all of it at one Background after another. It looks for the
//! Background at which the median brightness of the two is the same. Every
//! stretch is resolved from the whole image, as for an export, once. It
//! changes nothing: the caller sets the Background it returns.

use std::path::Path;
use std::sync::Arc;

use rayon::prelude::*;
use uuid::Uuid;

use crate::canvas::WORKING_SPACE;
use crate::derived::DerivedPlane;
use crate::render::{LateResults, LayerFiles, RenderDocument, Work};
use crate::store_tiles::Bands;
use crate::studio_model::{Document, Place, View, SECOND_STRETCH_BACKGROUNDS};
use seiza_compose::picture::Picture;
use seiza_compose::ReferenceRegion;

/// The mask values that count as the layer's edge: where the mask has
/// begun to show the layer and the picture beneath still makes up most of
/// the result.
pub const EDGE: (f32, f32) = (0.05, 0.25);

/// The fewest pixels of edge a match is measured from.
const FEWEST_PIXELS: usize = 64;

/// How close the two brightnesses are when they count as matched, as a
/// share of white: one step of an 8-bit picture.
pub const CLOSE: f32 = 1.0 / 255.0;

/// The most Backgrounds tried.
const MOST_TRIES: usize = 8;

/// The side of a tile the picture is measured in, in pixels.
const TILE: usize = 256;

/// The most tiles measured: those that look to have the most pixels of
/// edge.
const MOST_TILES: usize = 16;

/// The least that is rendered around a tile, in pixels, so that steps that
/// read a pixel's neighbors read them past the tile's edge.
const MARGIN: usize = 64;

/// How many pixels a side one value of the shrunken mask stands for.
const SHRINK: usize = 8;

/// The rows of the mask read at a time, whole rows of tiles.
const STRIP: usize = 2048;

/// What [`match_at_edge`] measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeMatch {
    /// The Background at which the layer is closest to the picture
    /// beneath it at the edge.
    pub background: f64,
    /// The Background the layer's stretch had.
    pub was: f64,
    /// The median brightness of the picture beneath the layer at the
    /// edge, from 0 to 1.
    pub beneath: f32,
    /// The median brightness of the layer there at `background`.
    pub layer: f32,
    /// The number of pixels of the edge measured, in the parts of the
    /// picture with the most of it.
    pub pixels: usize,
    /// The number of Backgrounds tried.
    pub tries: usize,
}

impl EdgeMatch {
    /// Whether the two are within [`CLOSE`] of each other. They are not
    /// when no Background the slider reaches makes them so.
    pub fn matched(&self) -> bool {
        (self.layer - self.beneath).abs() <= CLOSE
    }
}

/// The part of the edge in one tile.
struct Tile {
    /// The tile, in pixels of the picture.
    region: ReferenceRegion,
    /// The edge's pixels, each by its place in `region`.
    edge: Vec<usize>,
}

/// The mask's value at each pixel of a part of the picture.
type MaskValues<'a> = dyn Fn(ReferenceRegion) -> Result<Vec<f32>, String> + Sync + 'a;

/// The tiles of the picture that look to have the most of a mask's edge, at
/// most [`MOST_TILES`], as the corner of each in pixels from the picture's.
///
/// This is an estimate. Smoothing a mask at full size is most of the work
/// of drawing it, so this reads the mask before its smoothing, shrinks it
/// to one value for each [`SHRINK`] pixels a side, and smooths that.
/// `sharp` gives the mask before its smoothing, and `smoothing` is the
/// radius in pixels.
fn likely_tiles(
    picture: ReferenceRegion,
    sharp: &MaskValues,
    smoothing: f32,
) -> Result<Vec<[usize; 2]>, String> {
    let (columns, rows) = (
        picture.width.div_ceil(SHRINK),
        picture.height.div_ceil(SHRINK),
    );
    let mut small = Vec::with_capacity(columns * rows);
    let mut y = 0;
    while y < picture.height {
        let height = STRIP.min(picture.height - y);
        let values = sharp(ReferenceRegion {
            x: picture.x,
            y: picture.y + y,
            width: picture.width,
            height,
        })?;
        let mut blocks = vec![(0.0_f32, 0_u32); columns * height.div_ceil(SHRINK)];
        for (row, values) in values.chunks_exact(picture.width).enumerate() {
            let blocks = &mut blocks[row / SHRINK * columns..][..columns];
            for (values, (sum, count)) in values.chunks(SHRINK).zip(blocks) {
                for value in values.iter().filter(|value| value.is_finite()) {
                    *sum += value;
                    *count += 1;
                }
            }
        }
        small.extend(
            blocks
                .iter()
                .map(|(sum, count)| sum / (*count).max(1) as f32),
        );
        y += height;
    }
    let sigma = f64::from(smoothing) / SHRINK as f64;
    // Beneath this the blur reads only the pixel itself.
    if sigma >= 0.25 {
        small = seiza_imgproc::blur::gaussian_blur_f32(
            &small,
            columns,
            rows,
            seiza_imgproc::blur::auto_ksize_f32(sigma),
            sigma,
            seiza_imgproc::BorderMode::Reflect,
        );
    }
    let across = columns.div_ceil(TILE / SHRINK);
    let mut counts = vec![0; across * rows.div_ceil(TILE / SHRINK)];
    for (at, value) in small.iter().enumerate() {
        if *value >= EDGE.0 {
            let (column, row) = (at % columns * SHRINK / TILE, at / columns * SHRINK / TILE);
            // A stronger value has the edge somewhere around it, which a
            // narrow edge may show nowhere else.
            counts[row * across + column] += if *value <= EDGE.1 { SHRINK * SHRINK } else { 1 };
        }
    }
    let mut tiles: Vec<(usize, usize)> = counts
        .into_iter()
        .enumerate()
        .filter(|(_, count)| *count > 0)
        .collect();
    tiles.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    tiles.truncate(MOST_TILES);
    Ok(tiles
        .into_iter()
        .map(|(at, _)| [at % across * TILE, at / across * TILE])
        .collect())
}

/// The edge in the tiles whose corners are `corners`, from `mask`, which
/// gives the mask as it is drawn. A tile with none of the edge is left
/// out.
fn edge_tiles(
    picture: ReferenceRegion,
    mask: &MaskValues,
    corners: &[[usize; 2]],
) -> Result<Vec<Tile>, String> {
    let tiles: Vec<Tile> = corners
        .par_iter()
        .map(|[x, y]| {
            let region = ReferenceRegion {
                x: picture.x + x,
                y: picture.y + y,
                width: TILE.min(picture.width - x),
                height: TILE.min(picture.height - y),
            };
            let edge = mask(region)?
                .iter()
                .enumerate()
                .filter(|(_, value)| (EDGE.0..=EDGE.1).contains(*value))
                .map(|(at, _)| at)
                .collect();
            Ok(Tile { region, edge })
        })
        .collect::<Result<_, String>>()?;
    Ok(tiles
        .into_iter()
        .filter(|tile| !tile.edge.is_empty())
        .collect())
}

/// How far around a pixel `picture` reads its inputs: at least [`MARGIN`],
/// and as far as its masks are smoothed and grown.
fn margin(picture: &Picture) -> usize {
    picture
        .computed
        .iter()
        .map(|mask| {
            let blur = seiza_imgproc::blur::auto_ksize_f32(f64::from(mask.smoothing.max(0.0))) / 2;
            blur + mask.grow.abs().ceil() as usize + 1
        })
        .fold(MARGIN, usize::max)
}

/// `region` of `picture`, rendered with what is around it, so that a step
/// or a mask that reads a pixel's neighbors reads them past the region's
/// edge. `within` is the part of the picture there is.
fn rendered(
    work: &Work,
    picture: &Picture,
    region: ReferenceRegion,
    within: ReferenceRegion,
) -> Result<Vec<[f32; 3]>, String> {
    let margin = margin(picture);
    let left = region.x.saturating_sub(margin).max(within.x);
    let top = region.y.saturating_sub(margin).max(within.y);
    let right = (region.x + region.width + margin).min(within.x + within.width);
    let bottom = (region.y + region.height + margin).min(within.y + within.height);
    let image = work.render(
        picture,
        ReferenceRegion {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        },
        None,
    )?;
    let pixels = image.data.as_chunks::<3>().0;
    Ok(pixels
        .chunks_exact(image.width)
        .skip(region.y - top)
        .take(region.height)
        .flat_map(|row| &row[region.x - left..][..region.width])
        .copied()
        .collect())
}

/// The picture of `view` of `document`, refused when the document asks for
/// something it does not have.
fn drawn(work: &mut Work, document: &Document, view: &View) -> Result<Picture, String> {
    let scene = work.drawn(document, view, &mut || {})?;
    let missing: Vec<&str> = scene
        .omitted
        .iter()
        .chain(&work.not_drawn)
        .map(String::as_str)
        .collect();
    if missing.is_empty() {
        Ok(scene.picture(&[]))
    } else {
        Err(format!(
            "the picture is not drawn in full up to this layer: {}",
            missing.join(", ")
        ))
    }
}

fn median(mut values: Vec<f32>) -> f32 {
    let middle = values.len() / 2;
    let (_, median, _) = values.select_nth_unstable_by(middle, f32::total_cmp);
    *median
}

/// The Background for the second stretch of `layer` at which the layer is
/// as bright as the picture beneath it where its mask fades out.
///
/// - `document`, `store`, `files`, `late`, `options`: as
///   [`render_document`] reads them. The picture is rendered up to the
///   layer, so nothing above the layer is read.
/// - `layer`: a layer that shows its input before the input's stretch,
///   has a Masked stretch of its own, and has a mask.
///
/// Refused, with the reason, for a layer that is not such a one, a mask
/// with fewer than 64 pixels between [`EDGE`]'s limits, and a picture
/// that is not drawn in full up to the layer, such as one with a tool
/// that has not run.
pub fn match_at_edge(
    document: &Document,
    store: &Path,
    files: &dyn LayerFiles,
    late: &dyn LateResults,
    layer: Uuid,
    options: &RenderDocument,
) -> Result<EdgeMatch, String> {
    let (was, over) = over_all(document, layer)?;
    let mut work = Work::open(&over, store, files, late, options)?;
    matched(&mut work, document, &over, layer, was)
}

/// [`match_at_edge`] for a picture that is open on a canvas, which has
/// read most of what the match needs: `bands` is its store analysed from
/// the whole image, and `planes` the planes worked out from it and read
/// from files.
pub fn match_at_edge_of_open_picture(
    document: &Document,
    bands: &Bands,
    planes: &[Arc<DerivedPlane>],
    layer: Uuid,
    options: &RenderDocument,
) -> Result<EdgeMatch, String> {
    let (was, over) = over_all(document, layer)?;
    let mut work =
        Work::ready(&over, bands, planes, options).ok_or("the picture has no store to measure")?;
    matched(&mut work, document, &over, layer, was)
}

/// The Background of `layer`'s second stretch, and `document` with the
/// layer over all of the picture. Refused, with the reason, for a layer
/// whose stretch cannot be matched.
fn over_all(document: &Document, layer: Uuid) -> Result<(f64, Document), String> {
    let second = document
        .second_stretch(layer)
        .ok_or("this layer does not show its input before the input's stretch")?;
    let was = second.background.ok_or(
        "the layer's own stretch is not a Masked stretch, which has the Background to set",
    )?;
    if !second.masked {
        return Err("the layer has no mask, so it has no edge to match at".to_string());
    }
    let mut over = document.clone();
    if let Some(record) = over.layer_mut(layer) {
        record.opacity = 1.0;
        record.mask = None;
        record.painted_too = None;
    }
    Ok((was, over))
}

/// The match for `layer` of `document`, whose Background is `was`. `work`
/// was opened for `over`, the document with the layer over all of the
/// picture.
fn matched(
    work: &mut Work,
    document: &Document,
    over: &Document,
    layer: Uuid,
    was: f64,
) -> Result<EdgeMatch, String> {
    // The layer's stretch is worked out from the input alone, so the
    // Background changes nothing else that is resolved here.
    work.resolve(&mut || {})?;

    let within = work.measured();
    let mask = drawn(work, document, &Place::LayerMask(layer).view())?;
    let mut sharp = mask.clone();
    let mut smoothing = 0.0_f32;
    for mask in &mut sharp.computed {
        smoothing = smoothing.max(mask.smoothing);
        mask.smoothing = 0.0;
    }
    let likely = likely_tiles(
        within,
        &|region| {
            let image = work.render(&sharp, region, None)?;
            let pixels = image.data.as_chunks::<3>().0;
            Ok(pixels.iter().map(|pixel| pixel[0]).collect())
        },
        smoothing,
    )?;
    let tiles = edge_tiles(
        within,
        &|region| {
            let pixels = rendered(work, &mask, region, within)?;
            Ok(pixels.iter().map(|pixel| pixel[0]).collect())
        },
        &likely,
    )?;
    drop((mask, sharp));
    let pixels = tiles.iter().map(|tile| tile.edge.len()).sum::<usize>();
    if pixels < FEWEST_PIXELS {
        return Err(format!(
            "the layer's mask has no soft edge to match at: {pixels} pixels are between {:.0}% and {:.0}%",
            EDGE.0 * 100.0,
            EDGE.1 * 100.0
        ));
    }

    let up_to = Place::Layer {
        layer,
        alone: false,
    }
    .view();
    // The median brightness of `document` up to the layer, at the edge.
    let at_the_edge = |work: &mut Work, document: &Document| -> Result<f32, String> {
        let picture = drawn(work, document, &up_to)?;
        // Each tile is too small for the renderer to divide, so each is
        // rendered on a thread of its own.
        let work = &*work;
        let brightness = tiles
            .par_iter()
            .map(|tile| {
                let pixels = rendered(work, &picture, tile.region, within)?;
                Ok(tile
                    .edge
                    .iter()
                    .map(|at| WORKING_SPACE.luma(pixels[*at]))
                    .filter(|luma| luma.is_finite())
                    .collect::<Vec<f32>>())
            })
            .collect::<Result<Vec<_>, String>>()?
            .concat();
        if brightness.is_empty() {
            return Err("no input covers the edge of the layer's mask".to_string());
        }
        Ok(median(brightness))
    };
    // The picture beneath: the layer at no opacity blends nothing.
    let mut without = document.clone();
    if let Some(record) = without.layer_mut(layer) {
        record.opacity = 0.0;
        // Nothing of the layer is drawn, so its mask need not be.
        record.mask = None;
        record.painted_too = None;
    }
    let beneath = at_the_edge(work, &without)?;
    drop(without);

    let mut trial = over.clone();
    let mut try_at = |background: f64| -> Result<f32, String> {
        trial.set_second_stretch_background(layer, background);
        Ok(at_the_edge(work, &trial)? - beneath)
    };

    let (least, most) = SECOND_STRETCH_BACKGROUNDS;
    // Each Background tried, with how much brighter the layer was than
    // the picture beneath. A higher Background gives a brighter layer.
    let mut tried: Vec<(f64, f32)> = Vec::new();
    let mut background = was.clamp(least, most);
    for _ in 0..MOST_TRIES {
        let off = try_at(background)?;
        tried.push((background, off));
        if off.abs() <= CLOSE {
            break;
        }
        let darker = tried
            .iter()
            .filter(|(_, off)| *off < 0.0)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let brighter = tried
            .iter()
            .filter(|(_, off)| *off > 0.0)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let next = match (darker, brighter) {
            // Between the two, where a straight line between them
            // crosses, kept off both ends so the search always narrows.
            (Some((low, under)), Some((high, over))) => {
                let share = f64::from(-under / (over - under)).clamp(0.1, 0.9);
                low + share * (high - low)
            }
            (Some(_), None) => (background * 2.0).min(most),
            (None, Some(_)) => (background / 2.0).max(least),
            (None, None) => break,
        };
        // The end of the slider, or as fine as the slider goes.
        if (next - background).abs() < 0.0005 {
            break;
        }
        background = next;
    }
    let (background, off) = tried
        .iter()
        .copied()
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .ok_or("no Background was tried")?;
    Ok(EdgeMatch {
        background,
        was,
        beneath,
        layer: beneath + off,
        pixels,
        tries: tried.len(),
    })
}
